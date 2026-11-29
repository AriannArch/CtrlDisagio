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

/// Layout ANSI: backslash sopra Invio, Invio largo, niente tasto < >.
const ANSI_ROWS: &[&[KeyDef]] = &[
    &[
        ("`", "KEY_GRAVE", 1.0), ("1", "KEY_1", 1.0), ("2", "KEY_2", 1.0),
        ("3", "KEY_3", 1.0), ("4", "KEY_4", 1.0), ("5", "KEY_5", 1.0),
        ("6", "KEY_6", 1.0), ("7", "KEY_7", 1.0), ("8", "KEY_8", 1.0),
        ("9", "KEY_9", 1.0), ("0", "KEY_0", 1.0), ("-", "KEY_MINUS", 1.0),
        ("=", "KEY_EQUAL", 1.0), ("Backspace", "KEY_BACKSPACE", 2.0),
    ],
    &[
        ("Tab", "KEY_TAB", 1.5), ("Q", "KEY_Q", 1.0), ("W", "KEY_W", 1.0),
        ("E", "KEY_E", 1.0), ("R", "KEY_R", 1.0), ("T", "KEY_T", 1.0),
        ("Y", "KEY_Y", 1.0), ("U", "KEY_U", 1.0), ("I", "KEY_I", 1.0),
        ("O", "KEY_O", 1.0), ("P", "KEY_P", 1.0), ("[", "KEY_LEFTBRACE", 1.0),
        ("]", "KEY_RIGHTBRACE", 1.0), ("\\", "KEY_BACKSLASH", 1.5),
    ],
    &[
        ("Caps", "KEY_CAPSLOCK", 1.75), ("A", "KEY_A", 1.0), ("S", "KEY_S", 1.0),
        ("D", "KEY_D", 1.0), ("F", "KEY_F", 1.0), ("G", "KEY_G", 1.0),
        ("H", "KEY_H", 1.0), ("J", "KEY_J", 1.0), ("K", "KEY_K", 1.0),
        ("L", "KEY_L", 1.0), (";", "KEY_SEMICOLON", 1.0), ("'", "KEY_APOSTROPHE", 1.0),
        ("Enter", "KEY_ENTER", 2.25),
    ],
    &[
        ("Shift", "KEY_LEFTSHIFT", 2.25), ("Z", "KEY_Z", 1.0), ("X", "KEY_X", 1.0),
        ("C", "KEY_C", 1.0), ("V", "KEY_V", 1.0), ("B", "KEY_B", 1.0),
        ("N", "KEY_N", 1.0), ("M", "KEY_M", 1.0), (",", "KEY_COMMA", 1.0),
        (".", "KEY_DOT", 1.0), ("/", "KEY_SLASH", 1.0), ("Shift", "KEY_RIGHTSHIFT", 2.75),
    ],
    &[
        ("Ctrl", "KEY_LEFTCTRL", 1.25), ("Win", "KEY_LEFTMETA", 1.25),
        ("Alt", "KEY_LEFTALT", 1.25), ("Space", "KEY_SPACE", 6.25),
        ("Alt", "KEY_RIGHTALT", 1.25), ("Win", "KEY_RIGHTMETA", 1.25),
        ("Menu", "KEY_COMPOSE", 1.25), ("Ctrl", "KEY_RIGHTCTRL", 1.25),
    ],
];

fn rows_for(layout: LayoutKind) -> &'static [&'static [KeyDef]] {
    match layout {
        LayoutKind::Iso => MAIN_ROWS,
        LayoutKind::Ansi => ANSI_ROWS,
    }
}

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

// ---------------------------------------------------------------- i18n / layout / tema

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lang { It, En }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LayoutKind { Iso, Ansi }

/// Temi dell'interfaccia (GUI only).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Theme {
    Dark,      // scuro classico
    Light,     // chiaro classico
    Cyberpunk, // viola notte, magenta e ciano al neon
    Hacker,    // terminale verde su nero
    Ocean,     // chiaro, azzurro profondo
    Dracula,   // viola Dracula, rosa e verde acido
}

impl Theme {
    const ALL: [Theme; 6] = [
        Theme::Dark,
        Theme::Light,
        Theme::Cyberpunk,
        Theme::Hacker,
        Theme::Ocean,
        Theme::Dracula,
    ];

