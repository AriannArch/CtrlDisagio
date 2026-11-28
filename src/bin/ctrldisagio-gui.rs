//! GUI del CtrlDisagio.
//!
//! Si apre solo quando lanciata manualmente: `ctrldisagio-gui`.
//! Mostra il layout della tastiera, permette di cliccare un tasto,
//! catturare una combinazione premendola fisicamente e salvare la
//! configurazione su `config/default.toml` (il remapper attivo si
//! ricarica automaticamente perché rileva la modifica del file).

use eframe::egui;
use evdev::{Device, EventType, KeyCode};
use std::str::FromStr;
use ctrldisagio::config::{self, Action, Config};
use std::collections::{BTreeSet, HashMap};
use std::os::fd::AsRawFd;
use std::path::PathBuf;

// ---------------------------------------------------------------- layout

/// (etichetta, nome evdev, larghezza in unità; 1 unità ≈ 46 px)
type KeyDef = (&'static str, &'static str, f32);

const FUNCTION_ROW: &[KeyDef] = &[
    ("Esc", "KEY_ESC", 1.0),
    ("F1", "KEY_F1", 1.0),
    ("F2", "KEY_F2", 1.0),
    ("F3", "KEY_F3", 1.0),
    ("F4", "KEY_F4", 1.0),
    ("F5", "KEY_F5", 1.0),
    ("F6", "KEY_F6", 1.0),
    ("F7", "KEY_F7", 1.0),
    ("F8", "KEY_F8", 1.0),
    ("F9", "KEY_F9", 1.0),
    ("F10", "KEY_F10", 1.0),
    ("F11", "KEY_F11", 1.0),
    ("F12", "KEY_F12", 1.0),
];

const MAIN_ROWS: &[&[KeyDef]] = &[
    // Riga numeri (ISO ITA: ù = KEY_BACKSLASH, à = KEY_APOSTROPHE, ò = KEY_SEMICOLON)
    &[
        ("'", "KEY_GRAVE", 1.0), ("1", "KEY_1", 1.0), ("2", "KEY_2", 1.0),
        ("3", "KEY_3", 1.0), ("4", "KEY_4", 1.0), ("5", "KEY_5", 1.0),
        ("6", "KEY_6", 1.0), ("7", "KEY_7", 1.0), ("8", "KEY_8", 1.0),
        ("9", "KEY_9", 1.0), ("0", "KEY_0", 1.0), ("'", "KEY_MINUS", 1.0),
        ("ì", "KEY_EQUAL", 1.0), ("Backspace", "KEY_BACKSPACE", 2.0),
    ],
    // Riga QWERTY
    &[
        ("Tab", "KEY_TAB", 1.5), ("Q", "KEY_Q", 1.0), ("W", "KEY_W", 1.0),
        ("E", "KEY_E", 1.0), ("R", "KEY_R", 1.0), ("T", "KEY_T", 1.0),
        ("Y", "KEY_Y", 1.0), ("U", "KEY_U", 1.0), ("I", "KEY_I", 1.0),
        ("O", "KEY_O", 1.0), ("P", "KEY_P", 1.0), ("è", "KEY_LEFTBRACE", 1.0),
        ("+", "KEY_RIGHTBRACE", 1.0),
    ],
    // Riga home, ISO: backslash (ù) stretto accanto a Invio
    &[
        ("Caps", "KEY_CAPSLOCK", 1.75), ("A", "KEY_A", 1.0), ("S", "KEY_S", 1.0),
        ("D", "KEY_D", 1.0), ("F", "KEY_F", 1.0), ("G", "KEY_G", 1.0),
        ("H", "KEY_H", 1.0), ("J", "KEY_J", 1.0), ("K", "KEY_K", 1.0),
        ("L", "KEY_L", 1.0), ("ò", "KEY_SEMICOLON", 1.0), ("à", "KEY_APOSTROPHE", 1.0),
        ("ù", "KEY_BACKSLASH", 1.0), ("Enter", "KEY_ENTER", 1.25),
    ],
    // Riga inferiore, ISO: tasto < > (KEY_102ND) tra Shift e Z
    &[
        ("Shift", "KEY_LEFTSHIFT", 1.25), ("<>", "KEY_102ND", 1.0),
        ("Z", "KEY_Z", 1.0), ("X", "KEY_X", 1.0), ("C", "KEY_C", 1.0),
        ("V", "KEY_V", 1.0), ("B", "KEY_B", 1.0), ("N", "KEY_N", 1.0),
        ("M", "KEY_M", 1.0), (",", "KEY_COMMA", 1.0), (".", "KEY_DOT", 1.0),
        ("-", "KEY_SLASH", 1.0), ("Shift", "KEY_RIGHTSHIFT", 1.5),
    ],
    &[
        ("Ctrl", "KEY_LEFTCTRL", 1.25), ("Win", "KEY_LEFTMETA", 1.25),
        ("Alt", "KEY_LEFTALT", 1.25), ("Spazio", "KEY_SPACE", 6.25),
        ("Alt", "KEY_RIGHTALT", 1.25), ("Win", "KEY_RIGHTMETA", 1.25),
        ("Menu", "KEY_COMPOSE", 1.25), ("Ctrl", "KEY_RIGHTCTRL", 1.25),
    ],
];

