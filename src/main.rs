use ctrldisagio::{config, device, input, mapper, output, state};
#[allow(unused_imports)]
use ctrldisagio::error::{Error, Result as RemapResult};
// CtrlDisagio — punto di ingresso e coordinamento dei moduli.


use anyhow::{Context, Result};
use clap::Parser;
use std::path::{Path, PathBuf};
use std::time::Duration;

const IPC_SOCKET_PATH: &str = "/tmp/ctrldisagio.sock";
const POLL_INTERVAL: Duration = Duration::from_millis(2);
/// Timeout del poll(2): oltre a sbloccare il tick (tap-hold, emergenza)
/// limita la frequenza dei controlli "amministrativi" a riposo.
const LOOP_TIMEOUT_MS: i32 = 200;
const RECONNECT_INTERVAL: Duration = Duration::from_millis(500);
const RECONNECT_MAX: Duration = Duration::from_millis(2000);

#[derive(Parser, Debug)]
#[command(name = "ctrldisagio", version, about = "Remapper generico per tastiere Linux (evdev/uinput)")]
struct Cli {
    /// Percorso del file di configurazione TOML
    #[arg(short, long, default_value_t = config::default_path().display().to_string())]
    config: String,

    /// Elenca i dispositivi di input disponibili ed esce
    #[arg(long)]
    list_devices: bool,

    /// Modalità test: mostra gli eventi ricevuti senza rimappare
    #[arg(long)]
    test: bool,

    /// Richiede il ricaricamento all'istanza attiva (via IPC) ed esce
    #[arg(long)]
    reload: bool,
}

fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let cli = Cli::parse();
    let cfg_path = PathBuf::from(&cli.config);

    if cli.list_devices {
        return cmd_list_devices();
    }
    if cli.reload {
        return cmd_reload();
    }
    if cli.test {
        return cmd_test(&cfg_path);
    }

    run(&cfg_path)
}

// ---------------------------------------------------------------- CLI

fn cmd_list_devices() -> Result<()> {
    let devices = device::list_all();
    println!("{:<55} {:<40} PHYS", "PERCORSO", "NOME");
    for d in &devices {
        println!("{:<55} {:<40} {}", d.path.display(), d.name, d.phys);
    }
    if devices.is_empty() {
        println!("(nessun dispositivo evdev trovato o permessi insufficienti)");
    }
    Ok(())
}

fn cmd_reload() -> Result<()> {
    use std::io::Write;
    let mut stream = std::os::unix::net::UnixStream::connect(IPC_SOCKET_PATH)
        .context("impossibile connettersi all'istanza attiva (il socket è /tmp/ctrldisagio.sock)")?;
    stream.write_all(b"reload\n")?;
    println!("richiesta di ricaricamento inviata");
    Ok(())
}

fn cmd_test(cfg_path: &Path) -> Result<()> {
    let cfg = config::load(cfg_path).unwrap_or_else(|e| {
        log::warn!("config non valida ({e}), uso nome dispositivo di default");
        config::parse("").expect("config vuota valida")
    });
    let info = device::find(&cfg.device_path, &cfg.device_name)
        .context("Dispositivo non trovato")?;
    println!("test su: {} ({})", info.path.display(), info.name);
    println!("premi i tasti da verificare, Ctrl+C per uscire\n");

    let mut kb = input::GrabbedKeyboard::open_observer(&info)?;
    loop {
        for ev in kb.poll()? {
            if ev.event_type() == evdev::EventType::KEY {
                let key = evdev::KeyCode(ev.code());
                let kind = match ev.value() {
                    1 => "PRESS  ",
                    0 => "RELEASE",
                    2 => "REPEAT ",
                    _ => "?      ",
                };
                println!("{kind} {:<28} code={:#06x} value={}", format!("{key:?}"), ev.code(), ev.value());
            }
        }
        std::thread::sleep(POLL_INTERVAL);
    }
}

// ---------------------------------------------------------------- run

