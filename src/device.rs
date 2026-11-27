//! Ricerca e identificazione della tastiera da rimappare.
//! Non dipende da un eventX fisso: preferisce /dev/input/by-id/ e verifica
//! il nome del dispositivo e la presenza della capability EV_KEY.

use crate::error::{Error, Result};
use std::path::{Path, PathBuf};

const KEY_EVENT_SUFFIX: &str = "event-kbd";

/// Rappresenta una candidata interfaccia tastiera trovata sul sistema.
#[derive(Debug, Clone)]
pub struct DeviceInfo {
    pub path: PathBuf,
    pub name: String,
    pub phys: String,
}

/// Elenca tutti i dispositivi di input evdev disponibili (per --list-devices).
pub fn list_all() -> Vec<DeviceInfo> {
    let mut out = Vec::new();
    for dir in ["/dev/input/by-id", "/dev/input"] {
        let dir = Path::new(dir);
        let Ok(entries) = std::fs::read_dir(dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if dir == Path::new("/dev/input/by-id") && !name.ends_with(KEY_EVENT_SUFFIX) {
                continue;
            }
            if let Some(info) = inspect(&path) {
                out.push(info);
            }
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out.dedup_by(|a, b| a.name == b.name && a.phys == b.phys);
    out
}

/// Apre il dispositivo e ne legge nome e phys. Ritorna None se non è un evdev valido.
fn inspect(path: &Path) -> Option<DeviceInfo> {
    let dev = evdev::Device::open(path).ok()?;
    Some(DeviceInfo {
        path: path.to_path_buf(),
        name: dev.name().unwrap_or("").to_string(),
        phys: dev.physical_path().unwrap_or("").to_string(),
    })
}

fn name_matches(actual: &str, expected: &str) -> bool {
    actual.to_lowercase().contains(&expected.to_lowercase())
}

fn has_key_capability(path: &Path) -> bool {
    evdev::Device::open(path)
        .ok()
        .map(|d| d.supported_keys().map(|k| k.into_iter().count() > 0).unwrap_or(false))
        .unwrap_or(false)
}

/// Trova il dispositivo: se il percorso è configurato lo verifica, altrimenti cerca
/// per nome tra i percorsi persistenti in /dev/input/by-id/ e poi in /dev/input.
pub fn find(cfg_device_path: &str, cfg_device_name: &str) -> Result<DeviceInfo> {
    // 1. Percorso configurato esplicitamente: verifica nome e capability.
    if !cfg_device_path.is_empty() {
        let path = PathBuf::from(cfg_device_path);
        if let Some(info) = inspect(&path) {
            if name_matches(&info.name, cfg_device_name) && has_key_capability(&path) {
                return Ok(info);
            }
            return Err(Error::DeviceNotFound(format!(
                "il percorso configurato {} esiste ma non corrisponde a \"{}\" (trovato: \"{}\")",
                cfg_device_path, cfg_device_name, info.name
            )));
        }
        return Err(Error::DeviceNotFound(format!(
            "il percorso configurato {cfg_device_path} non esiste"
        )));
    }

    // 2. Ricerca automatica, by-id prima (percorsi persistenti).
    let candidates = list_all();
    let mut by_id: Vec<_> = candidates.iter().filter(|d| d.path.starts_with("/dev/input/by-id")).collect();
    let others: Vec<_> = candidates.iter().filter(|d| !d.path.starts_with("/dev/input/by-id")).collect();

    for list in [&mut by_id, &others] {
        // il filtro event-kbd non è ostativo: alcune tastiere espongono nomi diversi
        for d in list.iter() {
            if name_matches(&d.name, cfg_device_name) && has_key_capability(&d.path) {
                return Ok((*d).clone());
            }
        }
    }

    Err(Error::DeviceNotFound(cfg_device_name.to_string()))
}