/// Tasti extra (frecce, ins/canc, …) cliccabili da lista.
const EXTRA_KEYS: &[&str] = &[
    "KEY_UP", "KEY_DOWN", "KEY_LEFT", "KEY_RIGHT",
    "KEY_INSERT", "KEY_DELETE", "KEY_HOME", "KEY_END",
    "KEY_PAGEUP", "KEY_PAGEDOWN",
    "KEY_PRINT", "KEY_SCROLLLOCK", "KEY_PAUSE",
];

/// Tutti i nomi di tasti conosciuti: per la tabella inversa code → nome.
const ALL_KEY_NAMES: &[&str] = &[
    "KEY_ESC", "KEY_1", "KEY_2", "KEY_3", "KEY_4", "KEY_5", "KEY_6", "KEY_7",
    "KEY_8", "KEY_9", "KEY_0", "KEY_MINUS", "KEY_EQUAL", "KEY_BACKSPACE",
    "KEY_TAB", "KEY_Q", "KEY_W", "KEY_E", "KEY_R", "KEY_T", "KEY_Y", "KEY_U",
    "KEY_I", "KEY_O", "KEY_P", "KEY_LEFTBRACE", "KEY_RIGHTBRACE",
    "KEY_ENTER", "KEY_LEFTCTRL", "KEY_A", "KEY_S", "KEY_D", "KEY_F", "KEY_G",
    "KEY_H", "KEY_J", "KEY_K", "KEY_L", "KEY_SEMICOLON", "KEY_APOSTROPHE",
    "KEY_GRAVE", "KEY_LEFTSHIFT", "KEY_BACKSLASH", "KEY_Z", "KEY_X", "KEY_C",
    "KEY_V", "KEY_B", "KEY_N", "KEY_M", "KEY_COMMA", "KEY_DOT", "KEY_SLASH",
    "KEY_RIGHTSHIFT", "KEY_KPASTERISK", "KEY_LEFTALT", "KEY_SPACE",
    "KEY_CAPSLOCK", "KEY_F1", "KEY_F2", "KEY_F3", "KEY_F4", "KEY_F5",
    "KEY_F6", "KEY_F7", "KEY_F8", "KEY_F9", "KEY_F10", "KEY_NUMLOCK",
    "KEY_SCROLLLOCK", "KEY_KP7", "KEY_KP8", "KEY_KP9", "KEY_KPMINUS",
    "KEY_KP4", "KEY_KP5", "KEY_KP6", "KEY_KPPLUS", "KEY_KP1", "KEY_KP2",
    "KEY_KP3", "KEY_KP0", "KEY_KPDOT", "KEY_ZENKAKUHANKAKU", "KEY_102ND",
    "KEY_F11", "KEY_F12", "KEY_RO", "KEY_KATAKANA", "KEY_HIRAGANA",
    "KEY_HENKAN", "KEY_KATAKANAHIRAGANA", "KEY_MUHENKAN", "KEY_KPJPCOMMA",
    "KEY_KPENTER", "KEY_RIGHTCTRL", "KEY_KPSLASH", "KEY_SYSRQ",
    "KEY_RIGHTALT", "KEY_HOME", "KEY_UP", "KEY_PAGEUP", "KEY_LEFT",
    "KEY_RIGHT", "KEY_END", "KEY_DOWN", "KEY_PAGEDOWN", "KEY_INSERT",
    "KEY_DELETE", "KEY_MACRO", "KEY_MUTE", "KEY_VOLUMEDOWN", "KEY_VOLUMEUP",
    "KEY_POWER", "KEY_KPEQUAL", "KEY_KPPLUSMINUS", "KEY_PAUSE", "KEY_SCALE",
    "KEY_KPCOMMA", "KEY_HANGEUL", "KEY_HANJA", "KEY_YEN", "KEY_LEFTMETA",
    "KEY_RIGHTMETA", "KEY_COMPOSE", "KEY_STOP", "KEY_AGAIN", "KEY_PROPS",
    "KEY_UNDO", "KEY_FRONT", "KEY_COPY", "KEY_OPEN", "KEY_PASTE", "KEY_FIND",
    "KEY_CUT", "KEY_HELP", "KEY_MENU", "KEY_CALC", "KEY_SETUP",
    "KEY_SLEEP", "KEY_WAKEUP", "KEY_FILE", "KEY_SENDFILE", "KEY_DELETEFILE",
    "KEY_XFER", "KEY_PROG1", "KEY_PROG2", "KEY_WWW", "KEY_MSDOS",
    "KEY_COFFEE", "KEY_DIRECTION", "KEY_CYCLEWINDOWS", "KEY_MAIL",
    "KEY_BOOKMARKS", "KEY_COMPUTER", "KEY_BACK", "KEY_FORWARD",
    "KEY_PREVIOUSSONG", "KEY_PLAYPAUSE", "KEY_NEXTSONG", "KEY_EJECTCD",
    "KEY_REFRESH", "KEY_EDIT", "KEY_SCROLLUP", "KEY_SCROLLDOWN",
    "KEY_KPLEFTPAREN", "KEY_KPRIGHTPAREN", "KEY_NEW", "KEY_REDO",
];

