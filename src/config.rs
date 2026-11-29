//! Lettura, validazione e ricaricamento della configurazione TOML.

use crate::error::{Error, Result};
use serde::Deserialize;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::str::FromStr;

/// Azione associata a un tasto fisico.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Combinazione di tasti virtuali (un tasto solo = rimappatura semplice).
    Combo(Vec<String>),
    /// Sequenza di combinazioni, riprodotte in ordine alla pressione.
    Sequence(Vec<Vec<String>>),
    /// Tap-hold: al "tocco" emette `tap`, alla tenuta (> tapping term) agisce
    /// come `hold` (tipicamente un modificatore).
    TapHold { tap: String, hold: Vec<String> },
    /// Tasto disabilitato: gli eventi vengono scartati.
    Disabled,
}

/// Mapping di un profilo.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProfileCfg {
    pub name: String,
    /// tasto fisico (nome evdev, es. "KEY_F1") -> azione
    pub mappings: HashMap<String, Action>,
    pub disabled: HashSet<String>,
    pub passthrough: HashSet<String>,
    /// tasto che cicla i profili, definito SOLO per questo profilo;
    /// vuoto = usa il fallback globale (`Config::switch_key`)
    pub switch_key: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Config {
    pub device_name: String,
    pub device_path: String,
    /// tasto di switch predefinito per i profili che non ne definiscono uno
    pub switch_key: String,
    /// esattamente 3 profili
    pub profiles: [ProfileCfg; 3],
}

// ---- Deserializzazione TOML ----

#[derive(Deserialize, Clone)]
struct RawConfig {
    device: Option<RawDevice>,
    #[serde(default)]
    mappings: HashMap<String, RawMapping>,
    disabled: Option<RawKeys>,
    passthrough: Option<RawKeys>,
    profiles: Option<RawProfiles>,
}

#[derive(Deserialize, Clone)]
struct RawProfiles {
    switch_key: Option<String>,
    /// tabelle [profiles.0], [profiles.1], [profiles.2]
    #[serde(flatten)]
    sections: HashMap<String, RawProfileSection>,
}

#[derive(Deserialize, Clone)]
struct RawProfileSection {
    name: Option<String>,
    /// tasto di switch di questo profilo (default: quello globale)
    switch_key: Option<String>,
    mappings: Option<HashMap<String, RawMapping>>,
    disabled: Option<RawKeys>,
    passthrough: Option<RawKeys>,
}

#[derive(Deserialize, Clone)]
struct RawDevice {
    name: Option<String>,
    path: Option<String>,
}

#[derive(Deserialize, Clone)]
struct RawKeys {
    #[serde(default)]
    keys: Vec<String>,
}

#[derive(Deserialize, Clone)]
struct RawMapping {
    action: Option<String>,
    #[serde(default)]
    keys: Vec<String>,
    #[serde(default)]
    steps: Vec<RawStep>,
    /// tap-hold: tasto al tocco
    #[serde(default)]
    tap: Option<String>,
    /// tap-hold: combinazione alla tenuta
    #[serde(default)]
    hold: Option<Vec<String>>,
}

