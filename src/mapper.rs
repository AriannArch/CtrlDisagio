//! Applicazione delle associazioni: genera gli eventi virtuali a partire
//! dagli eventi fisici, mantenendo coerenza pressione/rilascio.

use crate::config::{Action, Config};
use evdev::{InputEvent, KeyCode, KeyEvent};
use std::collections::{HashMap, HashSet};
use std::str::FromStr;

/// Eventi virtuali prodotti in risposta a un evento fisico.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MappedEvents {
    /// Nessuna azione: scarta l'evento (tasto disabilitato o consumato).
    Consume,
    /// Inoltra l'evento fisico invariato (passthrough).
    Passthrough(InputEvent),
    /// Emette questi eventi (eventuali EV_KEY con codici virtuali).
    Emit(Vec<InputEvent>),
}

/// Motore di rimappatura. Stateless rispetto al filesystem: tutte le
/// informazioni di stato vive sono in `pressed`, aggiornato qui.
pub struct Mapper {
    mappings: HashMap<u16, Action>,
    disabled: HashSet<u16>,
    passthrough: HashSet<u16>,
    /// tasto fisico -> codici virtuali attualmente premuti per quel tasto
    pressed: HashMap<u16, Vec<u16>>,
}

impl Mapper {
    pub fn new(cfg: &Config) -> Self {
        let parse_keys = |names: &[String]| -> Vec<u16> {
            names
                .iter()
                .filter_map(|k| KeyCode::from_str(k).ok().map(|key| key.code()))
                .collect()
        };
        let mut mappings = HashMap::new();
        let mut disabled = HashSet::new();
        let mut passthrough = HashSet::new();
        for (name, action) in &cfg.mappings {
            if let Ok(key) = KeyCode::from_str(name) {
                let action = match action {
                    Action::Combo(keys) => Action::Combo(keys.clone()),
                    Action::Sequence(steps) => Action::Sequence(steps.clone()),
                    Action::Disabled => Action::Disabled,
                };
                mappings.insert(key.code(), action);
            }
        }
        for name in &cfg.disabled {
            if let Ok(key) = KeyCode::from_str(name) {
                disabled.insert(key.code());
            }
        }
        for name in &cfg.passthrough {
            if let Ok(key) = KeyCode::from_str(name) {
                passthrough.insert(key.code());
            }
        }
        let _ = parse_keys(&[]);
        Self {
            mappings,
            disabled,
            passthrough,
            pressed: HashMap::new(),
        }
    }

    /// Sostituisce i mapping a caldo (ricaricamento configurazione).
    /// I tasti virtuali attualmente premuti restano tracciati e verranno
    /// rilasciati con i nomi con cui sono stati premuti.
    pub fn replace_config(&mut self, cfg: &Config) {
        let fresh = Self::new(cfg);
        self.mappings = fresh.mappings;
        self.disabled = fresh.disabled;
        self.passthrough = fresh.passthrough;
    }