const MODIFIERS: &[&str] = &[
    "KEY_LEFTCTRL", "KEY_RIGHTCTRL",
    "KEY_LEFTSHIFT", "KEY_RIGHTSHIFT",
    "KEY_LEFTALT", "KEY_RIGHTALT",
    "KEY_LEFTMETA", "KEY_RIGHTMETA",
];

// ---------------------------------------------------------------- app

struct RemapperGui {
    cfg_path: PathBuf,
    cfg: Config,
    status: String,
    error: Option<String>,
    selected: Option<String>,
    capturing: bool,
    /// Finestrella con mini-tastiera grafica: aperta? modificatori scelti, tasti scelti
    graphic_open: bool,
    graphic_mods: BTreeSet<String>,
    graphic_keys: Vec<String>,
    held_modifiers: BTreeSet<String>,
    last_scan: std::time::Instant,
    /// code → nome evdev
    reverse_keys: HashMap<u16, String>,
    /// dispositivi aperti in sola lettura per la cattura
    devices: Vec<Device>,
}

fn key_display_name(name: &str) -> String {
    name.trim_start_matches("KEY_").to_string()
}

impl RemapperGui {
    fn new(cfg_path: PathBuf) -> Self {
        let (cfg, error) = match config::load(&cfg_path) {
            Ok(c) => (c, None),
            Err(e) => (
                config::parse("").expect("config vuota valida"),
                Some(format!("config non valida: {e} — modifiche partiranno da zero")),
            ),
        };
        let mut reverse_keys = HashMap::new();
        for name in ALL_KEY_NAMES {
            if let Ok(k) = KeyCode::from_str(name) {
                reverse_keys.insert(k.code(), name.to_string());
            }
        }
        let devices = open_input_devices();
        Self {
            cfg_path,
            cfg,
            status: "pronto".into(),
            error,
            selected: None,
            capturing: false,
            graphic_open: false,
            graphic_mods: BTreeSet::new(),
            graphic_keys: Vec::new(),
            held_modifiers: BTreeSet::new(),
            last_scan: std::time::Instant::now(),
            reverse_keys,
            devices,
        }
    }

