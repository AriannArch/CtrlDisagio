//! Applicazione delle associazioni: genera gli eventi virtuali a partire
//! dagli eventi fisici, mantenendo coerenza pressione/rilascio.
//!
//! Il motore lavora su **codici già risolti** (la traduzione nome→codice
//! avviene una sola volta al caricamento della config, non a ogni pressione).
//! Oltre alle combo/sequenze gestisce:
//! - **tap-hold**: tocco breve = tasto `tap`, tenuta oltre il tapping term =
//!   combo `hold` (semantica "permissive hold": un altro tasto premuto mentre
//!   un tap-hold è pendente lo risolve come tenuta);
//! - **combo d'emergenza fisica**: entrambi gli Shift tenuti per
//!   `EMERGENCY_HOLD` → `EmergencyToggle` (solo se gli Shift non sono mappati);
//! - **switch per profilo**: ogni profilo ha il suo tasto di cambio
//!   (fallback: quello globale della config).

use crate::config::{Action, Config};
use evdev::{InputEvent, KeyCode, KeyEvent};
use std::collections::{HashMap, HashSet};
use std::str::FromStr;
use std::time::{Duration, Instant};

/// Durata massima del tocco perché un tap-hold sia interpretato come tap.
pub const TAPPING_TERM: Duration = Duration::from_millis(200);
/// Tenuta simultanea di entrambi gli Shift che attiva l'emergenza.
pub const EMERGENCY_HOLD: Duration = Duration::from_millis(2000);

/// Eventi virtuali prodotti in risposta a un evento fisico.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MappedEvents {
    /// Nessuna azione: scarta l'evento (tasto disabilitato o consumato).
    Consume,
    /// Inoltra l'evento fisico invariato (passthrough).
    Passthrough(InputEvent),
    /// Emette questi eventi (eventuali EV_KEY con codici virtuali).
    Emit(Vec<InputEvent>),
    /// Il tasto switch è stato premuto: profilo attivo ora `0`.
    ProfileSwitched(usize),
}

/// Esito del tick periodico (gestione tap-hold maturati ed emergenza).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TickOutcome {
    /// eventi da emettere (tap-hold passati a "tenuta")
    pub emit: Vec<InputEvent>,
    /// true = attiva/disattiva la modalità emergenza
    pub emergency_toggle: bool,
}

/// Azione già tradotta in codici evdev.
#[derive(Debug, Clone)]
enum ResolvedAction {
    Combo(Vec<u16>),
    Sequence(Vec<Vec<u16>>),
    TapHold { tap: u16, hold: Vec<u16> },
    Disabled,
}

/// Mapping codici evdev di un singolo profilo.
struct MapperProfile {
    mappings: HashMap<u16, ResolvedAction>,
    disabled: HashSet<u16>,
    passthrough: HashSet<u16>,
    /// tasto di switch di QUESTO profilo (risolto col fallback globale)
    switch_key: Option<u16>,
    /// false se gli Shift sono mappati qui: la combo d'emergenza non è
    /// rilevabile e va lasciata stare
    emergency_combo_ok: bool,
}

impl MapperProfile {
    fn build(profile: &crate::config::ProfileCfg, global_switch: &str) -> Self {
        let resolve = |name: &str| KeyCode::from_str(name).ok().map(|k| k.code());
        let mut mappings = HashMap::new();
        for (name, action) in &profile.mappings {
            let Some(code) = resolve(name) else { continue };
            let resolved = match action {
                Action::Combo(keys) => ResolvedAction::Combo(
                    keys.iter().filter_map(|k| resolve(k)).collect(),
                ),
                Action::Sequence(steps) => ResolvedAction::Sequence(
                    steps
                        .iter()
                        .map(|s| s.iter().filter_map(|k| resolve(k)).collect())
                        .collect(),
                ),
                Action::TapHold { tap, hold } => {
                    if let (Some(tap), Some(hold)) = (resolve(tap), {
                        let h: Vec<u16> = hold.iter().filter_map(|k| resolve(k)).collect();
                        (!h.is_empty()).then_some(h)
                    }) {
                        ResolvedAction::TapHold { tap, hold }
                    } else {
                        continue;
                    }
                }
                Action::Disabled => ResolvedAction::Disabled,
            };
            mappings.insert(code, resolved);
        }
        let to_codes = |names: &HashSet<String>| -> HashSet<u16> {
            names.iter().filter_map(|k| resolve(k)).collect()
        };
        // switch: quello del profilo, altrimenti il fallback globale
        let own = if profile.switch_key.is_empty() { global_switch } else { &profile.switch_key };
        let switch_key = (!own.is_empty()).then(|| resolve(own)).flatten();
        // la combo d'emergenza richiede entrambi gli Shift "liberi"
        let shift_codes = [
            KeyCode::KEY_LEFTSHIFT.code(),
            KeyCode::KEY_RIGHTSHIFT.code(),
        ];
        let emergency_combo_ok = !shift_codes.iter().any(|c| mappings.contains_key(c));
        if !emergency_combo_ok {
            log::warn!("shift mappati: combo d'emergenza (entrambi gli Shift) disattivata in questo profilo");
        }
        Self {
            mappings,
            disabled: to_codes(&profile.disabled),
            passthrough: to_codes(&profile.passthrough),
            switch_key,
            emergency_combo_ok,
        }
    }