    /// Processa un evento EV_KEY del tasto fisico `code` con `value`.
    pub fn process(&mut self, code: u16, value: i32) -> MappedEvents {
        if self.disabled.contains(&code) {
            return MappedEvents::Consume;
        }

        match value {
            // ---- pressione ----
            1 => {
                let action = self.mappings.get(&code).cloned();
                match action {
                    Some(Action::Combo(keys)) => {
                        let events = combo_press(&keys);
                        self.pressed.insert(code, events_keys(&events));
                        MappedEvents::Emit(events)
                    }
                    Some(Action::Sequence(steps)) => {
                        // Sequenza: tutti i passi alla pressione, come combo concatenate.
                        let mut events = Vec::new();
                        for step in &steps {
                            events.extend(combo_press(step));
                            events.extend(combo_release(step));
                        }
                        self.pressed.insert(code, Vec::new());
                        MappedEvents::Emit(events)
                    }
                    Some(Action::Disabled) => MappedEvents::Consume,
                    None => {
                        if self.passthrough.contains(&code) {
                            MappedEvents::Passthrough(raw_key_event(code, 1))
                        } else {
                            MappedEvents::Emit(vec![raw_key_event(code, 1)])
                        }
                    }
                }
            }
            // ---- auto-repeat ----
            2 => {
                // Ripete l'ultimo tasto della combo, se rimappato.
                if let Some(Action::Combo(keys)) = self.mappings.get(&code) {
                    match keys.last().and_then(|k| KeyCode::from_str(k).ok()) {
                        Some(last) => MappedEvents::Emit(vec![raw_key_event(last.code(), 2)]),
                        None => MappedEvents::Consume,
                    }
                } else if self.mappings.contains_key(&code) {
                    // le sequenze non ripetono
                    MappedEvents::Consume
                } else if self.disabled.contains(&code) {
                    MappedEvents::Consume
                } else {
                    MappedEvents::Passthrough(raw_key_event(code, 2))
                }
            }
            // ---- rilascio ----
            0 => {
                if let Some(virtual_codes) = self.pressed.remove(&code) {
                    if virtual_codes.is_empty() {
                        // sequenza: press e release già completati alla pressione
                        return MappedEvents::Consume;
                    }
                    // rilascio in ordine inverso alla pressione
                    let events = virtual_codes
                        .iter()
                        .rev()
                        .map(|&c| raw_key_event(c, 0))
                        .collect::<Vec<_>>();
                    MappedEvents::Emit(events)
                } else if self.mappings.contains_key(&code) {
                    // sequenza o tasto già rilasciato: non emettere nulla,
                    // così non arrivano rilasci di tasti virtuali mai premuti.
                    MappedEvents::Consume
                } else if self.disabled.contains(&code) {
                    MappedEvents::Consume
                } else {
                    MappedEvents::Passthrough(raw_key_event(code, 0))
                }
            }
            _ => MappedEvents::Passthrough(raw_key_event(code, value)),
        }
    }

    /// Rilascia tutti i tasti virtuali attualmente tracciati come premuti.
    pub fn release_all_tracked(&mut self) -> Vec<u16> {
        let mut all = Vec::new();
        for codes in self.pressed.values() {
            all.extend_from_slice(codes);
        }
        self.pressed.clear();
        all.sort_unstable();
        all.dedup();
        all
    }
}

fn raw_key_event(code: u16, value: i32) -> InputEvent {
    KeyEvent::new(KeyCode(code), value).into()
}

/// Pressione di una combo: prima tutti i modificatori, poi i tasti normali.
fn combo_press(keys: &[String]) -> Vec<InputEvent> {
    let (mut mods, mut normal): (Vec<KeyCode>, Vec<KeyCode>) = (Vec::new(), Vec::new());
    for name in keys {
        if let Ok(k) = KeyCode::from_str(name) {
            if is_modifier(&k) {
                mods.push(k);
            } else {
                normal.push(k);
            }
        }
    }
    mods.sort_by_key(|k| k.code());
    normal.sort_by_key(|k| k.code());
    mods.iter()
        .chain(normal.iter())
        .map(|k| raw_key_event(k.code(), 1))
        .collect()
}

fn combo_release(keys: &[String]) -> Vec<InputEvent> {
    let (mut mods, mut normal): (Vec<KeyCode>, Vec<KeyCode>) = (Vec::new(), Vec::new());
    for name in keys {
        if let Ok(k) = KeyCode::from_str(name) {
            if is_modifier(&k) {
                mods.push(k);
            } else {
                normal.push(k);
            }
        }
    }
    // rilascio in ordine inverso rispetto alla pressione
    normal.sort_by_key(|k| std::cmp::Reverse(k.code()));
    mods.sort_by_key(|k| std::cmp::Reverse(k.code()));
    normal
        .iter()
        .chain(mods.iter())
        .map(|k| raw_key_event(k.code(), 0))
        .collect()
}

fn events_keys(events: &[InputEvent]) -> Vec<u16> {
    events.iter().map(|e| e.code()).collect()
}