    fn action_label(&self, name: &str) -> Option<String> {
        if self.cfg.disabled.contains(name) {
            return Some("DISABILITATO".into());
        }
        if self.cfg.passthrough.contains(name) {
            return Some("passthrough esplicito".into());
        }
        match self.cfg.mappings.get(name) {
            Some(Action::Combo(keys)) => Some(
                keys.iter().map(|k| key_display_name(k)).collect::<Vec<_>>().join(" + "),
            ),
            Some(Action::Sequence(steps)) => Some(format!(
                "sequenza ({} passi): {}",
                steps.len(),
                steps
                    .iter()
                    .map(|s| s.iter().map(|k| key_display_name(k)).collect::<Vec<_>>().join("+"))
                    .collect::<Vec<_>>()
                    .join(" → ")
            )),
            Some(Action::Disabled) => Some("DISABILITATO".into()),
            None => None,
        }
    }

    /// Cattura la combo dagli eventi della finestra egui (tastiera di sistema:
    /// funziona sempre, nessun permesso richiesto). Escape annulla.
    fn poll_window_capture(&mut self, ctx: &egui::Context) {
        if !self.capturing {
            return;
        }
        let events = ctx.input(|i| i.raw.events.clone());
        for ev in events {
            let egui::Event::Key { key, pressed, modifiers, .. } = ev else { continue };
            // aggiorna l'anteprima dei modificatori tenuti
            self.held_modifiers = modifiers_set(&modifiers);
            if pressed && key == egui::Key::Escape {
                self.capturing = false;
                self.held_modifiers.clear();
                self.status = "cattura annullata".into();
                return;
            }
            if !pressed {
                continue;
            }
            if let Some(name) = egui_key_to_evdev(key) {
                let mut combo = modifiers_list(&modifiers);
                combo.push(name);
                self.apply_combo(combo);
                self.capturing = false;
                self.held_modifiers.clear();
                return;
            }
        }
    }

    /// Poll di tutti i dispositivi: aggiorna modificatori tenuti e cattura combo.
    fn poll_capture(&mut self) {
        if !self.capturing {
            return;
        }
        // I nodi evdev possono cambiare (rinumerazione, tastiera virtuale
        // creata dopo l'avvio della GUI): ri-scansiona periodicamente.
        if self.last_scan.elapsed() > std::time::Duration::from_secs(2) {
            self.devices = open_input_devices();
            self.last_scan = std::time::Instant::now();
        }
        let Self {
            devices,
            reverse_keys,
            held_modifiers,
            ..
        } = self;
        let mut captured: Option<Vec<String>> = None;
        'outer: for dev in devices.iter_mut() {
            let events = match dev.fetch_events() {
                Ok(ev) => ev,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => continue,
                Err(_) => continue,
            };
            for ev in events {
                if ev.event_type() != EventType::KEY || ev.code() >= 0x100 {
                    continue; // ignora pulsanti mouse ecc.
                }
                let Some(name) = reverse_keys.get(&ev.code()) else { continue };
                if MODIFIERS.contains(&name.as_str()) {
                    match ev.value() {
                        1 => { held_modifiers.insert(normalize_modifier(name).to_string()); }
                        0 => { held_modifiers.remove(normalize_modifier(name)); }
                        _ => {}
                    }
                } else if ev.value() == 1 {
                    // combo catturata
                    let mut combo: Vec<String> = held_modifiers.iter().cloned().collect();
                    combo.push(name.clone());
                    captured = Some(combo);
                    break 'outer;
                }
            }
        }
        if let Some(combo) = captured {
            self.apply_combo(combo);
            self.capturing = false;
            self.held_modifiers.clear();
        }
    }

    fn apply_combo(&mut self, combo: Vec<String>) {
        let Some(key) = self.selected.clone() else { return };
        // rimuovi da disabled/passthrough, poi imposta il mapping
        self.cfg.disabled.remove(&key);
        self.cfg.passthrough.remove(&key);
        self.cfg.mappings.insert(key.clone(), Action::Combo(combo));
        self.status = format!("applicato: {} → combo. Salva per rendere effettivo.", key);
    }

    fn set_disabled(&mut self) {
        let Some(key) = self.selected.clone() else { return };
        self.cfg.mappings.remove(&key);
        self.cfg.passthrough.remove(&key);
        self.cfg.disabled.insert(key.clone());
        self.status = format!("{key} disabilitato. Salva per rendere effettivo.");
    }

    fn set_passthrough(&mut self) {
        let Some(key) = self.selected.clone() else { return };
        self.cfg.mappings.remove(&key);
        self.cfg.disabled.remove(&key);
        self.cfg.passthrough.insert(key.clone());
        self.status = format!("{key} in passthrough. Salva per rendere effettivo.");
    }

    fn remove_assignment(&mut self) {
        let Some(key) = self.selected.clone() else { return };
        self.cfg.mappings.remove(&key);
        self.cfg.disabled.remove(&key);
        self.cfg.passthrough.remove(&key);
        self.status = format!("{key} riportato al comportamento predefinito (passthrough implicito).");
    }

    fn save(&mut self) {
        match save_config(&self.cfg_path, &self.cfg) {
            Ok(()) => {
                self.error = None;
                self.status = format!("salvato in {}. Remapper attivo si ricarica da solo.", self.cfg_path.display());
            }
            Err(e) => self.error = Some(format!("salvataggio fallito: {e}")),
        }
    }

    fn key_color(&self, name: &str) -> egui::Color32 {
        if self.cfg.disabled.contains(name) {
            egui::Color32::from_rgb(120, 40, 40)
        } else if self.cfg.mappings.contains_key(name) {
            egui::Color32::from_rgb(40, 90, 150)
        } else if self.cfg.passthrough.contains(name) {
            egui::Color32::from_rgb(70, 110, 70)
        } else {
            egui::Color32::from_rgb(60, 60, 60)
        }
    }
}