#[derive(Deserialize, Clone)]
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
        Action::TapHold { tap, hold } => {
            validate_key_name(tap)?;
            if hold.is_empty() {
                return Err(Error::InvalidConfig(
                    "il tap-hold deve avere almeno un tasto per la tenuta (hold)".into(),
                ));
            }
            hold.iter().try_for_each(|k| validate_key_name(k))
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

    if let Some(pk) = raw.profiles.as_ref().and_then(|p| p.switch_key.as_deref()) {
        if !pk.is_empty() {
            validate_key_name(pk)?;
        }
    }

    // Profilo "legacy": le sezioni top-level [mappings]/[disabled]/[passthrough].
    let legacy_mappings = raw.mappings.len();
    let legacy = ProfileCfg {
        name: String::new(),
        mappings: parse_mappings(raw.mappings)?,
        disabled: parse_keys(raw.disabled),
        passthrough: parse_keys(raw.passthrough),
        switch_key: String::new(),
    };
    check_profile(&legacy)?;

    let mut cfg = Config {
        device_name: raw.device.as_ref().and_then(|d| d.name.clone()).unwrap_or_default(),
        device_path: raw.device.as_ref().and_then(|d| d.path.clone()).unwrap_or_default(),
        switch_key: raw
            .profiles
            .as_ref()
            .and_then(|p| p.switch_key.clone())
            .unwrap_or_default(),
        profiles: Default::default(),
    };

    if let Some(raw_profiles) = raw.profiles {
        for (i, profile) in cfg.profiles.iter_mut().enumerate() {
            let default_name = if lang_en() { format!("Profile {}", i + 1) } else { format!("Profilo {}", i + 1) };
            match raw_profiles.sections.get(&i.to_string()) {
                Some(section) => {
                    profile.name = section.name.clone().unwrap_or(default_name);
                    // switch key: quella del profilo, altrimenti il fallback globale
                    profile.switch_key = section
                        .switch_key
                        .clone()
                        .or_else(|| raw_profiles.switch_key.clone())
                        .unwrap_or_default();
                    profile.mappings = parse_mappings(
                        section.mappings.clone().unwrap_or_default(),
                    )?;
                    profile.disabled = parse_keys(section.disabled.clone());
                    profile.passthrough = parse_keys(section.passthrough.clone());
                    // migrazione: [profiles.0] senza mappings ma con top-level → eredita
                    if i == 0 && profile.mappings.is_empty() && legacy_mappings > 0 {
                        profile.mappings = legacy.mappings.clone();
                    }
                    if i == 0 && profile.disabled.is_empty() {
                        profile.disabled = legacy.disabled.clone();
                    }
                    if i == 0 && profile.passthrough.is_empty() {
                        profile.passthrough = legacy.passthrough.clone();
                    }
                }
                None => {
                    profile.name = default_name;
                    // nessuna sezione: il profilo usa il fallback globale
                    profile.switch_key = raw_profiles.switch_key.clone().unwrap_or_default();
                    // il profilo 0 eredita anche le sezioni legacy top-level:
                    // una config [mappings] + [profiles] senza [profiles.0]
                    // non deve perdere le mappature
                    if i == 0 {
                        profile.mappings = legacy.mappings.clone();
                        profile.disabled = legacy.disabled.clone();
                        profile.passthrough = legacy.passthrough.clone();
                    }
                }
            }
            check_profile(profile)?;
        }
    } else {
        // formato vecchio: un solo set di mappature = profilo 1
        cfg.profiles[0] = legacy;
        for (i, profile) in cfg.profiles.iter_mut().enumerate().skip(1) {
            profile.name = if lang_en() { format!("Profile {}", i + 1) } else { format!("Profilo {}", i + 1) };
        }
        if cfg.profiles[0].name.is_empty() {
            cfg.profiles[0].name = if lang_en() { "Profile 1".into() } else { "Profilo 1".into() };
        }
    }

    warn_switch_collisions(&cfg);
    Ok(cfg)
}

/// Avvisa (log) quando il tasto switch attivo in un profilo è anche
/// mappato/disabilitato: in quel caso lo switch vince e il mapping non parte.
fn warn_switch_collisions(cfg: &Config) {
    for (i, profile) in cfg.profiles.iter().enumerate() {
        let effective = if profile.switch_key.is_empty() { &cfg.switch_key } else { &profile.switch_key };
        if effective.is_empty() {
            continue;
        }
        if profile.mappings.contains_key(effective)
            || profile.disabled.contains(effective)
            || profile.passthrough.contains(effective)
        {
            log::warn!(
                "profilo {}: il tasto switch {} è anche mappato/disabilitato: lo switch ha precedenza",
                i + 1,
                effective
            );
        }
    }
}

fn lang_en() -> bool {
    std::env::var("LANG").map(|l| l.to_lowercase().starts_with("en")).unwrap_or(false)
}

fn parse_mappings(raw: HashMap<String, RawMapping>) -> Result<HashMap<String, Action>> {
    let mut out = HashMap::new();
    for (phys, rm) in raw {
        validate_key_name(&phys)?;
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
            Some("tap_hold") => {
                if !rm.keys.is_empty() || !rm.steps.is_empty() {
                    return Err(Error::InvalidConfig(format!(
                        "{phys}: con action tap_hold usare solo \"tap\" e \"hold\""
                    )));
                }
                let tap = rm.tap.clone().ok_or_else(|| {
                    Error::InvalidConfig(format!("{phys}: tap_hold richiede \"tap\""))
                })?;
                let hold = rm.hold.clone().ok_or_else(|| {
                    Error::InvalidConfig(format!("{phys}: tap_hold richiede \"hold\""))
                })?;
                Action::TapHold { tap, hold }
            }
            Some(other) => {
                return Err(Error::InvalidConfig(format!(
                    "{phys}: action sconosciuta \"{other}\" (usa key, combo, sequence, tap_hold o disabled)"
                )))
            }
        };
        validate_action(&action)?;
        out.insert(phys, action);
    }
    Ok(out)
}