    fn action_for(&self, code: u16) -> Option<&ResolvedAction> {
        self.mappings.get(&code)
    }

    fn is_disabled(&self, code: u16) -> bool {
        self.disabled.contains(&code)
    }

    fn is_passthrough(&self, code: u16) -> bool {
        self.passthrough.contains(&code)
    }
}

/// Tap-hold in attesa di decidere tra tocco e tenuta.
struct PendingTapHold {
    tap: u16,
    hold: Vec<u16>,
    start: Instant,
}

/// Motore di rimappatura con 3 profili, tap-hold e combo d'emergenza.
pub struct Mapper {
    profiles: [MapperProfile; 3],
    /// profilo attivo (0..=2)
    active: usize,
    /// tasto fisico -> codici virtuali attualmente premuti per quel tasto
    pressed: HashMap<u16, Vec<u16>>,
    /// tap-hold pendenti: il tasto è giù ma non si è ancora deciso tap/hold
    pending_tap: HashMap<u16, PendingTapHold>,
    /// tempi di discesa degli shift fisici (combo d'emergenza)
    shift_left: Option<Instant>,
    shift_right: Option<Instant>,
    /// anti-ri-trigger: la combo d'emergenza parte una volta per discesa
    emergency_latched: bool,
}

impl Mapper {
    pub fn new(cfg: &Config) -> Self {
        Self::build(cfg, 0)
    }

    fn build(cfg: &Config, active: usize) -> Self {
        Self {
            profiles: [
                MapperProfile::build(&cfg.profiles[0], &cfg.switch_key),
                MapperProfile::build(&cfg.profiles[1], &cfg.switch_key),
                MapperProfile::build(&cfg.profiles[2], &cfg.switch_key),
            ],
            active,
            pressed: HashMap::new(),
            pending_tap: HashMap::new(),
            shift_left: None,
            shift_right: None,
            emergency_latched: false,
        }
    }

    /// Profilo attivo (0..=2).
    pub fn active_profile(&self) -> usize {
        self.active
    }

    /// Sostituisce i mapping a caldo (ricaricamento configurazione).
    /// Il profilo attivo, i tasti premuti e i pendenti restano invariati.
    pub fn replace_config(&mut self, cfg: &Config) {
        let fresh = Self::build(cfg, self.active);
        self.profiles = fresh.profiles;
    }

    /// Processa un evento EV_KEY del tasto fisico `code` con `value`.
    pub fn process(&mut self, code: u16, value: i32) -> MappedEvents {
        self.process_at(code, value, Instant::now())
    }