/// Bottone della mini-tastiera grafica. I modificatori sono toggle; gli altri
/// tasti si aggiungono alla combo (evidenziati se già scelti).
fn graphic_key(ui: &mut egui::Ui, label: &str, _name: &str, w: f32, h: f32, active: bool) -> bool {
    let fill = if active {
        egui::Color32::from_rgb(40, 160, 90)
    } else {
        egui::Color32::from_rgb(60, 60, 60)
    };
    let btn = egui::Button::new(egui::RichText::new(label).size(10.0))
        .min_size(egui::vec2(w, h))
        .fill(fill);
    ui.add(btn).clicked()
}

/// Click su un tasto della mini-tastiera: se è un modificatore lo attiva/
/// disattiva; altrimenti lo aggiunge (o rimuove) dai tasti della combo.
fn toggle_or_push(mods: &mut BTreeSet<String>, keys: &mut Vec<String>, name: &str) {
    if MODIFIERS.contains(&normalize_modifier(name)) {
        let norm = normalize_modifier(name).to_string();
        if !mods.remove(&norm) {
            mods.insert(norm);
        }
    } else if let Some(pos) = keys.iter().position(|k| k == name) {
        keys.remove(pos);
    } else {
        keys.push(name.to_string());
    }
}

fn normalize_modifier(name: &str) -> &str {
    // normalizza i modificatori destri ai corrispettivi sinistri per
    // generare combo più pulite
    match name {
        "KEY_RIGHTCTRL" => "KEY_LEFTCTRL",
        "KEY_RIGHTSHIFT" => "KEY_LEFTSHIFT",
        "KEY_RIGHTALT" => "KEY_LEFTALT",
        "KEY_RIGHTMETA" => "KEY_LEFTMETA",
        other => other,
    }
}

/// Modificatori attualmente tenuti (da egui Modifiers).
fn modifiers_set(m: &egui::Modifiers) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    if m.ctrl { set.insert("KEY_LEFTCTRL".into()); }
    if m.shift { set.insert("KEY_LEFTSHIFT".into()); }
    if m.alt { set.insert("KEY_LEFTALT".into()); }
    if m.mac_cmd || m.command { set.insert("KEY_LEFTMETA".into()); }
    set
}

fn modifiers_list(m: &egui::Modifiers) -> Vec<String> {
    modifiers_set(m).into_iter().collect()
}