fn run(cfg_path: &Path) -> Result<()> {
    // Config iniziale: se non valida, parte comunque in passthrough puro.
    let mut cfg = match config::load(cfg_path) {
        Ok(c) => c,
        Err(e) => {
            log::error!("configurazione non valida: {e}");
            log::error!("avvio in modalità passthrough; correggi il file e invia --reload");
            config::parse("").expect("config vuota valida")
        }
    };

    let info = device::find(&cfg.device_path, &cfg.device_name)
        .map_err(|e| anyhow::anyhow!("{e} (usa --list-devices per ispezionare i dispositivi)"))?;
    log::info!("Dispositivo identificato: {} su {}", info.name, info.path.display());

    let mut virtual_kb = output::VirtualKeyboard::create()?;
    let mut mapper = mapper::Mapper::new(&cfg);
    let mut kb = input::GrabbedKeyboard::open(&info)?;

    install_signal_handlers();
    let _ipc = spawn_ipc_socket();

    log::info!("remapper attivo (PID {}). SIGHUP o 'ctrldisagio --reload' per ricaricare.", std::process::id());
    log::info!("SIGUSR1 = modalità emergenza (passthrough), SIGUSR2 = torna alle mappe.");
    log::info!("combo d'emergenza fisica: entrambi gli Shift tenuti per 2 secondi.");

    // Loop event-driven: poll(2) bloccante sul fd evdev (EINTR sui segnali),
    // timeout di 200ms per tick e controlli amministrativi. A riposo il
    // processo fa ~5 risvegli al secondo invece di 500 iterazioni attive.
    loop {
        if state::shutdown_requested() {
            break;
        }

        if emergency_release_requested() {
            let pressed = mapper.release_all_tracked();
            let _ = virtual_kb.release_all(&pressed);
        }

        // Ricaricamento configurazione (IPC, SIGHUP o mtime del file).
        // Il controllo mtime gira solo a ogni risveglio (eventi o timeout):
        // ~1 stat per batch di eventi invece di 500 stat al secondo.
        if state::take_reload_request() || state::file_mtime_changed(cfg_path) {
            match config::load(cfg_path) {
                Ok(new_cfg) => {
                    let total: usize = new_cfg.profiles.iter().map(|p| p.mappings.len()).sum();
                    log::info!(
                        "configurazione ricaricata ({} mapping su 3 profili, switch: {})",
                        total,
                        if new_cfg.switch_key.is_empty() { "no" } else { &new_cfg.switch_key }
                    );
                    // Rilascia i tasti virtuali premuti per evitare blocchi
                    // con i nuovi mapping.
                    let pressed = mapper.release_all_tracked();
                    let _ = virtual_kb.release_all(&pressed);
                    mapper.replace_config(&new_cfg);
                    // aggiorna anche la config "corrente" del loop: da qui in
                    // poi notifiche e riconnessione usano i NUOVI valori
                    cfg = new_cfg;
                    log::info!("modalità emergenza disattivata dal ricaricamento");
                    EMERGENCY.store(false, std::sync::atomic::Ordering::Relaxed);

                    // Se è cambiato il dispositivo di destinazione, riaggancia.
                    match device::find(&cfg.device_path, &cfg.device_name) {
                        Ok(new_info) if new_info.path != kb.info.path => {
                            log::info!(
                                "dispositivo di destinazione cambiato: {} → {} su {}",
                                kb.info.name,
                                new_info.name,
                                new_info.path.display()
                            );
                            kb.release();
                            match input::GrabbedKeyboard::open(&new_info) {
                                Ok(fresh) => kb = fresh,
                                Err(e) => {
                                    log::error!("riapertura fallita: {e}; tento la riconnessione");
                                    kb = input::GrabbedKeyboard::reconnect(
                                        &cfg.device_path,
                                        &cfg.device_name,
                                    )?;
                                }
                            }
                        }
                        Ok(_) => {}
                        Err(e) => {
                            log::error!(
                                "nuovo dispositivo di destinazione non trovato: {e}; resto su \"{}\"",
                                kb.info.name
                            );
                        }
                    }
                }
                Err(e) => {
                    log::error!("ricaricamento rifiutato, config precedente conservata: {e}");
                }
            }
        }

        // Disconnessione/riconnessione della tastiera.
        if wait_readable(kb.raw_fd(), LOOP_TIMEOUT_MS) {
            match kb.poll() {
                Ok(events) => {
                    for ev in events {
                        handle_event(&cfg, &mut virtual_kb, &mut mapper, &ev, emergency_active());
                    }
                }
                Err(e) => {
                    log::error!("tastiera disconnessa: {e}. Attendo riconnessione…");
                    // Rilascia il grab e tutti i tasti virtuali rimasti premuti.
                    kb.release();
                    let pressed = mapper.release_all_tracked();
                    let _ = virtual_kb.release_all(&pressed);
                    let mut delay = RECONNECT_INTERVAL;
                    loop {
                        std::thread::sleep(delay);
                        delay = (delay * 2).min(RECONNECT_MAX);
                        if state::shutdown_requested() {
                            break;
                        }
                        // con un percorso configurato, evita find() (che apre
                        // tutti i nodi) finché il percorso non riappare
                        if !cfg.device_path.is_empty()
                            && !std::path::Path::new(&cfg.device_path).exists()
                        {
                            continue;
                        }
                        match input::GrabbedKeyboard::reconnect(&cfg.device_path, &cfg.device_name) {
                            Ok(fresh) => {
                                log::info!("tastiera riconnessa su {}", fresh.info.path.display());
                                kb = fresh;
                                break;
                            }
                            Err(_) => continue,
                        }
                    }
                    if state::shutdown_requested() {
                        break;
                    }
                }
            }
        }

        // Tick periodico: tap-hold maturati e combo d'emergenza fisica.
        let outcome = mapper.tick(std::time::Instant::now());
        if !outcome.emit.is_empty() {
            let _ = virtual_kb.emit(&outcome.emit);
            for out in &outcome.emit {
                if out.value() == 1 {
                    state::track_virtual_press(out.code());
                } else if out.value() == 0 {
                    state::track_virtual_release(out.code());
                }
            }
        }
        if outcome.emergency_toggle {
            toggle_emergency(&mut virtual_kb, &mut mapper);
        }
    }

    // Arresto pulito: rilascio di tutti i tasti virtuali e del grab.
    let pressed = mapper.release_all_tracked();
    virtual_kb.release_all(&pressed)?;
    kb.release();
    cleanup_ipc_socket();
    log::info!("arresto completato: tastiera ripristinata");
    Ok(())
}