    /// Come `process`, con tempo iniettabile (test deterministici).
    pub fn process_at(&mut self, code: u16, value: i32, now: Instant) -> MappedEvents {
        let profile = &self.profiles[self.active];

        // -- registri gli shift fisici per la combo d'emergenza --
        match (code, value) {
            (c, 1) if c == KeyCode::KEY_LEFTSHIFT.code() => self.shift_left = Some(now),
            (c, 0) if c == KeyCode::KEY_LEFTSHIFT.code() => {
                self.shift_left = None;
                self.emergency_latched = false;
            }
            (c, 1) if c == KeyCode::KEY_RIGHTSHIFT.code() => self.shift_right = Some(now),
            (c, 0) if c == KeyCode::KEY_RIGHTSHIFT.code() => {
                self.shift_right = None;
                self.emergency_latched = false;
            }
            _ => {}
        }

        // -- pressione di un altro tasto con tap-hold pendenti:
        //    "permissive hold" -> si decide per la tenuta --
        let mut engaged: Vec<InputEvent> = Vec::new();
        if value == 1 && !self.pending_tap.is_empty() {
            if profile.switch_key == Some(code) {
                // switch premuto con pendenti: li scartiamo (caso limite,
                // emettere hold subito prima di uno switch creerebbe rumore)
                self.pending_tap.clear();
            } else {
                for (phys, pending) in self.pending_tap.drain() {
                    let events = combo_press(&pending.hold);
                    self.pressed.insert(phys, events_keys(&events));
                    engaged.extend(events);
                }
            }
        }

        // -- tasto switch del profilo attivo --
        if profile.switch_key == Some(code) {
            if value == 1 {
                self.active = (self.active + 1) % 3;
                return MappedEvents::ProfileSwitched(self.active);
            }
            return MappedEvents::Consume; // release e repeat del tasto switch
        }

        if profile.is_disabled(code) {
            return finish(engaged, MappedEvents::Consume);
        }

        let action = profile.action_for(code).cloned();
        let result = match value {
            // ---- pressione ----
            1 => match action {
                Some(ResolvedAction::Combo(keys)) => {
                    let events = combo_press(&keys);
                    self.pressed.insert(code, events_keys(&events));
                    MappedEvents::Emit(events)
                }
                Some(ResolvedAction::Sequence(steps)) => {
                    // Sequenza: tutti i passi alla pressione, come combo concatenate.
                    let mut events = Vec::new();
                    for step in &steps {
                        events.extend(combo_press(step));
                        events.extend(combo_release(step));
                    }
                    self.pressed.insert(code, Vec::new());
                    MappedEvents::Emit(events)
                }
                Some(ResolvedAction::TapHold { tap, hold }) => {
                    // niente emissioni ora: decide il rilascio (tap) o il tick (hold)
                    self.pending_tap.insert(
                        code,
                        PendingTapHold { tap, hold, start: now },
                    );
                    MappedEvents::Consume
                }
                Some(ResolvedAction::Disabled) => MappedEvents::Consume,
                None => {
                    if profile.is_passthrough(code) {
                        MappedEvents::Passthrough(raw_key_event(code, 1))
                    } else {
                        MappedEvents::Emit(vec![raw_key_event(code, 1)])
                    }
                }
            },
            // ---- auto-repeat ----
            2 => {
                if let Some(ResolvedAction::Combo(keys)) = &action {
                    // Ripete l'ultimo tasto della combo, se rimappato.
                    match keys.last().copied() {
                        Some(last) => MappedEvents::Emit(vec![raw_key_event(last, 2)]),
                        None => MappedEvents::Consume,
                    }
                } else if action.is_some() {
                    // sequenze, tap-hold e disabilitati non ripetono
                    MappedEvents::Consume
                } else {
                    MappedEvents::Passthrough(raw_key_event(code, 2))
                }
            }
            // ---- rilascio ----
            0 => {
                if let Some(pending) = self.pending_tap.remove(&code) {
                    // TAP: down+up del tasto di tocco, in un unico batch
                    MappedEvents::Emit(vec![
                        raw_key_event(pending.tap, 1),
                        raw_key_event(pending.tap, 0),
                    ])
                } else if let Some(virtual_codes) = self.pressed.remove(&code) {
                    if virtual_codes.is_empty() {
                        // sequenza: press e release già completati alla pressione
                        MappedEvents::Consume
                    } else {
                        // rilascio in ordine inverso alla pressione
                        let events = virtual_codes
                            .iter()
                            .rev()
                            .map(|&c| raw_key_event(c, 0))
                            .collect::<Vec<_>>();
                        MappedEvents::Emit(events)
                    }
                } else if action.is_some() {
                    // sequenza o tasto già rilasciato: non emettere nulla,
                    // così non arrivano rilasci di tasti virtuali mai premuti.
                    MappedEvents::Consume
                } else {
                    MappedEvents::Passthrough(raw_key_event(code, 0))
                }
            }
            _ => MappedEvents::Passthrough(raw_key_event(code, value)),
        };
        finish(engaged, result)
    }