    fn label(self, lang: Lang) -> &'static str {
        match (self, lang) {
            (Theme::Dark, Lang::It) => "Scuro",
            (Theme::Dark, Lang::En) => "Dark",
            (Theme::Light, Lang::It) => "Chiaro",
            (Theme::Light, Lang::En) => "Light",
            (Theme::Cyberpunk, _) => "Cyberpunk",
            (Theme::Hacker, Lang::It) => "Hacker (verde)",
            (Theme::Hacker, Lang::En) => "Hacker (green)",
            (Theme::Ocean, Lang::It) => "Oceano",
            (Theme::Ocean, Lang::En) => "Ocean",
            (Theme::Dracula, _) => "Dracula",
        }
    }

    fn is_dark(self) -> bool {
        !matches!(self, Theme::Light | Theme::Ocean)
    }

    fn apply(self, ctx: &egui::Context) {
        let mut v = if self.is_dark() {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        match self {
            Theme::Cyberpunk => {
                v.panel_fill = egui::Color32::from_rgb(15, 5, 30);
                v.extreme_bg_color = egui::Color32::from_rgb(10, 3, 20);
                v.selection.bg_fill = egui::Color32::from_rgb(255, 0, 200);
                v.selection.stroke =
                    egui::Stroke::new(1.0, egui::Color32::from_rgb(255, 255, 255));
                v.widgets.inactive.fg_stroke =
                    egui::Stroke::new(1.0, egui::Color32::from_rgb(0, 230, 255));
                v.widgets.hovered.fg_stroke =
                    egui::Stroke::new(1.5, egui::Color32::from_rgb(255, 0, 200));
            }
            Theme::Hacker => {
                v.panel_fill = egui::Color32::from_rgb(0, 10, 0);
                v.extreme_bg_color = egui::Color32::from_rgb(0, 5, 0);
                v.selection.bg_fill = egui::Color32::from_rgb(0, 160, 40);
                v.widgets.inactive.fg_stroke =
                    egui::Stroke::new(1.0, egui::Color32::from_rgb(0, 255, 70));
                v.widgets.hovered.fg_stroke =
                    egui::Stroke::new(1.5, egui::Color32::from_rgb(120, 255, 140));
            }
            Theme::Dracula => {
                v.panel_fill = egui::Color32::from_rgb(40, 42, 54);
                v.extreme_bg_color = egui::Color32::from_rgb(30, 31, 41);
                v.selection.bg_fill = egui::Color32::from_rgb(255, 121, 198);
                v.widgets.inactive.fg_stroke =
                    egui::Stroke::new(1.0, egui::Color32::from_rgb(189, 147, 249));
            }
            Theme::Ocean => {
                v.selection.bg_fill = egui::Color32::from_rgb(0, 120, 200);
                v.widgets.inactive.fg_stroke =
                    egui::Stroke::new(1.0, egui::Color32::from_rgb(10, 80, 150));
            }
            _ => {}
        }
        ctx.set_visuals(v);
    }

    fn key_colors(self) -> KeyColors {
        match self {
            Theme::Dark => KeyColors {
                mapped: egui::Color32::from_rgb(40, 90, 150),
                disabled: egui::Color32::from_rgb(120, 40, 40),
                passthrough: egui::Color32::from_rgb(70, 110, 70),
                base: egui::Color32::from_rgb(60, 60, 60),
                selected: egui::Color32::from_rgb(180, 140, 40),
            },
            Theme::Light => KeyColors {
                mapped: egui::Color32::from_rgb(140, 190, 240),
                disabled: egui::Color32::from_rgb(240, 160, 160),
                passthrough: egui::Color32::from_rgb(160, 220, 160),
                base: egui::Color32::from_rgb(225, 225, 225),
                selected: egui::Color32::from_rgb(250, 210, 110),
            },
            Theme::Cyberpunk => KeyColors {
                mapped: egui::Color32::from_rgb(0, 200, 255),
                disabled: egui::Color32::from_rgb(200, 20, 80),
                passthrough: egui::Color32::from_rgb(150, 0, 220),
                base: egui::Color32::from_rgb(35, 20, 60),
                selected: egui::Color32::from_rgb(255, 230, 0),
            },
            Theme::Hacker => KeyColors {
                mapped: egui::Color32::from_rgb(0, 180, 60),
                disabled: egui::Color32::from_rgb(140, 0, 0),
                passthrough: egui::Color32::from_rgb(0, 120, 60),
                base: egui::Color32::from_rgb(12, 32, 12),
                selected: egui::Color32::from_rgb(190, 255, 80),
            },
            Theme::Ocean => KeyColors {
                mapped: egui::Color32::from_rgb(30, 120, 200),
                disabled: egui::Color32::from_rgb(220, 120, 120),
                passthrough: egui::Color32::from_rgb(100, 190, 170),
                base: egui::Color32::from_rgb(210, 230, 250),
                selected: egui::Color32::from_rgb(255, 200, 90),
            },
            Theme::Dracula => KeyColors {
                mapped: egui::Color32::from_rgb(98, 114, 255),
                disabled: egui::Color32::from_rgb(255, 85, 85),
                passthrough: egui::Color32::from_rgb(80, 250, 123),
                base: egui::Color32::from_rgb(68, 71, 90),
                selected: egui::Color32::from_rgb(255, 121, 198),
            },
        }
    }
}