fn current_profile_name(cfg: &config::Config, idx: usize) -> String {
    cfg.profiles
        .get(idx)
        .map(|p| p.name.clone())
        .unwrap_or_else(|| format!("Profilo {}", idx + 1))
}

/// Attende fino a `timeout_ms` che il fd sia leggibile.
/// Ritorna false su timeout o segnale (EINTR): in entrambi i casi il loop
/// esegue i controlli amministrativi e riparte.
fn wait_readable(fd: std::os::fd::RawFd, timeout_ms: i32) -> bool {
    use nix::poll::{poll, PollFd, PollFlags};
    use std::os::fd::BorrowedFd;
    let borrowed = unsafe { BorrowedFd::borrow_raw(fd) };
    let mut fds = [PollFd::new(borrowed, PollFlags::POLLIN)];
    let timeout = u16::try_from(timeout_ms).unwrap_or(u16::MAX);
    matches!(poll(&mut fds, timeout), Ok(n) if n > 0)
}

/// Attiva/disattiva la modalità emergenza rilasciando tutti i tasti virtuali.
fn toggle_emergency(
    virtual_kb: &mut output::VirtualKeyboard,
    mapper: &mut mapper::Mapper,
) {
    let now_on = !emergency_active();
    EMERGENCY.store(now_on, std::sync::atomic::Ordering::Relaxed);
    let pressed = mapper.release_all_tracked();
    let _ = virtual_kb.release_all(&pressed);
    if now_on {
        log::warn!("combo d'emergenza: modalità emergenza ATTIVATA (passthrough puro)");
        notify("CtrlDisagio", "Emergenza ATTIVATA: tastiera in passthrough");
    } else {
        log::info!("combo d'emergenza: modalità emergenza disattivata");
        notify("CtrlDisagio", "Emergenza disattivata: mappe riattivate");
    }
}

/// Notifica desktop (notify-send se disponibile).
/// Il demone gira come root: serve il bus della sessione grafica,
/// cercato in /run/user/<uid> (il primo utente non-root disponibile).
fn notify(title: &str, body: &str) {
    let session_bus = std::fs::read_dir("/run/user").ok().and_then(|entries| {
        entries
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n != "0" && n.parse::<u32>().is_ok())
            .min()
            .map(|uid| format!("unix:path=/run/user/{uid}/bus"))
    });
    let mut cmd = std::process::Command::new("notify-send");
    cmd.args(["-a", "CtrlDisagio", "-t", "2000", title, body]);
    if let Some(bus) = session_bus {
        cmd.env("DBUS_SESSION_BUS_ADDRESS", bus);
    }
    let _ = cmd.spawn();
}

