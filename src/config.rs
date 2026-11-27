//! Lettura, validazione e ricaricamento della configurazione TOML.

use crate::error::{Error, Result};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::str::FromStr;

/// Azione associata a un tasto fisico.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Combinazione di tasti virtuali (un tasto solo = rimappatura semplice).
    Combo(Vec<String>),
    /// Sequenza di combinazioni, riprodotte in ordine alla pressione.
    Sequence(Vec<Vec<String>>),
    /// Tasto disabilitato: gli eventi vengono scartati.
    Disabled,
}

#[derive(Debug, Clone, Default)]
pub struct Config {
    pub device_name: String,
    pub device_path: String,
    /// tasto fisico (nome evdev, es. "KEY_F1") -> azione
    pub mappings: HashMap<String, Action>,
    pub disabled: HashSet<String>,
    pub passthrough: HashSet<String>,
}

// ---- Deserializzazione TOML ----

#[derive(Deserialize)]
struct RawConfig {
    device: Option<RawDevice>,
    #[serde(default)]
    mappings: HashMap<String, RawMapping>,
    disabled: Option<RawKeys>,
    passthrough: Option<RawKeys>,
}

#[derive(Deserialize)]
struct RawDevice {
    name: Option<String>,
    path: Option<String>,
}

#[derive(Deserialize)]
struct RawKeys {
    #[serde(default)]
    keys: Vec<String>,
}

#[derive(Deserialize)]
struct RawMapping {
    action: Option<String>,
    #[serde(default)]
    keys: Vec<String>,
    #[serde(default)]
    steps: Vec<RawStep>,
}

#[derive(Deserialize)]
struct RawStep {
    keys: Vec<String>,
}

fn validate_key_name(name: &str) -> Result<()> {
    evdev::KeyCode::from_str(name)
        .map(|_| ())
        .map_err(|_| Error::InvalidKey(format!("\"{name}\" non è un codice tasto evdev valido")))
}

fn validate_action(action: &Action) -> Result<()> {
    match action {
        Action::Combo(keys) => {
            if keys.is_empty() {
                return Err(Error::InvalidConfig(
                    "una combo deve contenere almeno un tasto".into(),
                ));
            }
            keys.iter().try_for_each(|k| validate_key_name(k))
        }
        Action::Sequence(steps) => {
            if steps.is_empty() {
                return Err(Error::InvalidConfig(
                    "una sequenza deve contenere almeno un passo".into(),
                ));
            }
            for step in steps {
                if step.is_empty() {
                    return Err(Error::InvalidConfig(
                        "ogni passo di sequenza deve contenere almeno un tasto".into(),
                    ));
                }
                step.iter().try_for_each(|k| validate_key_name(k))?;
            }
            Ok(())
        }
        Action::Disabled => Ok(()),
    }
}

/// Carica e valida la configurazione da un file TOML.
/// In caso di errore di validazione ritorna Err: il chiamante conserva la config precedente.
pub fn load(path: &Path) -> Result<Config> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| Error::InvalidConfig(format!("impossibile leggere {}: {e}", path.display())))?;
    parse(&text)
}