/// Traduzioni dell'interfaccia.
fn t(lang: Lang, key: &str) -> &'static str {
    match (lang, key) {
        (_, "app_title") => "CtrlDisagio",
        (_, "save") => if lang == Lang::It { "Salva" } else { "Save" },
        (_, "keyboard") => if lang == Lang::It { "Tastiera" } else { "Keyboard" },
        (_, "no_kbd") => if lang == Lang::It { "(nessuna — scegline una)" } else { "(none — pick one)" },
        (_, "kbd_selected") => if lang == Lang::It { "tastiera selezionata: {0}. Salva per renderla effettiva." } else { "keyboard selected: {0}. Save to apply." },
        (_, "layout") => "Layout",
        (_, "extra_keys") => if lang == Lang::It { "Tasti extra:" } else { "Extra keys:" },
        (_, "legend") => if lang == Lang::It { "Blu = rimappato, rosso = disabilitato, verde = passthrough esplicito." } else { "Blue = remapped, red = disabled, green = explicit passthrough." },
        (_, "emergency_note") => if lang == Lang::It { "Se il remapper è attivo, la cattura vede i tasti già rimappati: usa SIGUSR1 (emergenza) per catturare i tasti fisici originali." } else { "With the remapper running, capture sees already-remapped keys: use SIGUSR1 (emergency) to capture the original physical keys." },
        (_, "assign_panel") => if lang == Lang::It { "Assegnazione" } else { "Assignment" },
        (_, "click_to_config") => if lang == Lang::It { "Clicca un tasto sulla tastiera per configurarlo." } else { "Click a key on the keyboard to configure it." },
        (_, "current") => if lang == Lang::It { "Attuale" } else { "Current" },
        (_, "default_beh") => if lang == Lang::It { "predefinito (passthrough implicito)" } else { "default (implicit passthrough)" },
        (_, "assign_graphic") => if lang == Lang::It { "Assegna graficamente…" } else { "Assign graphically…" },
        (_, "assign_capture") => if lang == Lang::It { "Assegna combinazione" } else { "Capture combination" },
        (_, "disable") => if lang == Lang::It { "Disabilita" } else { "Disable" },
        (_, "passthrough") => "Passthrough",
        (_, "remove") => if lang == Lang::It { "Rimuovi assegnazione" } else { "Remove assignment" },
        (_, "disabled_label") => "DISABILITATO",
        (_, "pt_label") => if lang == Lang::It { "passthrough esplicito" } else { "explicit passthrough" },
        (_, "seq_of") => if lang == Lang::It { "sequenza ({} passi)" } else { "sequence ({} steps)" },
        (_, "capture_hint") => if lang == Lang::It { "Clicca su questa finestra e premi la combinazione… (Esc annulla)" } else { "Click this window and press the combination… (Esc cancels)" },
        (_, "graphic_none") => if lang == Lang::It { "Nessun tasto selezionato (Applica = rimuovi assegnazione)" } else { "No keys selected (Apply = remove assignment)" },
        (_, "apply") => if lang == Lang::It { "Applica" } else { "Apply" },
        (_, "clear") => if lang == Lang::It { "Pulisci" } else { "Clear" },
        (_, "close") => if lang == Lang::It { "Chiudi" } else { "Close" },
        (_, "assigned_combo") => if lang == Lang::It { "applicato: {0} → combo. Salva per rendere effettivo." } else { "applied: {0} → combo. Save to make it effective." },
        (_, "assigned_disabled") => if lang == Lang::It { "{0} disabilitato. Salva per rendere effettivo." } else { "{0} disabled. Save to make it effective." },
        (_, "assigned_pt") => if lang == Lang::It { "{0} in passthrough. Salva per rendere effettivo." } else { "{0} set to passthrough. Save to make it effective." },
        (_, "assigned_removed") => if lang == Lang::It { "{0} riportato al comportamento predefinito (passthrough implicito)." } else { "{0} reset to default behavior (implicit passthrough)." },
        (_, "saved") => if lang == Lang::It { "salvato in {0}. Remapper attivo si ricarica da solo." } else { "saved to {0}. The running remapper reloads automatically." },
        (_, "save_failed") => if lang == Lang::It { "salvataggio fallito: {0}" } else { "save failed: {0}" },
        (_, "capture_cancelled") => if lang == Lang::It { "cattura annullata" } else { "capture cancelled" },
        (_, "space") => if lang == Lang::It { "Spazio" } else { "Space" },
        (_, "backup_note") => if lang == Lang::It { "config non valida: {0} — modifiche partiranno da zero" } else { "invalid config: {0} — changes start from scratch" },
        (_, "profiles") => if lang == Lang::It { "Profili" } else { "Profiles" },
        (_, "switch_key") => if lang == Lang::It { "Tasto cambio profilo" } else { "Profile switch key" },
        (_, "switch_capture") => if lang == Lang::It { "Cattura tasto…" } else { "Capture key…" },
        (_, "switch_none") => if lang == Lang::It { "Nessuno" } else { "None" },
        (_, "switch_hint") => if lang == Lang::It { "Premi un tasto singolo (senza modificatori) con questa finestra a fuoco; Esc annulla." } else { "Press a single key (no modifiers) with this window focused; Esc cancels." },
        (_, "editing_profile") => if lang == Lang::It { "Stai modificando" } else { "Editing" },
        (_, "profile_name") => if lang == Lang::It { "Nome profilo" } else { "Profile name" },
        (_, "assign_tap_hold") => if lang == Lang::It { "Tap-hold (tocco + tenuta)" } else { "Tap-hold (tap + hold)" },
        (_, "tap_capture_hint") => if lang == Lang::It { "Premi il tasto del TOCCO (singolo, senza modificatori)… (Esc annulla)" } else { "Press the TAP key (single, no modifiers)… (Esc cancels)" },
        (_, "tap_capture_ok") => if lang == Lang::It { "tocco registrato. Ora premi la combo della TENUTA…" } else { "tap captured. Now press the HOLD combination…" },
        (_, "hold_capture_hint") => if lang == Lang::It { "Premi la combo della TENUTA… (Esc annulla)" } else { "Press the HOLD combination… (Esc cancels)" },
        (_, "tap_hold_applied") => if lang == Lang::It { "{0}: tap-hold applicato. Salva per rendere effettivo." } else { "{0}: tap-hold applied. Save to make it effective." },
        _ => "",
    }
}