fn parse_keys(raw: Option<RawKeys>) -> HashSet<String> {
    raw.map(|d| d.keys)
        .unwrap_or_default()
        .into_iter()
        .filter(|k| validate_key_name(k).is_ok())
        .collect()
}

/// Un tasto non può stare in più categorie dello stesso profilo.
fn check_profile(p: &ProfileCfg) -> Result<()> {
    for k in p.mappings.keys() {
        if p.disabled.contains(k) || p.passthrough.contains(k) {
            return Err(Error::InvalidConfig(format!(
                "{k}: non può essere contemporaneamente mappato e disabled/passthrough"
            )));
        }
    }
    if let Some(k) = p.disabled.intersection(&p.passthrough).next() {
        return Err(Error::InvalidConfig(format!(
            "{k}: non può essere sia disabled che passthrough"
        )));
    }
    Ok(())
}

/// Percorso di default della configurazione.
pub fn default_path() -> PathBuf {
    if let Ok(p) = std::env::var("CTRLDISAGIO_CONFIG") {
        return PathBuf::from(p);
    }
    // Cartella dell'eseguibile (setup da repo), poi installazione
    // standard, poi cwd.
    if let Ok(exe) = std::env::current_exe() {
        for base in exe.ancestors().skip(1) {
            let candidate = base.join("config/default.toml");
            if candidate.exists() {
                return candidate;
            }
        }
    }
    let installed = PathBuf::from("/etc/ctrldisagio/default.toml");
    if installed.exists() {
        return installed;
    }
    PathBuf::from("config/default.toml")
}

// ---- Serializzazione (usata dalla GUI; formato documentato) ----

/// Serializza la Config nel formato TOML documentato. Inverso di `parse`:
/// `parse(&to_toml(&cfg))` restituisce una config equivalente.
pub fn to_toml(cfg: &Config) -> String {
    let mut toml = String::new();
    toml.push_str("[device]\n");
    toml.push_str(&format!("name = \"{}\"\n", cfg.device_name.replace('"', "\\\"")));
    toml.push_str(&format!("path = \"{}\"\n", cfg.device_path.replace('"', "\\\"")));

    // switch_key globale: lo scriviamo solo se identico per tutti i profili
    // (mantiene leggibili le config "classiche"); altrimenti vuoto, visto che
    // ogni profilo porta il proprio.
    let global = if cfg.profiles.iter().all(|p| p.switch_key == cfg.profiles[0].switch_key) {
        cfg.profiles[0].switch_key.clone()
    } else {
        String::new()
    };
    toml.push_str("\n[profiles]\n");
    toml.push_str(&format!("switch_key = \"{}\"\n", global));

    for (i, profile) in cfg.profiles.iter().enumerate() {
        toml.push_str(&format!("\n[profiles.{}]\n", i));
        toml.push_str(&format!("name = \"{}\"\n", profile.name.replace('"', "\\\"")));
        toml.push_str(&format!("switch_key = \"{}\"\n", profile.switch_key));
        toml.push_str(&format!("\n[profiles.{}.mappings]\n", i));
        let mut names: Vec<_> = profile.mappings.keys().collect();
        names.sort();
        for name in &names {
            match &profile.mappings[*name] {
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
                Action::TapHold { tap, hold } => {
                    toml.push_str(&format!(
                        "{}.action = \"tap_hold\"\n{}.tap = \"{}\"\n{}.hold = {}\n\n",
                        name, name, tap, name,
                        format_toml_list(hold.iter())
                    ));
                }
                Action::Disabled => {
                    toml.push_str(&format!("{}.action = \"disabled\"\n\n", name));
                }
            }
        }
        let disabled: BTreeSet<_> = profile.disabled.iter().cloned().collect();
        let passthrough: BTreeSet<_> = profile.passthrough.iter().cloned().collect();
        toml.push_str(&format!("\n[profiles.{}.disabled]\nkeys = {}\n", i, format_toml_list(disabled.iter())));
        toml.push_str(&format!("\n[profiles.{}.passthrough]\nkeys = {}\n", i, format_toml_list(passthrough.iter())));
    }
    toml
}

