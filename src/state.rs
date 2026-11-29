//! Stato condiviso dei tasti fisici e virtuali.
//!
//! La struttura centrale è `SharedState`: tiene traccia dei tasti virtuali
//! premuti (per il rilascio d'emergenza) e del flag di ricaricamento.
//! L'accesso è protetto da un Mutex: il loop eventi è a thread singolo,
//! ma il gestore segnali e il thread IPC possono toccarlo.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

#[derive(Default)]
pub struct SharedState {
    /// Codici virtuali attualmente premuti (per release_all).
    pub pressed_virtual: HashSet<u16>,
    /// Richiesta di ricaricamento configurazione (da IPC o SIGHUP).
    pub reload_requested: AtomicBool,
    /// Richiesta di arresto pulito (SIGINT/SIGTERM).
    pub shutdown_requested: AtomicBool,
    /// Ultimo mtime conosciuto del file di configurazione.
    pub last_mtime: Option<std::time::SystemTime>,
}

static STATE: OnceLock<Mutex<SharedState>> = OnceLock::new();

fn state() -> &'static Mutex<SharedState> {
    STATE.get_or_init(|| Mutex::new(SharedState::default()))
}

pub fn with_state<R>(f: impl FnOnce(&mut SharedState) -> R) -> R {
    let mut guard = state().lock().expect("state poisoned");
    f(&mut guard)
}

pub fn shutdown_requested() -> bool {
    with_state(|s| s.shutdown_requested.load(Ordering::Relaxed))
}

pub fn request_shutdown() {
    with_state(|s| s.shutdown_requested.store(true, Ordering::Relaxed));
}

pub fn take_reload_request() -> bool {
    with_state(|s| s.reload_requested.swap(false, Ordering::Relaxed))
}

pub fn request_reload() {
    with_state(|s| s.reload_requested.store(true, Ordering::Relaxed));
}

pub fn track_virtual_press(code: u16) {
    with_state(|s| {
        s.pressed_virtual.insert(code);
    });
}

pub fn track_virtual_release(code: u16) {
    with_state(|s| {
        s.pressed_virtual.remove(&code);
    });
}

/// Verifica se l'mtime del file è cambiato dall'ultimo controllo.
/// Lo stato vive in `SharedState` (niente `static mut`).
pub fn file_mtime_changed(path: &std::path::Path) -> bool {
    let mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    with_state(|s| {
        let changed = match (s.last_mtime, &mtime) {
            (None, Some(_)) => true,
            (Some(a), Some(b)) => a != *b,
            _ => false,
        };
        s.last_mtime = mtime;
        changed
    })
}