// ---------------------------------------------------------------- app

/// Cosa stiamo catturando con la tastiera (via primaria: eventi finestra egui).
#[derive(Debug, Clone, PartialEq, Eq)]
enum CaptureMode {
    /// nessuna cattura attiva
    None,
    /// combo completa (modificatori ammessi)
    Combo,
    /// tasto di switch profilo: singolo tasto, senza modificatori
    SwitchKey,
    /// tap-hold, fase 1: il tasto del "tocco" (singolo, senza modificatori)
    TapHoldTap,
    /// tap-hold, fase 2: la combo della "tenuta" (tap già catturato)
    TapHoldHold { tap: String },
}

struct RemapperGui {
    cfg_path: PathBuf,
    cfg: Config,
    status: String,
    error: Option<String>,
    selected: Option<String>,
    /// cattura in corso e suo tipo
    capture: CaptureMode,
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
    /// cache dell'elenco dispositivi per il menu (rescan ogni 2s: aprire
    /// tutti i nodi evdev a ogni frame costa centinaia di syscall al secondo)
    cached_devices: Vec<ctrldisagio::device::DeviceInfo>,
    last_device_scan: std::time::Instant,
    /// profilo in modifica (0..=2)
    profile: usize,
    /// lingua interfaccia
    lang: Lang,
    /// layout fisico disegnato
    layout: LayoutKind,
    /// tema interfaccia
    theme: Theme,
    /// palette corrente (aggiornata a ogni frame)
    colors: Option<KeyColors>,
}

#[derive(Debug, Clone, Copy)]
struct KeyColors {
    mapped: egui::Color32,
    disabled: egui::Color32,
    passthrough: egui::Color32,
    base: egui::Color32,
    selected: egui::Color32,
}

impl KeyColors {
    fn dark() -> Self {
        Self {
            mapped: egui::Color32::from_rgb(40, 90, 150),
            disabled: egui::Color32::from_rgb(120, 40, 40),
            passthrough: egui::Color32::from_rgb(70, 110, 70),
            base: egui::Color32::from_rgb(60, 60, 60),
            selected: egui::Color32::from_rgb(180, 140, 40),
        }
    }
}

fn key_display_name(name: &str) -> String {
    name.trim_start_matches("KEY_").to_string()
}

impl RemapperGui {
    /// Profilo in modifica.
    fn p(&self) -> &ctrldisagio::config::ProfileCfg {
        &self.cfg.profiles[self.profile]
    }

