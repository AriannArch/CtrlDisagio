use ctrldisagio::{config, device, input, mapper, output, state};
#[allow(unused_imports)]
use ctrldisagio::error::{Error, Result as RemapResult};
// CtrlDisagio — punto di ingresso e coordinamento dei moduli.


use anyhow::{Context, Result};
use clap::Parser;
use std::path::PathBuf;
use std::time::Duration;

const IPC_SOCKET_PATH: &str = "/tmp/ctrldisagio.sock";
const POLL_INTERVAL: Duration = Duration::from_millis(2);
const RECONNECT_INTERVAL: Duration = Duration::from_millis(500);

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
    println!("{:<55} {:<40} {}", "PERCORSO", "NOME", "PHYS");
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

fn cmd_test(cfg_path: &PathBuf) -> Result<()> {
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

fn run(cfg_path: &PathBuf) -> Result<()> {
    // Config iniziale: se non valida, parte comunque in passthrough puro.
    let cfg = match config::load(cfg_path) {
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

    loop {
        if state::shutdown_requested() {
            break;
        }

        if emergency_release_requested() {
            let pressed = mapper.release_all_tracked();
            let _ = virtual_kb.release_all(&pressed);
        }

        // Ricaricamento configurazione (IPC, SIGHUP o mtime del file).
        let file_changed = file_mtime_changed(cfg_path);
        if state::take_reload_request() || file_changed {
            match config::load(cfg_path) {
                Ok(new_cfg) => {
                    log::info!("configurazione ricaricata ({} mapping)", new_cfg.mappings.len());
                    // Rilascia i tasti virtuali premuti per evitare blocchi
                    // con i nuovi mapping.
                    let pressed = mapper.release_all_tracked();
                    let _ = virtual_kb.release_all(&pressed);
                    mapper.replace_config(&new_cfg);
                    log::info!("modalità emergenza disattivata dal ricaricamento");
                    EMERGENCY.store(false, std::sync::atomic::Ordering::Relaxed);

                    // Se è cambiato il dispositivo di destinazione, riaggancia.
                    match device::find(&new_cfg.device_path, &new_cfg.device_name) {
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
                                        &new_cfg.device_path,
                                        &new_cfg.device_name,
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
        match kb.poll() {
            Ok(events) => {
                for ev in events {
                    handle_event(&mut virtual_kb, &mut mapper, &ev, emergency_active());
                }
            }
            Err(e) => {
                log::error!("tastiera disconnessa: {e}. Attendo riconnessione…");
                // Rilascia il grab e tutti i tasti virtuali rimasti premuti.
                kb.release();
                let pressed = mapper.release_all_tracked();
                let _ = virtual_kb.release_all(&pressed);
                loop {
                    std::thread::sleep(RECONNECT_INTERVAL);
                    if state::shutdown_requested() {
                        break;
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

        std::thread::sleep(POLL_INTERVAL);
    }

    // Arresto pulito: rilascio di tutti i tasti virtuali e del grab.
    let pressed = mapper.release_all_tracked();
    virtual_kb.release_all(&pressed)?;
    kb.release();
    cleanup_ipc_socket();
    log::info!("arresto completato: tastiera ripristinata");
    Ok(())
}

fn handle_event(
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
                for out in &events {
                    let _ = virtual_kb.emit_raw(out);
                    if out.value() == 1 {
                        state::track_virtual_press(out.code());
                    } else if out.value() == 0 {
                        state::track_virtual_release(out.code());
                    }
                }
                // Sequenze: piccolo ritardo tra i passi già gestito
                // dall'emissione concatenata; sincronizziamo qui.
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

static mut LAST_MTIME: Option<std::time::SystemTime> = None;

fn file_mtime_changed(path: &PathBuf) -> bool {
    let mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    let changed = unsafe {
        match (LAST_MTIME, mtime) {
            (None, Some(_)) => true,
            (Some(a), Some(b)) => a != b,
            _ => false,
        }
    };
    unsafe {
        LAST_MTIME = mtime;
    }
    changed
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