/// Converte un tasto egui nel nome evdev corrispondente.
fn egui_key_to_evdev(key: egui::Key) -> Option<String> {
    use egui::Key as K;
    Some(match key {
        K::ArrowDown => "KEY_DOWN",
        K::ArrowLeft => "KEY_LEFT",
        K::ArrowRight => "KEY_RIGHT",
        K::ArrowUp => "KEY_UP",
        K::Escape => "KEY_ESC",
        K::Tab => "KEY_TAB",
        K::Backspace => "KEY_BACKSPACE",
        K::Enter => "KEY_ENTER",
        K::Space => "KEY_SPACE",
        K::Insert => "KEY_INSERT",
        K::Delete => "KEY_DELETE",
        K::Home => "KEY_HOME",
        K::End => "KEY_END",
        K::PageUp => "KEY_PAGEUP",
        K::PageDown => "KEY_PAGEDOWN",
        K::Colon => "KEY_SEMICOLON",
        K::Comma => "KEY_COMMA",
        K::Backslash => "KEY_BACKSLASH",
        K::Slash => "KEY_SLASH",
        K::Pipe => "KEY_BACKSLASH",
        K::OpenBracket => "KEY_LEFTBRACE",
        K::CloseBracket => "KEY_RIGHTBRACE",
        K::OpenCurlyBracket => "KEY_LEFTBRACE",
        K::CloseCurlyBracket => "KEY_RIGHTBRACE",
        K::Backtick => "KEY_GRAVE",
        K::Minus => "KEY_MINUS",
        K::Period => "KEY_DOT",
        K::Plus => "KEY_KPPLUS",
        K::Equals => "KEY_EQUAL",
        K::Semicolon => "KEY_SEMICOLON",
        K::Quote => "KEY_APOSTROPHE",
        K::Num0 => "KEY_0",
        K::Num1 => "KEY_1",
        K::Num2 => "KEY_2",
        K::Num3 => "KEY_3",
        K::Num4 => "KEY_4",
        K::Num5 => "KEY_5",
        K::Num6 => "KEY_6",
        K::Num7 => "KEY_7",
        K::Num8 => "KEY_8",
        K::Num9 => "KEY_9",
        _ => {
            // lettere e F-tasti: i nomi delle varianti coincidono
            let name = format!("{key:?}").to_uppercase();
            if name.len() == 1 || (name.starts_with('F') && name[1..].parse::<u8>().is_ok()) {
                Box::leak(format!("KEY_{name}").into_boxed_str())
            } else {
                return None;
            }
        }
    }
    .to_string())
}

fn open_input_devices() -> Vec<Device> {
    use nix::fcntl::{fcntl, FcntlArg, OFlag};
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir("/dev/input") else { return out };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(fname) = path.file_name().and_then(|n| n.to_str()) else { continue };
        if !fname.starts_with("event") {
            continue;
        }
        if let Ok(dev) = Device::open(&path) {
            let _ = fcntl(dev.as_raw_fd(), FcntlArg::F_SETFL(OFlag::O_NONBLOCK));
            out.push(dev);
        }
    }
    out
}

/// Serializza la Config nel formato documentato e la scrive su disco.
fn save_config(path: &std::path::Path, cfg: &Config) -> Result<(), String> {
    let mut toml = String::new();
    toml.push_str("[device]\n");
    toml.push_str(&format!("name = \"{}\"\n", cfg.device_name.replace('"', "\\\"")));
    toml.push_str(&format!("path = \"{}\"\n", cfg.device_path.replace('"', "\\\"")));
    toml.push_str("\n[mappings]\n");
    let mut names: Vec<_> = cfg.mappings.keys().collect();
    names.sort();
    for name in names {
        match &cfg.mappings[name] {
            Action::Combo(keys) => {
                toml.push_str(&format!(
                    "{}.action = \"combo\"\n{}.keys = {}\n\n",
                    name, name,
                    format_toml_list(keys.iter())
                ));
            }
            Action::Sequence(steps) => {
                toml.push_str(&format!("{}.action = \"sequence\"\n{}.steps = [\n", name, name));
                for step in steps {
                    toml.push_str(&format!("  {{ keys = {} }},\n", format_toml_list(step.iter())));
                }
                toml.push_str("]\n\n");
            }
            Action::Disabled => {
                toml.push_str(&format!("{}.action = \"disabled\"\n\n", name));
            }
        }
    }
    let disabled: BTreeSet<_> = cfg.disabled.iter().cloned().collect();
    let passthrough: BTreeSet<_> = cfg.passthrough.iter().cloned().collect();
    toml.push_str(&format!("\n[disabled]\nkeys = {}\n", format_toml_list(disabled.iter())));
    toml.push_str(&format!("\n[passthrough]\nkeys = {}\n", format_toml_list(passthrough.iter())));

    // backup del file precedente prima di sovrascrivere
    if path.exists() {
        let backup = path.with_extension("toml.bak");
        let _ = std::fs::copy(path, &backup);
    }
    std::fs::write(path, toml).map_err(|e| format!("{}: {e}", path.display()))
}