    fn p_mut(&mut self) -> &mut ctrldisagio::config::ProfileCfg {
        &mut self.cfg.profiles[self.profile]
    }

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
            capture: CaptureMode::None,
            graphic_open: false,
            graphic_mods: BTreeSet::new(),
            graphic_keys: Vec::new(),
            held_modifiers: BTreeSet::new(),
            last_scan: std::time::Instant::now(),
            reverse_keys,
            devices,
            cached_devices: ctrldisagio::device::list_all(),
            last_device_scan: std::time::Instant::now(),
            profile: 0,
            lang: if std::env::var("LANG")
                .map(|l| l.to_lowercase().starts_with("en"))
                .unwrap_or(false)
            {
                Lang::En
            } else {
                Lang::It
            },
            layout: LayoutKind::Iso,
            theme: Theme::Dark,
            colors: None,
        }
    }

    fn action_label(&self, name: &str) -> Option<String> {
        let lang = self.lang;
        if self.p().disabled.contains(name) {
            return Some(t(lang, "disabled_label").into());
        }
        if self.p().passthrough.contains(name) {
            return Some(t(lang, "pt_label").into());
        }
        match self.p().mappings.get(name) {
            Some(Action::Combo(keys)) => Some(
                keys.iter().map(|k| key_display_name(k)).collect::<Vec<_>>().join(" + "),
            ),
            Some(Action::TapHold { tap, hold }) => Some(format!(
                "tap: {} / hold: {}",
                key_display_name(tap),
                hold.iter().map(|k| key_display_name(k)).collect::<Vec<_>>().join("+")
            )),
            Some(Action::Sequence(steps)) => Some(format!(
                "{}, {}: {}",
                t(self.lang, "seq_of").replace("{}", &steps.len().to_string()),
                steps.len(),
                steps
                    .iter()
                    .map(|s| s.iter().map(|k| key_display_name(k)).collect::<Vec<_>>().join("+"))
                    .collect::<Vec<_>>()
                    .join(" → ")
            )),
            Some(Action::Disabled) => Some(t(self.lang, "disabled_label").into()),
            None => None,
        }
    }

    /// Cattura gli eventi della finestra egui (tastiera di sistema: funziona
    /// sempre, nessun permesso richiesto), instradati in base a `capture`.
    /// Escape annulla. Le fasi tap-hold: prima un tasto singolo (tocco),
    /// poi una combo (tenuta).
    fn poll_window_capture(&mut self, ctx: &egui::Context) {
        if self.capture == CaptureMode::None {
            return;
        }
        let events = ctx.input(|i| i.raw.events.clone());
        for ev in events {
            let egui::Event::Key { key, pressed, modifiers, .. } = ev else { continue };
            // aggiorna l'anteprima dei modificatori tenuti
            self.held_modifiers = modifiers_set(&modifiers);
            if pressed && key == egui::Key::Escape {
                self.capture = CaptureMode::None;
                self.held_modifiers.clear();
                self.status = t(self.lang, "capture_cancelled").into();
                return;
            }
            if !pressed {
                continue;
            }
            let Some(name) = egui_key_to_evdev(key) else { continue };
            let clean = modifiers.is_none(); // nessun modificatore tenuto
            match self.capture.clone() {
                CaptureMode::None => return,
                CaptureMode::SwitchKey => {
                    // per lo switch serve un tasto singolo, senza modificatori
                    if !clean {
                        continue; // aspetta un tasto "pulito"
                    }
                    self.p_mut().switch_key = name.clone();
                    self.capture = CaptureMode::None;
                    self.held_modifiers.clear();
                    self.status = format!("switch = {}. Salva per rendere effettivo.", name);
                    return;
                }
                CaptureMode::TapHoldTap => {
                    if !clean {
                        continue;
                    }
                    self.capture = CaptureMode::TapHoldHold { tap: name.clone() };
                    self.held_modifiers.clear();
                    self.status = t(self.lang, "tap_capture_ok").into();
                    return;
                }
                CaptureMode::TapHoldHold { tap } => {
                    let mut hold = modifiers_list(&modifiers);
                    hold.push(name.clone());
                    let key = self.selected.clone().unwrap_or_default();
                    self.p_mut().disabled.remove(&key);
                    self.p_mut().passthrough.remove(&key);
                    self.p_mut().mappings.insert(key.clone(), Action::TapHold { tap, hold });
                    self.capture = CaptureMode::None;
                    self.held_modifiers.clear();
                    self.status = t(self.lang, "tap_hold_applied").replace("{0}", &key).to_string();
                    return;
                }
                CaptureMode::Combo => {
                    let mut combo = modifiers_list(&modifiers);
                    combo.push(name);
                    self.apply_combo(combo);
                    self.capture = CaptureMode::None;
                    self.held_modifiers.clear();
                    return;
                }
            }
        }
    }

    /// Cattura via evdev (fallback): come la via egui, ma leggendo i nodi
    /// /dev/input. Attiva solo per combo e per la fase "hold" del tap-hold.
    fn poll_capture(&mut self) {
        if !matches!(self.capture, CaptureMode::Combo | CaptureMode::TapHoldHold { .. }) {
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
            if let CaptureMode::TapHoldHold { tap } = self.capture.clone() {
                let key = self.selected.clone().unwrap_or_default();
                self.p_mut().disabled.remove(&key);
                self.p_mut().passthrough.remove(&key);
                self.p_mut().mappings.insert(key.clone(), Action::TapHold { tap, hold: combo });
                self.status = t(self.lang, "tap_hold_applied").replace("{0}", &key).to_string();
            } else {
                self.apply_combo(combo);
            }
            self.capture = CaptureMode::None;
            self.held_modifiers.clear();
        }
    }

    fn apply_combo(&mut self, combo: Vec<String>) {
        let Some(key) = self.selected.clone() else { return };
        self.p_mut().disabled.remove(&key);
        self.p_mut().passthrough.remove(&key);
        self.p_mut().mappings.insert(key.clone(), Action::Combo(combo));
        self.status = t(self.lang, "assigned_combo").replace("{0}", &key).to_string();
    }

    fn set_disabled(&mut self) {
        let Some(key) = self.selected.clone() else { return };
        self.p_mut().mappings.remove(&key);
        self.p_mut().passthrough.remove(&key);
        self.p_mut().disabled.insert(key.clone());
        self.status = t(self.lang, "assigned_disabled").replace("{0}", &key).to_string();
    }

    fn set_passthrough(&mut self) {
        let Some(key) = self.selected.clone() else { return };
        self.p_mut().mappings.remove(&key);
        self.p_mut().disabled.remove(&key);
        self.p_mut().passthrough.insert(key.clone());
        self.status = t(self.lang, "assigned_pt").replace("{0}", &key).to_string();
    }

    fn remove_assignment(&mut self) {
        let Some(key) = self.selected.clone() else { return };
        self.p_mut().mappings.remove(&key);
        self.p_mut().disabled.remove(&key);
        self.p_mut().passthrough.remove(&key);
        self.status = t(self.lang, "assigned_removed").replace("{0}", &key).to_string();
    }

    fn save(&mut self) {
        match save_config(&self.cfg_path, &self.cfg) {
            Ok(()) => {
                self.error = None;
                self.status = t(self.lang, "saved").replace("{0}", &self.cfg_path.display().to_string()).to_string();
            }
            Err(e) => self.error = Some(t(self.lang, "save_failed").replace("{0}", &e).to_string()),
        }
    }

    fn key_color(&self, name: &str) -> egui::Color32 {
        let c = self.colors.unwrap_or(KeyColors::dark());
        if self.p().disabled.contains(name) {
            c.disabled
        } else if self.p().mappings.contains_key(name) {
            c.mapped
        } else if self.p().passthrough.contains(name) {
            c.passthrough
        } else {
            c.base
        }
    }
}