pub fn parse(text: &str) -> Result<Config> {
    let raw: RawConfig = toml::from_str(text)
        .map_err(|e| Error::InvalidConfig(format!("TOML non valido: {e}")))?;

    let mut cfg = Config {
        device_name: raw.device.as_ref().and_then(|d| d.name.clone()).unwrap_or_default(),
        device_path: raw.device.as_ref().and_then(|d| d.path.clone()).unwrap_or_default(),
        mappings: HashMap::new(),
        disabled: HashSet::new(),
        passthrough: HashSet::new(),
    };

    for (phys, rm) in &raw.mappings {
        validate_key_name(phys)?;
        let action = match rm.action.as_deref() {
            Some("disabled") => Action::Disabled,
            Some("key") | Some("combo") | None => {
                if !rm.steps.is_empty() {
                    return Err(Error::InvalidConfig(format!(
                        "{phys}: non usare \"steps\" con action key/combo"
                    )));
                }
                Action::Combo(rm.keys.clone())
            }
            Some("sequence") => {
                if !rm.keys.is_empty() {
                    return Err(Error::InvalidConfig(format!(
                        "{phys}: non usare \"keys\" con action sequence"
                    )));
                }
                Action::Sequence(rm.steps.iter().map(|s| s.keys.clone()).collect())
            }
            Some(other) => {
                return Err(Error::InvalidConfig(format!(
                    "{phys}: action sconosciuta \"{other}\" (usa key, combo, sequence o disabled)"
                )))
            }
        };
        validate_action(&action)?;
        cfg.mappings.insert(phys.clone(), action);
    }

    for k in raw.disabled.map(|d| d.keys).unwrap_or_default() {
        validate_key_name(&k)?;
        cfg.disabled.insert(k);
    }
    for k in raw.passthrough.map(|d| d.keys).unwrap_or_default() {
        validate_key_name(&k)?;
        cfg.passthrough.insert(k);
    }

    // Un tasto non può essere in più categorie.
    for k in cfg.mappings.keys() {
        if cfg.disabled.contains(k) || cfg.passthrough.contains(k) {
            return Err(Error::InvalidConfig(format!(
                "{k}: non può essere contemporaneamente mappato e disabled/passthrough"
            )));
        }
    }
    for k in cfg.disabled.intersection(&cfg.passthrough) {
        return Err(Error::InvalidConfig(format!(
            "{k}: non può essere sia disabled che passthrough"
        )));
    }

    Ok(cfg)
}

/// Percorso di default della configurazione.
pub fn default_path() -> PathBuf {
    if let Ok(p) = std::env::var("CTRLDISAGIO_CONFIG") {
        return PathBuf::from(p);
    }
    // Cartella dell'eseguibile, poi cwd.
    if let Ok(exe) = std::env::current_exe() {
        for base in exe.ancestors().skip(1) {
            let candidate = base.join("config/default.toml");
            if candidate.exists() {
                return candidate;
            }
        }
    }
    PathBuf::from("config/default.toml")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_full_config() {
        let cfg = parse(
            r#"
[device]
name = ""
path = ""

[mappings.KEY_F1]
action = "combo"
keys = ["KEY_LEFTCTRL", "KEY_A"]

[mappings.KEY_A]
action = "key"
keys = ["KEY_B"]

[mappings.KEY_F4]
action = "sequence"
steps = [
  { keys = ["KEY_LEFTCTRL", "KEY_A"] },
  { keys = ["KEY_LEFTCTRL", "KEY_C"] },
]

[mappings.KEY_F10]
action = "disabled"

[disabled]
keys = ["KEY_X"]

[passthrough]
keys = ["KEY_VOLUMEUP"]
"#,
        )
        .expect("config valida");
        assert_eq!(cfg.device_name, "");
        assert!(matches!(cfg.mappings.get("KEY_F1"), Some(Action::Combo(k)) if k.len() == 2));
        assert!(matches!(cfg.mappings.get("KEY_F4"), Some(Action::Sequence(s)) if s.len() == 2));
        assert!(cfg.disabled.contains("KEY_X"));
    }

    #[test]
    fn reject_invalid_key() {
        assert!(parse("[mappings.KEY_PIPPO]\naction = \"key\"\nkeys = [\"KEY_A\"]").is_err());
    }

    #[test]
    fn reject_conflicting_categories() {
        let text = "[mappings.KEY_A]\naction = \"key\"\nkeys = [\"KEY_B\"]\n\n[disabled]\nkeys = [\"KEY_A\"]";
        assert!(parse(text).is_err());
    }

    #[test]
    fn reject_sequence_without_keys() {
        assert!(parse("[mappings.KEY_F1]\naction = \"sequence\"\nsteps = []").is_err());
    }
}