fn handle_event(
    cfg: &config::Config,
    virtual_kb: &mut output::VirtualKeyboard,
    mapper: &mut mapper::Mapper,
    ev: &evdev::InputEvent,
    emergency: bool,
) {
    // In emergenza: tutto passthrough, nessuna rimappatura.
    if emergency {
        let _ = virtual_kb.emit_raw(ev);
        return;
    }

    if ev.event_type() == evdev::EventType::KEY {
        match mapper.process(ev.code(), ev.value()) {
            mapper::MappedEvents::Consume => {}
            mapper::MappedEvents::Passthrough(fwd) => {
                let _ = virtual_kb.emit_raw(&fwd);
            }
            mapper::MappedEvents::Emit(events) => {
                // un solo write(2) per l'intera combo (evdev aggiunge un solo
                // SYN_REPORT): meno syscall e ordine atomico al compositore
                let _ = virtual_kb.emit(&events);
                for out in &events {
                    if out.value() == 1 {
                        state::track_virtual_press(out.code());
                    } else if out.value() == 0 {
                        state::track_virtual_release(out.code());
                    }
                }
            }
            mapper::MappedEvents::ProfileSwitched(idx) => {
                // Cambio profilo: rilascia tutti i tasti virtuali del profilo
                // precedente per non lasciare modificatori bloccati.
                let pressed = mapper.release_all_tracked();
                let _ = virtual_kb.release_all(&pressed);
                let name = current_profile_name(cfg, idx);
                log::info!("profilo attivo: {} ({})", idx + 1, name);
                notify("CtrlDisagio", &format!("Profilo: {name}"));
            }
        }
    } else {
        // EV_MSC, EV_LED, …: inoltrati invariati.
        let _ = virtual_kb.emit_raw(ev);
    }
}

// ---------------------------------------------------------------- segnali e IPC

fn install_signal_handlers() {
    use nix::sys::signal::{self, SigHandler, Signal};

    unsafe {
        let _ = signal::signal(Signal::SIGINT, SigHandler::Handler(sig_shutdown));
        let _ = signal::signal(Signal::SIGTERM, SigHandler::Handler(sig_shutdown));
        let _ = signal::signal(Signal::SIGHUP, SigHandler::Handler(sig_reload));
        let _ = signal::signal(Signal::SIGUSR1, SigHandler::Handler(sig_emergency_on));
        let _ = signal::signal(Signal::SIGUSR2, SigHandler::Handler(sig_emergency_off));
    }
}

extern "C" fn sig_shutdown(_: nix::libc::c_int) {
    state::request_shutdown();
}
extern "C" fn sig_reload(_: nix::libc::c_int) {
    state::request_reload();
}
extern "C" fn sig_emergency_on(_: nix::libc::c_int) {
    log::warn!("SIGUSR1: modalità emergenza attivata (passthrough puro)");
    EMERGENCY.store(true, std::sync::atomic::Ordering::Relaxed);
    EMERGENCY_RELEASE_REQUESTED.store(true, std::sync::atomic::Ordering::Relaxed);
}
extern "C" fn sig_emergency_off(_: nix::libc::c_int) {
    log::info!("SIGUSR2: modalità emergenza disattivata");
    EMERGENCY.store(false, std::sync::atomic::Ordering::Relaxed);
}

static EMERGENCY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static EMERGENCY_RELEASE_REQUESTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

// Consultate dal loop principale a ogni iterazione.
fn emergency_active() -> bool {
    EMERGENCY.load(std::sync::atomic::Ordering::Relaxed)
}
fn emergency_release_requested() -> bool {
    EMERGENCY_RELEASE_REQUESTED.swap(false, std::sync::atomic::Ordering::Relaxed)
}

fn spawn_ipc_socket() -> std::io::Result<std::thread::JoinHandle<()>> {
    let _ = std::fs::remove_file(IPC_SOCKET_PATH);
    Ok(std::thread::spawn(|| {
        use std::io::Read;
        let listener = match std::os::unix::net::UnixListener::bind(IPC_SOCKET_PATH) {
            Ok(l) => l,
            Err(e) => {
                log::warn!("IPC non disponibile: {e}");
                return;
            }
        };
        // solo root (o il gruppo assegnato): niente reload da utenti arbitrari
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(IPC_SOCKET_PATH, std::fs::Permissions::from_mode(0o660));
        }
        for stream in listener.incoming().flatten() {
            let mut buf = [0u8; 64];
            if let Ok(n) = stream.take(buf.len() as u64).read(&mut buf) {
                let cmd = String::from_utf8_lossy(&buf[..n]);
                if cmd.trim() == "reload" {
                    log::info!("richiesta di ricaricamento ricevuta via IPC");
                    state::request_reload();
                }
            }
        }
    }))
}

fn cleanup_ipc_socket() {
    let _ = std::fs::remove_file(IPC_SOCKET_PATH);
}