/// Bottone della mini-tastiera grafica. I modificatori sono toggle; gli altri
/// tasti si aggiungono alla combo (evidenziati se già scelti).
fn graphic_key(
    ui: &mut egui::Ui,
    label: &str,
    _name: &str,
    w: f32,
    h: f32,
    active: bool,
    colors: KeyColors,
) -> bool {
    let fill = if active { colors.passthrough } else { colors.base };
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
    let name = match key {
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
                return Some(format!("KEY_{name}"));
            }
            return None;
        }
    };
    Some(name.to_string())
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

/// Serializza (via lib) e scrive la config: backup del file precedente,
/// scrittura su file temporaneo e rename atomico (un crash a metà scrittura
/// non può corrompere il TOML).
fn save_config(path: &std::path::Path, cfg: &Config) -> Result<(), String> {
    let toml = ctrldisagio::config::to_toml(cfg);

    // backup del file precedente prima di sovrascrivere
    if path.exists() {
        let backup = path.with_extension("toml.bak");
        let _ = std::fs::copy(path, &backup);
    }
    // rename() nello stesso filesystem è atomico
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, toml).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("{} → {}: {e}", tmp.display(), path.display()))
}

// ---------------------------------------------------------------- eframe

impl eframe::App for RemapperGui {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_window_capture(ctx);
        self.poll_capture();