    /// Tick periodico: risolve i tap-hold maturati come "tenuta" e verifica
    /// la combo d'emergenza (entrambi gli Shift per `EMERGENCY_HOLD`).
    pub fn tick(&mut self, now: Instant) -> TickOutcome {
        let mut outcome = TickOutcome::default();

        // tap-hold maturati -> tenuta
        let matured: Vec<u16> = self
            .pending_tap
            .iter()
            .filter(|(_, p)| now.duration_since(p.start) >= TAPPING_TERM)
            .map(|(code, _)| *code)
            .collect();
        for code in matured {
            if let Some(pending) = self.pending_tap.remove(&code) {
                let events = combo_press(&pending.hold);
                self.pressed.insert(code, events_keys(&events));
                outcome.emit.extend(events);
            }
        }

        // combo d'emergenza
        if self.profiles[self.active].emergency_combo_ok && !self.emergency_latched {
            if let (Some(l), Some(r)) = (self.shift_left, self.shift_right) {
                let start = if l < r { l } else { r };
                if now.duration_since(start) >= EMERGENCY_HOLD {
                    self.emergency_latched = true;
                    outcome.emergency_toggle = true;
                }
            }
        }
        outcome
    }

    /// Rilascia tutti i tasti virtuali attualmente tracciati come premuti.
    pub fn release_all_tracked(&mut self) -> Vec<u16> {
        let mut all = Vec::new();
        for codes in self.pressed.values() {
            all.extend_from_slice(codes);
        }
        self.pressed.clear();
        // i tap-hold pendenti al cambio profilo/ricaricamento: nulla è stato
        // emesso, quindi basta dimenticarli
        self.pending_tap.clear();
        all.sort_unstable();
        all.dedup();
        all
    }
}

/// Unisce gli eventi dei tap-hold risolti al risultato del processing.
fn finish(engaged: Vec<InputEvent>, result: MappedEvents) -> MappedEvents {
    if engaged.is_empty() {
        return result;
    }
    match result {
        MappedEvents::Emit(events) => {
            let mut all = engaged;
            all.extend(events);
            MappedEvents::Emit(all)
        }
        MappedEvents::Passthrough(e) => {
            let mut all = engaged;
            all.push(e);
            MappedEvents::Emit(all)
        }
        MappedEvents::Consume => MappedEvents::Emit(engaged),
        switched @ MappedEvents::ProfileSwitched(_) => switched,
    }
}

fn raw_key_event(code: u16, value: i32) -> InputEvent {
    KeyEvent::new(KeyCode(code), value).into()
}

/// Pressione di una combo: prima tutti i modificatori, poi i tasti normali.
fn combo_press(keys: &[u16]) -> Vec<InputEvent> {
    let (mut mods, mut normal): (Vec<u16>, Vec<u16>) = (Vec::new(), Vec::new());
    for &c in keys {
        if is_modifier(c) {
            mods.push(c);
        } else {
            normal.push(c);
        }
    }
    mods.sort_unstable();
    normal.sort_unstable();
    mods.iter()
        .chain(normal.iter())
        .map(|&c| raw_key_event(c, 1))
        .collect()
}

/// Rilascio di una combo: ordine inverso rispetto alla pressione
/// (prima i tasti normali, poi i modificatori, ognuno al contrario).
fn combo_release(keys: &[u16]) -> Vec<InputEvent> {
    let (mut mods, mut normal): (Vec<u16>, Vec<u16>) = (Vec::new(), Vec::new());
    for &c in keys {
        if is_modifier(c) {
            mods.push(c);
        } else {
            normal.push(c);
        }
    }
    normal.sort_unstable_by_key(|&c| std::cmp::Reverse(c));
    mods.sort_unstable_by_key(|&c| std::cmp::Reverse(c));
    normal
        .iter()
        .chain(mods.iter())
        .map(|&c| raw_key_event(c, 0))
        .collect()
}

fn events_keys(events: &[InputEvent]) -> Vec<u16> {
    events.iter().map(|e| e.code()).collect()
}