fn format_toml_list<'a, I: Iterator<Item = &'a String>>(items: I) -> String {
    let list: Vec<String> = items.map(|k| format!("\"{k}\"")).collect();
    format!("[{}]", list.join(", "))
}

// ---------------------------------------------------------------- eframe

impl eframe::App for RemapperGui {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_window_capture(ctx);
        self.poll_capture();

        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading("CtrlDisagio");
                ui.separator();
                // Selettore della tastiera da rimappare
                let devices = ctrldisagio::device::list_all();
                let current = if self.cfg.device_name.is_empty() {
                    "(nessuna — scegline una)".to_string()
                } else {
                    self.cfg.device_name.clone()
                };
                egui::ComboBox::from_id_salt("device_picker")
                    .selected_text(format!("Tastiera: {current}"))
                    .width(420.0)
                    .show_ui(ui, |ui| {
                        for d in &devices {
                            let label = format!("{} — {}", d.name, d.path.display());
                            if ui
                                .selectable_label(self.cfg.device_name == d.name, label)
                                .clicked()
                            {
                                self.cfg.device_name = d.name.clone();
                                self.cfg.device_path = String::new();
                                self.status = format!(
                                    "tastiera selezionata: {}. Salva per renderla effettiva.",
                                    d.name
                                );
                            }
                        }
                    });
                ui.separator();
                if ui.button("Salva").clicked() {
                    self.save();
                }
                if let Some(e) = &self.error {
                    ui.colored_label(egui::Color32::from_rgb(255, 120, 120), e);
                } else {
                    ui.weak(&self.status);
                }
            });
        });

        egui::TopBottomPanel::bottom("bottom").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.small("Blu = rimappato, rosso = disabilitato, verde = passthrough esplicito. ");
                ui.small("Se il remapper è attivo, la cattura vede i tasti già rimappati: usa SIGUSR1 (emergenza) per catturare i tasti fisici originali.");
            });
        });

        egui::SidePanel::right("editor")
            .min_width(280.0)
            .show(ctx, |ui| self.editor_panel(ui));

        self.show_graphic_window(ctx);

        egui::CentralPanel::default().show(ctx, |ui| {
            let unit = (ui.available_width() - 20.0) / 15.0;
            let kh = 34.0;

            ui.horizontal(|ui| {
                for (label, name, w) in FUNCTION_ROW {
                    if self.key_button(ui, label, name, w * unit, kh) {
                        self.selected = Some(name.to_string());
                        self.capturing = false;
                    }
                }
            });
            ui.add_space(8.0);
            for row in MAIN_ROWS {
                ui.horizontal(|ui| {
                    for (label, name, w) in *row {
                        if self.key_button(ui, label, name, w * unit, kh) {
                            self.selected = Some(name.to_string());
                            self.capturing = false;
                        }
                    }
                });
            }
            ui.add_space(8.0);
            ui.weak("Tasti extra:");
            ui.horizontal_wrapped(|ui| {
                for name in EXTRA_KEYS {
                    if self.key_button(ui, &key_display_name(name), name, 70.0, kh) {
                        self.selected = Some(name.to_string());
                        self.capturing = false;
                    }
                }
            });
        });

        ctx.request_repaint_after(std::time::Duration::from_millis(16));
    }
}

impl RemapperGui {
    /// Disegna un tasto; ritorna true se cliccato.
    fn key_button(&self, ui: &mut egui::Ui, label: &str, name: &str, w: f32, h: f32) -> bool {
        let selected = self.selected.as_deref() == Some(name);
        let fill = if selected { egui::Color32::from_rgb(180, 140, 40) } else { self.key_color(name) };
        let btn = egui::Button::new(egui::RichText::new(label).size(11.0))
            .min_size(egui::vec2(w, h))
            .fill(fill);
        let hover = match &self.action_label(name) {
            Some(a) => format!("{name}\n→ {a}"),
            None => name.to_string(),
        };
        ui.add(btn).on_hover_text(hover).clicked()
    }