        // tema
        self.theme.apply(ctx);
        let lang = self.lang;
        self.colors = Some(self.theme.key_colors());

        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.heading(t(lang, "app_title"));
                ui.separator();
                // Lingua
                if ui
                    .selectable_label(lang == Lang::It, "IT")
                    .clicked() { self.lang = Lang::It; }
                if ui
                    .selectable_label(lang == Lang::En, "EN")
                    .clicked() { self.lang = Lang::En; }
                ui.separator();
                // Tema
                egui::ComboBox::from_id_salt("theme_picker")
                    .selected_text(self.theme.label(lang))
                    .width(130.0)
                    .show_ui(ui, |ui| {
                        for theme in Theme::ALL {
                            if ui
                                .selectable_label(self.theme == theme, theme.label(lang))
                                .clicked()
                            {
                                self.theme = theme;
                            }
                        }
                    });
                // Layout fisico
                ui.separator();
                ui.label(t(lang, "layout"));
                if ui
                    .selectable_label(self.layout == LayoutKind::Iso, "ISO")
                    .clicked() { self.layout = LayoutKind::Iso; }
                if ui
                    .selectable_label(self.layout == LayoutKind::Ansi, "ANSI")
                    .clicked() { self.layout = LayoutKind::Ansi; }
                ui.separator();
                // Selettore della tastiera da rimappare (lista cache: rescan
                // ogni 2s — aprire tutti i nodi evdev a ogni frame costa troppo)
                if self.last_device_scan.elapsed() > std::time::Duration::from_secs(2) {
                    self.cached_devices = ctrldisagio::device::list_all();
                    self.last_device_scan = std::time::Instant::now();
                }
                let devices = self.cached_devices.clone();
                let current = if self.cfg.device_name.is_empty() {
                    t(lang, "no_kbd").to_string()
                } else {
                    self.cfg.device_name.clone()
                };
                egui::ComboBox::from_id_salt("device_picker")
                    .selected_text(format!("{}: {current}", t(lang, "keyboard")))
                    .width(360.0)
                    .show_ui(ui, |ui| {
                        for d in &devices {
                            let label = format!("{} — {}", d.name, d.path.display());
                            if ui
                                .selectable_label(self.cfg.device_name == d.name, label)
                                .clicked()
                            {
                                self.cfg.device_name = d.name.clone();
                                self.cfg.device_path = String::new();
                                self.status = t(lang, "kbd_selected").replace("{0}", &d.name).to_string();
                            }
                        }
                    });
                ui.separator();
                // Tab profili: seleziona quale profilo stai modificando
                ui.label(t(lang, "profiles"));
                for i in 0..3 {
                    let name = &self.cfg.profiles[i].name;
                    let label = if name.is_empty() { format!("{}", i + 1) } else { name.clone() };
                    if ui
                        .selectable_label(self.profile == i, label)
                        .clicked()
                    {
                        self.profile = i;
                    }
                }
                ui.separator();
                if ui.button(t(lang, "save")).clicked() {
                    self.save();
                }
                if let Some(e) = &self.error {
                    ui.colored_label(egui::Color32::from_rgb(255, 120, 120), e);
                } else {
                    ui.weak(&self.status);
                }
            });
            ui.add_space(4.0);
        });

        egui::TopBottomPanel::bottom("bottom").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.small(t(lang, "legend"));
                ui.small(t(lang, "emergency_note"));
            });
        });

        egui::SidePanel::right("editor")
            .min_width(280.0)
            .show(ctx, |ui| self.editor_panel(ui));

        self.show_graphic_window(ctx);

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let unit = (ui.available_width() - 16.0) / 15.0;
            let kh = 34.0;

            ui.horizontal(|ui| {
                for (label, name, w) in FUNCTION_ROW {
                    if self.key_button(ui, label, name, w * unit, kh) {
                        self.selected = Some(name.to_string());
                        self.capture = CaptureMode::None;
                    }
                }
            });
            ui.add_space(6.0);
            for row in rows_for(self.layout) {
                ui.horizontal(|ui| {
                    for (label, name, w) in *row {
                        if self.key_button(ui, label, name, w * unit, kh) {
                            self.selected = Some(name.to_string());
                            self.capture = CaptureMode::None;
                        }
                    }
                });
            }
            ui.add_space(6.0);
            ui.weak(t(lang, "extra_keys"));
            ui.horizontal_wrapped(|ui| {
                for name in EXTRA_KEYS {
                    if self.key_button(ui, &key_display_name(name), name, 70.0, kh) {
                        self.selected = Some(name.to_string());
                        self.capture = CaptureMode::None;
                    }
                }
            });
        });

        // repaint frequente solo quando serve (cattura, finestrella);
        // a riposo 200ms: la UI resta reattiva agli input ma la CPU va a zero
        let busy = self.capture != CaptureMode::None || self.graphic_open;
        ctx.request_repaint_after(std::time::Duration::from_millis(if busy { 16 } else { 200 }));
    }
}

impl RemapperGui {
    /// Anteprima dei modificatori fisicamente tenuti durante una cattura.
    fn show_held_modifiers(&self, ui: &mut egui::Ui) {
        if !self.held_modifiers.is_empty() {
            let mods: Vec<String> = self
                .held_modifiers
                .iter()
                .map(|m| key_display_name(m))
                .collect();
            ui.strong(mods.join(" + ") + " + …");
        }
    }