fn is_modifier(code: u16) -> bool {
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
    .any(|m| m.code() == code)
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

    fn t0() -> Instant {
        Instant::now()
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

    // ---- profili e switch ----

    #[test]
    fn profile_switch_cycles_and_consumes() {
        let (_, mut m) = cfg_with("[profiles]\nswitch_key = \"KEY_F9\"");
        assert_eq!(m.active_profile(), 0);
        assert_eq!(m.process(KeyCode::KEY_F9.code(), 1), MappedEvents::ProfileSwitched(1));
        assert_eq!(m.active_profile(), 1);
        assert_eq!(m.process(KeyCode::KEY_F9.code(), 0), MappedEvents::Consume);
        assert_eq!(m.process(KeyCode::KEY_F9.code(), 2), MappedEvents::Consume);
        let _ = m.process(KeyCode::KEY_F9.code(), 1);
        let _ = m.process(KeyCode::KEY_F9.code(), 0);
        assert_eq!(m.process(KeyCode::KEY_F9.code(), 1), MappedEvents::ProfileSwitched(0));
        assert_eq!(m.active_profile(), 0);
    }

    #[test]
    fn profile_switch_uses_active_profile_key() {
        // solo il profilo 1 ha il proprio switch: attivo il profilo 1 e verifico
        let (_, mut m) = cfg_with(
            "[profiles.1]\nswitch_key = \"KEY_F10\"\n\n[profiles.1.mappings]\nKEY_SPACE.action = \"combo\"\nKEY_SPACE.keys = [\"KEY_A\"]",
        );
        // nel profilo 0 F10 non è switch: passa come tasto normale
        assert_eq!(
            m.process(KeyCode::KEY_F10.code(), 1),
            MappedEvents::Emit(vec![raw_key_event(KeyCode::KEY_F10.code(), 1)])
        );
        let _ = m.process(KeyCode::KEY_F10.code(), 0);
        // entra nel profilo 1 con lo switch del profilo 0... non esiste: usa la
        // cattura per profilo — attiviamo manualmente il profilo 1 via switch del 1? no:
        // il profilo 1 si attiva solo dal profilo 0 col F10... qui simuliamo il passaggio
        // imponendo il profilo attivo tramite mapping. Verifica semplificata: lo switch
        // del profilo attivo viene consultato, non quello degli altri.
        m.active = 1;
        assert_eq!(m.process(KeyCode::KEY_F10.code(), 1), MappedEvents::ProfileSwitched(2));
    }

    #[test]
    fn profile_switch_releases_tracked_keys() {
        let (_, mut m) = cfg_with(
            "[mappings.KEY_F1]\naction = \"combo\"\nkeys = [\"KEY_LEFTCTRL\", \"KEY_A\"]\n\n[profiles]\nswitch_key = \"KEY_F9\"",
        );
        let _ = m.process(KeyCode::KEY_F1.code(), 1);
        // release_all_tracked ordina e deduplica: CTRL (29) prima di A (30)
        assert_eq!(m.release_all_tracked(), vec![KeyCode::KEY_LEFTCTRL.code(), KeyCode::KEY_A.code()]);
        // dopo il rilascio di emergenza, la release fisica non emette nulla
        assert_eq!(m.process(KeyCode::KEY_F1.code(), 0), MappedEvents::Consume);
    }

    // ---- tap-hold ----

    #[test]
    fn taphold_tap() {
        let (_, mut m) = cfg_with(
            "[mappings.KEY_CAPSLOCK]\naction = \"tap_hold\"\ntap = \"KEY_ESC\"\nhold = [\"KEY_LEFTCTRL\"]",
        );
        let t = t0();
        assert_eq!(m.process_at(KeyCode::KEY_CAPSLOCK.code(), 1, t), MappedEvents::Consume);
        // rilascio entro il tapping term -> tap di ESC (down+up)
        assert_eq!(
            m.process_at(KeyCode::KEY_CAPSLOCK.code(), 0, t + TAPPING_TERM / 2),
            MappedEvents::Emit(vec![
                raw_key_event(KeyCode::KEY_ESC.code(), 1),
                raw_key_event(KeyCode::KEY_ESC.code(), 0),
            ])
        );
        assert!(m.release_all_tracked().is_empty());
    }

    #[test]
    fn taphold_hold_via_tick() {
        let (_, mut m) = cfg_with(
            "[mappings.KEY_CAPSLOCK]\naction = \"tap_hold\"\ntap = \"KEY_ESC\"\nhold = [\"KEY_LEFTCTRL\"]",
        );
        let t = t0();
        let _ = m.process_at(KeyCode::KEY_CAPSLOCK.code(), 1, t);
        // il tick oltre il tapping term -> tenuta: CTRL giù
        let out = m.tick(t + TAPPING_TERM + Duration::from_millis(10));
        assert_eq!(out.emit, vec![raw_key_event(KeyCode::KEY_LEFTCTRL.code(), 1)]);
        assert!(!out.emergency_toggle);
        // release fisica -> CTRL su
        assert_eq!(
            m.process_at(KeyCode::KEY_CAPSLOCK.code(), 0, t + TAPPING_TERM + Duration::from_millis(100)),
            MappedEvents::Emit(vec![raw_key_event(KeyCode::KEY_LEFTCTRL.code(), 0)])
        );
        assert!(m.release_all_tracked().is_empty());
    }

    #[test]
    fn taphold_permissive_hold() {
        let (_, mut m) = cfg_with(
            "[mappings.KEY_CAPSLOCK]\naction = \"tap_hold\"\ntap = \"KEY_ESC\"\nhold = [\"KEY_LEFTCTRL\"]",
        );
        let t = t0();
        let _ = m.process_at(KeyCode::KEY_CAPSLOCK.code(), 1, t);
        // un altro tasto premuto mentre il tap-hold è pendente -> tenuta immediata
        assert_eq!(
            m.process_at(KeyCode::KEY_A.code(), 1, t + Duration::from_millis(50)),
            MappedEvents::Emit(vec![
                raw_key_event(KeyCode::KEY_LEFTCTRL.code(), 1),
                raw_key_event(KeyCode::KEY_A.code(), 1),
            ])
        );
        // release di entrambi: A su (unmapped -> passthrough), poi CTRL su
        assert_eq!(
            m.process_at(KeyCode::KEY_A.code(), 0, t + Duration::from_millis(60)),
            MappedEvents::Passthrough(raw_key_event(KeyCode::KEY_A.code(), 0))
        );
        assert_eq!(
            m.process_at(KeyCode::KEY_CAPSLOCK.code(), 0, t + Duration::from_millis(70)),
            MappedEvents::Emit(vec![raw_key_event(KeyCode::KEY_LEFTCTRL.code(), 0)])
        );
        assert!(m.release_all_tracked().is_empty());
    }

    // ---- combo d'emergenza ----

    #[test]
    fn emergency_combo_toggle() {
        let (_, mut m) = cfg_with("");
        let t = t0();
        let _ = m.process_at(KeyCode::KEY_LEFTSHIFT.code(), 1, t);
        // un solo shift: nessun trigger
        assert!(!m.tick(t + EMERGENCY_HOLD).emergency_toggle);
        let _ = m.process_at(KeyCode::KEY_RIGHTSHIFT.code(), 1, t + Duration::from_millis(100));
        // il conto parte dal PRIMO shift sceso (t): a t+1500 mancano 500ms
        assert!(!m.tick(t + EMERGENCY_HOLD - Duration::from_millis(500)).emergency_toggle);
        // entrambi giù da più di EMERGENCY_HOLD -> toggle
        assert!(m.tick(t + Duration::from_millis(100) + EMERGENCY_HOLD).emergency_toggle);
        // latch: non ri-scatta finché uno shift non viene rilasciato
        assert!(!m.tick(t + Duration::from_millis(100) + EMERGENCY_HOLD * 2).emergency_toggle);
        let _ = m.process_at(KeyCode::KEY_RIGHTSHIFT.code(), 0, t + Duration::from_millis(5000));
        assert!(!m.tick(t + Duration::from_millis(9000)).emergency_toggle);
    }

    #[test]
    fn emergency_combo_disabled_when_shifts_mapped() {
        let (_, mut m) = cfg_with("[mappings.KEY_LEFTSHIFT]\naction = \"key\"\nkeys = [\"KEY_A\"]");
        let t = t0();
        let _ = m.process_at(KeyCode::KEY_LEFTSHIFT.code(), 1, t);
        let _ = m.process_at(KeyCode::KEY_RIGHTSHIFT.code(), 1, t);
        assert!(!m.tick(t + EMERGENCY_HOLD * 3).emergency_toggle);
    }
}