    /// Finestrella con mini-tastiera grafica: clicchi i modificatori (toggle)
    /// e i tasti da eseguire, poi Applica.
    fn show_graphic_window(&mut self, ctx: &egui::Context) {
        if !self.graphic_open {
            return;
        }
        let Some(key) = self.selected.clone() else {
            self.graphic_open = false;
            return;
        };
        let mut open = self.graphic_open;
        egui::Window::new(format!("Assegna a {}", key_display_name(&key)))
            .open(&mut open)
            .resizable(false)
            .show(ctx, |ui| {
                let unit = 38.0;
                let kh = 30.0;

                // mini-tastiera: modificatori in evidenza come toggle
                for (label, name, w) in FUNCTION_ROW {
                    if graphic_key(ui, label, name, w * unit * 0.8, kh, self.graphic_mods.contains(*name)) {
                        toggle_or_push(&mut self.graphic_mods, &mut self.graphic_keys, name);
                    }
                }
                for row in MAIN_ROWS {
                    ui.horizontal(|ui| {
                        for (label, name, w) in *row {
                            let active = self.graphic_mods.contains(*name)
                                || self.graphic_keys.iter().any(|k| k == name);
                            if graphic_key(ui, label, name, w * unit * 0.8, kh, active) {
                                toggle_or_push(&mut self.graphic_mods, &mut self.graphic_keys, name);
                            }
                        }
                    });
                }
                ui.add_space(6.0);

                // anteprima combo
                let mut combo: Vec<String> = self.graphic_mods.iter().cloned().collect();
                combo.extend(self.graphic_keys.iter().cloned());
                if combo.is_empty() {
                    ui.weak("Nessun tasto selezionato (Applica = rimuovi assegnazione)");
                } else {
                    ui.strong(
                        combo.iter().map(|k| key_display_name(k)).collect::<Vec<_>>().join(" + "),
                    );
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.button("Applica").clicked() {
                        if combo.is_empty() {
                            self.remove_assignment();
                        } else {
                            self.apply_combo(combo);
                        }
                        self.graphic_open = false;
                    }
                    if ui.button("Pulisci").clicked() {
                        self.graphic_mods.clear();
                        self.graphic_keys.clear();
                    }
                    if ui.button("Chiudi").clicked() {
                        self.graphic_open = false;
                    }
                });
            });
        self.graphic_open = open;
    }

    fn editor_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("Assegnazione");
        ui.separator();

        let Some(key) = self.selected.clone() else {
            ui.weak("Clicca un tasto sulla tastiera per configurarlo.");
            return;
        };

        ui.heading(&key_display_name(&key));
        ui.small(&key);
        ui.add_space(6.0);

        match self.action_label(&key) {
            Some(a) => ui.label(format!("Attuale: {a}")),
            None => ui.label("Attuale: predefinito (passthrough implicito)"),
        };
        ui.add_space(10.0);

        if self.capturing {
            ui.label("Clicca su questa finestra e premi la combinazione… (Esc annulla)");
            if !self.held_modifiers.is_empty() {
                let mods: Vec<String> = self
                    .held_modifiers
                    .iter()
                    .map(|m| key_display_name(m))
                    .collect();
                ui.strong(mods.join(" + ") + " + …");
            }
            if ui.button("Annulla").clicked() {
                self.capturing = false;
                self.held_modifiers.clear();
            }
        } else if ui.button("Assegna combinazione").clicked() {
            self.capturing = true;
            self.held_modifiers.clear();
        }
        if ui.button("Assegna graficamente…").clicked() {
            self.graphic_open = true;
            self.graphic_mods.clear();
            self.graphic_keys.clear();
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button("Disabilita").clicked() {
                self.set_disabled();
            }
            if ui.button("Passthrough").clicked() {
                self.set_passthrough();
            }
        });
        ui.add_space(4.0);
        if ui.button("Rimuovi assegnazione").clicked() {
            self.remove_assignment();
        }
    }
}

fn main() -> eframe::Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let cfg_path = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(ctrldisagio::config::default_path);

    // la GUI deve ricevere i click: collega il canale al campo selected
    // tramite un trampoline aggiornato ogni frame.
    let app = RemapperGui::new(cfg_path.clone());
    let native = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([900.0, 480.0])
            .with_title("CtrlDisagio — configurazione"),
        ..Default::default()
    };
    eprintln!("config: {}", cfg_path.display());
    eframe::run_native("ctrldisagio-gui", native, Box::new(move |_cc| Ok(Box::new(app))))
}
