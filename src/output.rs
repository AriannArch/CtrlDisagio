//! Creazione della tastiera virtuale uinput ed emissione degli eventi.

use crate::error::{Error, Result};
use evdev::{
    uinput::VirtualDevice, AttributeSet, InputEvent, KeyCode, KeyEvent, RelativeAxisCode,
};

/// Tastiera virtuale: tutte le applicazioni ricevono gli input solo da qui.
///
/// Nota: i LED (Caps/Num Lock) non sono dichiarati tra le capability perché
/// il builder uinput di evdev 0.13 non lo supporta: gli eventi EV_LED inoltrati
/// dalla tastiera fisica vengono scartati silenziosamente dal kernel e il LED
/// della tastiera fisica potrebbe non sincronizzarsi (limitazione documentata).
pub struct VirtualKeyboard {
    device: VirtualDevice,
}

impl VirtualKeyboard {
    /// Registra tutti i codici KEY standard e gli assi relativi (per eventi
    /// inoltrati), così la tastiera virtuale è funzionalmente equivalente
    /// a una tastiera reale.
    pub fn create() -> Result<Self> {
        let keys: AttributeSet<KeyCode> = (1u16..=0x2ff).map(KeyCode).collect();

        let axes: AttributeSet<RelativeAxisCode> = [RelativeAxisCode::REL_WHEEL, RelativeAxisCode::REL_HWHEEL]
            .into_iter()
            .collect();

        let device = VirtualDevice::builder()
            .map_err(|e| Error::Uinput(format!("apertura /dev/uinput fallita: {e} (servono permessi sul gruppo input)")))?
            .name("ctrldisagio virtual keyboard")
            .with_keys(&keys)
            .map_err(|e| Error::Uinput(e.to_string()))?
            .with_relative_axes(&axes)
            .map_err(|e| Error::Uinput(e.to_string()))?
            .build()
            .map_err(|e| Error::Uinput(format!("build uinput fallita: {e}")))?;

        log::info!("tastiera virtuale creata");
        let mut kb = Self { device };
        kb.grant_node_permissions();
        Ok(kb)
    }

    /// udev può applicare i suoi permessi al nodo DOPO la nostra chmod:
    /// ritentiamo per un secondo, e comunque la regola udev inclusa nel
    /// progetto (99-ctrldisagio-virtual.rules) rende il fix persistente.
    fn grant_node_permissions(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let perms = std::fs::Permissions::from_mode(0o666);
        for delay in [0, 300, 1000] {
            std::thread::sleep(std::time::Duration::from_millis(delay));
            if let Ok(nodes) = self.device.enumerate_dev_nodes_blocking() {
                for node in nodes.flatten() {
                    match std::fs::set_permissions(&node, perms.clone()) {
                        Ok(()) => {
                            log::info!("nodo virtuale {node:?}: permessi 0666 applicati");
                            // verifica: se udev ha già ripristinato 660, riproviamo
                            let cur = std::fs::metadata(&node)
                                .map(|m| m.permissions().mode() & 0o777)
                                .unwrap_or(0);
                            if cur == 0o666 {
                                return;
                            }
                        }
                        Err(e) => log::warn!("chmod su {node:?} fallito: {e}"),
                    }
                }
            }
        }
        log::warn!("permessi 0666 non confermati: installa la regola udev 99-ctrldisagio-virtual.rules");
    }

    /// Emette un batch di eventi; `emit` aggiunge automaticamente SYN_REPORT.
    pub fn emit(&mut self, events: &[InputEvent]) -> Result<()> {
        if events.is_empty() {
            return Ok(());
        }
        self.device
            .emit(events)
            .map_err(|e| Error::Uinput(format!("emit fallito: {e}")))
    }

    /// Emette un evento generico (usato per inoltrare EV_MSC e simili).
    pub fn emit_raw(&mut self, ev: &InputEvent) -> Result<()> {
        self.emit(std::slice::from_ref(ev))
    }

    /// Rilascia tutti i tasti ancora premuti: usato all'arresto e in
    /// modalità d'emergenza per non lasciare tasti virtuali bloccati.
    pub fn release_all(&mut self, pressed: &[u16]) -> Result<()> {
        if pressed.is_empty() {
            return Ok(());
        }
        let events: Vec<InputEvent> = pressed
            .iter()
            .map(|&code| KeyEvent::new(KeyCode(code), 0).into())
            .collect();
        self.device
            .emit(&events)
            .map_err(|e| Error::Uinput(format!("release_all fallito: {e}")))?;
        log::warn!("rilasciati {} tasti virtuali rimasti premuti", pressed.len());
        Ok(())
    }
}

