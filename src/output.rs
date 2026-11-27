//! Creazione della tastiera virtuale uinput ed emissione degli eventi.

use crate::error::{Error, Result};
use evdev::{
    uinput::VirtualDevice, AttributeSet, InputEvent, KeyCode, KeyEvent, RelativeAxisCode,
};

/// Tastiera virtuale: tutte le applicazioni ricevono gli input solo da qui.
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
        Ok(Self { device })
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
        self.emit(&[ev.clone()])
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