fn is_modifier(key: &KeyCode) -> bool {
    let c = key.code();
    [
        evdev::KeyCode::KEY_LEFTCTRL,
        evdev::KeyCode::KEY_RIGHTCTRL,
        evdev::KeyCode::KEY_LEFTSHIFT,
        evdev::KeyCode::KEY_RIGHTSHIFT,
        evdev::KeyCode::KEY_LEFTALT,
        evdev::KeyCode::KEY_RIGHTALT,
        evdev::KeyCode::KEY_LEFTMETA,
        evdev::KeyCode::KEY_RIGHTMETA,
    ]
    .iter()
    .any(|m| m.code() == c)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn cfg_with(toml_text: &str) -> (Config, Mapper) {
        let cfg = crate::config::parse(toml_text).expect("config valida");
        let mapper = Mapper::new(&cfg);
        (cfg, mapper)
    }

    #[test]
    fn remap_single_key_press_release() {
        let (_, mut m) = cfg_with("[mappings.KEY_A]\naction = \"key\"\nkeys = [\"KEY_B\"]");
        // press fisica di A -> press virtuale di B
        assert_eq!(m.process(KeyCode::KEY_A.code(), 1), MappedEvents::Emit(vec![raw_key_event(KeyCode::KEY_B.code(), 1)]));
        // release fisica di A -> release virtuale di B
        assert_eq!(m.process(KeyCode::KEY_A.code(), 0), MappedEvents::Emit(vec![raw_key_event(KeyCode::KEY_B.code(), 0)]));
        assert!(m.release_all_tracked().is_empty());
    }

    #[test]
    fn combo_modifiers_first() {
        let (_, mut m) = cfg_with("[mappings.KEY_F1]\naction = \"combo\"\nkeys = [\"KEY_A\", \"KEY_LEFTCTRL\"]");
        assert_eq!(
            m.process(KeyCode::KEY_F1.code(), 1),
            MappedEvents::Emit(vec![
                raw_key_event(KeyCode::KEY_LEFTCTRL.code(), 1),
                raw_key_event(KeyCode::KEY_A.code(), 1),
            ])
        );
        let rel = m.process(KeyCode::KEY_F1.code(), 0);
        assert_eq!(rel, MappedEvents::Emit(vec![
            raw_key_event(KeyCode::KEY_A.code(), 0),
            raw_key_event(KeyCode::KEY_LEFTCTRL.code(), 0),
        ]));
    }

    #[test]
    fn sequence_press_only() {
        let (_, mut m) = cfg_with(
            "[mappings.KEY_F4]\naction = \"sequence\"\nsteps = [\n  { keys = [\"KEY_LEFTCTRL\", \"KEY_A\"] },\n  { keys = [\"KEY_LEFTCTRL\", \"KEY_C\"] },\n]",
        );
        // press: tutti i press+release di entrambi i passi
        let ev = m.process(KeyCode::KEY_F4.code(), 1);
        match ev {
            MappedEvents::Emit(events) => {
                // 4 press + 4 release
                assert_eq!(events.len(), 8);
                assert_eq!(events.iter().filter(|e| e.value() == 1).count(), 4);
                assert_eq!(events.iter().filter(|e| e.value() == 0).count(), 4);
            }
            other => panic!("attesa Emit, trovato {other:?}"),
        }
        // release fisico: nessun rilascio virtuale (già consumati)
        assert_eq!(m.process(KeyCode::KEY_F4.code(), 0), MappedEvents::Consume);
        assert!(m.release_all_tracked().is_empty());
    }

    #[test]
    fn disabled_key_consumed() {
        let (_, mut m) = cfg_with("[disabled]\nkeys = [\"KEY_F10\"]");
        assert_eq!(m.process(KeyCode::KEY_F10.code(), 1), MappedEvents::Consume);
        assert_eq!(m.process(KeyCode::KEY_F10.code(), 0), MappedEvents::Consume);
    }

    #[test]
    fn unmapped_key_forwarded() {
        let (_, mut m) = cfg_with("");
        assert_eq!(
            m.process(KeyCode::KEY_Z.code(), 1),
            MappedEvents::Emit(vec![raw_key_event(KeyCode::KEY_Z.code(), 1)])
        );
    }

    #[test]
    fn repeat_of_combo_repeats_last_key() {
        let (_, mut m) = cfg_with("[mappings.KEY_F1]\naction = \"combo\"\nkeys = [\"KEY_LEFTCTRL\", \"KEY_A\"]");
        let _ = m.process(KeyCode::KEY_F1.code(), 1);
        assert_eq!(
            m.process(KeyCode::KEY_F1.code(), 2),
            MappedEvents::Emit(vec![raw_key_event(KeyCode::KEY_A.code(), 2)])
        );
    }
}