fn format_toml_list<'a, I: Iterator<Item = &'a String>>(items: I) -> String {
    let list: Vec<String> = items.map(|k| format!("\"{k}\"")).collect();
    format!("[{}]", list.join(", "))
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
        // formato legacy: le mappature top-level finiscono nel profilo 1
        assert!(matches!(cfg.profiles[0].mappings.get("KEY_F1"), Some(Action::Combo(k)) if k.len() == 2));
        assert!(matches!(cfg.profiles[0].mappings.get("KEY_F4"), Some(Action::Sequence(s)) if s.len() == 2));
        assert!(cfg.profiles[0].disabled.contains("KEY_X"));
        assert!(cfg.profiles[1].mappings.is_empty());
    }

    #[test]
    fn parse_profiles_and_switch_key() {
        let cfg = parse(
            r#"
[device]
name = "Tastiera X"

[profiles]
switch_key = "KEY_F9"

[profiles.0]
name = "Base"

[profiles.0.mappings]
KEY_A.action = "key"
KEY_A.keys = ["KEY_B"]

[profiles.1]
name = "Gaming"

[profiles.1.mappings]
KEY_SPACE.action = "combo"
KEY_SPACE.keys = ["KEY_LEFTCTRL", "KEY_SPACE"]

[mappings]
KEY_F1.action = "combo"
KEY_F1.keys = ["KEY_LEFTCTRL", "KEY_A"]
"#,
        )
        .expect("config valida");
        assert_eq!(cfg.switch_key, "KEY_F9");
        assert_eq!(cfg.profiles[0].name, "Base");
        assert!(cfg.profiles[0].mappings.contains_key("KEY_A"));
        // [profiles.0] ha mappings proprie: non eredita le mappature top-level
        assert!(!cfg.profiles[0].mappings.contains_key("KEY_F1"));
        assert_eq!(cfg.profiles[1].name, "Gaming");
        assert!(cfg.profiles[1].mappings.contains_key("KEY_SPACE"));
        assert!(cfg.profiles[2].mappings.is_empty());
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

    #[test]
    fn parse_tap_hold() {
        let cfg = parse(
            r#"
[profiles.0.mappings]
KEY_CAPSLOCK.action = "tap_hold"
KEY_CAPSLOCK.tap = "KEY_ESC"
KEY_CAPSLOCK.hold = ["KEY_LEFTCTRL"]
"#,
        )
        .expect("config valida");
        assert!(matches!(
            cfg.profiles[0].mappings.get("KEY_CAPSLOCK"),
            Some(Action::TapHold { tap, hold }) if tap == "KEY_ESC" && hold.len() == 1
        ));
    }

    #[test]
    fn reject_tap_hold_missing_hold() {
        assert!(parse("[mappings.KEY_A]\naction = \"tap_hold\"\ntap = \"KEY_ESC\"").is_err());
    }

    #[test]
    fn per_profile_switch_key_with_global_fallback() {
        let cfg = parse(
            r#"
[profiles]
switch_key = "KEY_F9"

[profiles.0]
name = "A"

[profiles.1]
switch_key = "KEY_F10"
"#,
        )
        .expect("config valida");
        // profilo 0 e 2: fallback globale; profilo 1: proprio
        assert_eq!(cfg.profiles[0].switch_key, "KEY_F9");
        assert_eq!(cfg.profiles[1].switch_key, "KEY_F10");
        assert_eq!(cfg.profiles[2].switch_key, "KEY_F9");
    }

    #[test]
    fn toml_round_trip() {
        use std::collections::HashMap;
        let mut mappings = HashMap::new();
        mappings.insert(
            "KEY_F1".to_string(),
            Action::Combo(vec!["KEY_LEFTCTRL".into(), "KEY_A".into()]),
        );
        mappings.insert(
            "KEY_CAPSLOCK".to_string(),
            Action::TapHold { tap: "KEY_ESC".into(), hold: vec!["KEY_LEFTCTRL".into()] },
        );
        let cfg = Config {
            device_name: "Tastiera".into(),
            device_path: "".into(),
            switch_key: "".into(),
            profiles: [
                ProfileCfg {
                    name: "A".into(),
                    mappings,
                    disabled: ["KEY_X".to_string()].into_iter().collect(),
                    passthrough: [].into(),
                    switch_key: "KEY_F9".into(),
                },
                ProfileCfg {
                    name: "B".into(),
                    mappings: HashMap::new(),
                    disabled: [].into(),
                    passthrough: [].into(),
                    switch_key: "KEY_F10".into(),
                },
                ProfileCfg::default(),
            ],
        };
        let text = to_toml(&cfg);
        let reparsed = parse(&text).expect("round-trip valido");
        assert_eq!(reparsed.device_name, cfg.device_name);
        assert_eq!(reparsed.profiles[0], cfg.profiles[0]);
        assert_eq!(reparsed.profiles[1].switch_key, "KEY_F10");
        assert_eq!(reparsed.profiles[2].switch_key, ""); // profilo 0 diverso → globale vuoto
        assert!(matches!(
            reparsed.profiles[0].mappings.get("KEY_CAPSLOCK"),
            Some(Action::TapHold { .. })
        ));
    }
}