    /// Disegna un tasto; ritorna true se cliccato.
    fn key_button(&self, ui: &mut egui::Ui, label: &str, name: &str, w: f32, h: f32) -> bool {
        let label = if name == "KEY_SPACE" { t(self.lang, "space") } else { label };
        let selected = self.selected.as_deref() == Some(name);
        let fill = if selected { self.colors.unwrap_or_else(KeyColors::dark).selected } else { self.key_color(name) };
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
        let lang = self.lang;
        let colors = self.colors.unwrap_or_else(KeyColors::dark);
        let Some(key) = self.selected.clone() else {
            self.graphic_open = false;
            return;
        };
        let mut open = self.graphic_open;
        egui::Window::new(format!(
            "{} — {}",
            t(lang, "assign_graphic").trim_end_matches('…').trim_end_matches("…"),
            key_display_name(&key)
        ))
        .open(&mut open)
        .resizable(false)
        .default_width(560.0)
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let unit = (ui.available_width() - 8.0) / 15.0;
            let kh = 26.0;

            // mini-tastiera del layout scelto: modificatori come toggle
            ui.horizontal(|ui| {
                for (label, name, w) in FUNCTION_ROW {
                    let active = self.graphic_mods.contains(*name)
                        || self.graphic_keys.iter().any(|k| k == name);
                    if graphic_key(ui, label, name, w * unit, kh, active, colors) {
                        toggle_or_push(&mut self.graphic_mods, &mut self.graphic_keys, name);
                    }
                }
            });
            for row in rows_for(self.layout) {
                ui.horizontal(|ui| {
                    for (label, name, w) in *row {
                        let active = self.graphic_mods.contains(*name)
                            || self.graphic_keys.iter().any(|k| k == name);
                        if graphic_key(ui, label, name, w * unit, kh, active, colors) {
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
                ui.weak(t(lang, "graphic_none"));
            } else {
                ui.strong(
                    combo.iter().map(|k| key_display_name(k)).collect::<Vec<_>>().join(" + "),
                );
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.button(t(lang, "apply")).clicked() {
                    if combo.is_empty() {
                        self.remove_assignment();
                    } else {
                        self.apply_combo(combo);
                    }
                    self.graphic_open = false;
                }
                if ui.button(t(lang, "clear")).clicked() {
                    self.graphic_mods.clear();
                    self.graphic_keys.clear();
                }
                if ui.button(t(lang, "close")).clicked() {
                    self.graphic_open = false;
                }
            });
        });
        self.graphic_open = open;
    }

    fn editor_panel(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang;
        ui.heading(t(lang, "assign_panel"));
        ui.separator();

        // Nome del profilo in modifica
        ui.horizontal(|ui| {
            ui.label(format!("{} {}:", t(lang, "editing_profile"), self.profile + 1));
            let name = &mut self.cfg.profiles[self.profile].name;
            ui.text_edit_singleline(name);
        });
        ui.small(t(lang, "profile_name"));
        ui.separator();

        // Tasto di cambio profilo: definibile per OGNI profilo (quello
        // evidenziato dalle tab è il profilo che stai modificando)
        ui.horizontal(|ui| {
            ui.label(t(lang, "switch_key"));
            let cur = if self.p().switch_key.is_empty() {
                t(lang, "switch_none").to_string()
            } else {
                key_display_name(&self.p().switch_key)
            };
            ui.strong(&cur);
            if self.capture == CaptureMode::SwitchKey {
                if ui.button(t(lang, "close")).clicked() {
                    self.capture = CaptureMode::None;
                }
            } else if ui.button(t(lang, "switch_capture")).clicked() {
                self.capture = CaptureMode::SwitchKey;
            }
            if !self.p().switch_key.is_empty() && ui.button(t(lang, "switch_none")).clicked() {
                self.p_mut().switch_key.clear();
            }
        });
        ui.small(t(lang, "switch_hint"));
        ui.separator();

        let Some(key) = self.selected.clone() else {
            ui.weak(t(lang, "click_to_config"));
            return;
        };

        ui.heading(key_display_name(&key));
        ui.small(&key);
        ui.add_space(6.0);

        match self.action_label(&key) {
            Some(a) => ui.label(format!("{}: {a}", t(lang, "current"))),
            None => ui.label(format!("{}: {}", t(lang, "current"), t(lang, "default_beh"))),
        };
        ui.add_space(10.0);

        match self.capture.clone() {
            CaptureMode::None => {
                ui.horizontal_wrapped(|ui| {
                    if ui.button(t(lang, "assign_capture")).clicked() {
                        self.capture = CaptureMode::Combo;
                        self.held_modifiers.clear();
                    }
                    if ui.button(t(lang, "assign_tap_hold")).clicked() {
                        self.capture = CaptureMode::TapHoldTap;
                        self.held_modifiers.clear();
                    }
                });
            }
            CaptureMode::Combo => {
                ui.label(t(lang, "capture_hint"));
                self.show_held_modifiers(ui);
                if ui.button(t(lang, "close")).clicked() {
                    self.capture = CaptureMode::None;
                    self.held_modifiers.clear();
                }
            }
            CaptureMode::TapHoldTap => {
                ui.label(t(lang, "tap_capture_hint"));
                if ui.button(t(lang, "close")).clicked() {
                    self.capture = CaptureMode::None;
                }
            }
            CaptureMode::TapHoldHold { .. } => {
                ui.label(t(lang, "hold_capture_hint"));
                self.show_held_modifiers(ui);
                if ui.button(t(lang, "close")).clicked() {
                    self.capture = CaptureMode::None;
                    self.held_modifiers.clear();
                }
            }
            CaptureMode::SwitchKey => { /* gestito nella sezione switch */ }
        }
        if ui.button(t(lang, "assign_graphic")).clicked() {
            self.graphic_open = true;
            self.graphic_mods.clear();
            self.graphic_keys.clear();
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button(t(lang, "disable")).clicked() {
                self.set_disabled();
            }
            if ui.button(t(lang, "passthrough")).clicked() {
                self.set_passthrough();
            }
        });
        ui.add_space(4.0);
        if ui.button(t(lang, "remove")).clicked() {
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
