//! Lettura degli eventi evdev dalla tastiera con EVIOCGRAB (intercettazione esclusiva).

use crate::device::DeviceInfo;
use crate::error::{Error, Result};
use evdev::{Device, InputEvent};
use std::path::Path;

/// Connessione viva alla tastiera fisica.
pub struct GrabbedKeyboard {
    device: Device,
    pub info: DeviceInfo,
}

/// Imposta O_NONBLOCK sul fd: senza, fetch_events blocca e i segnali
/// (SIGTERM/SIGHUP) verrebbero gestiti solo alla pressione di un tasto.
fn set_nonblocking(device: &Device) {
    use nix::fcntl::{fcntl, FcntlArg, OFlag};
    use std::os::fd::AsRawFd;
    let _ = fcntl(device.as_raw_fd(), FcntlArg::F_SETFL(OFlag::O_NONBLOCK));
}

impl GrabbedKeyboard {
    /// Apre il dispositivo in sola lettura, senza grab: usato da --test
    /// per osservare gli eventi senza intercettarli.
    pub fn open_observer(info: &DeviceInfo) -> Result<Self> {
        let path = Path::new(&info.path);
        let device = Device::open(path).map_err(|e| Error::DeviceOpen {
            path: info.path.display().to_string(),
            source: e,
        })?;
        set_nonblocking(&device);
        Ok(Self {
            device,
            info: info.clone(),
        })
    }

    /// Apre il dispositivo, verifica la capability tastiera e attiva il grab.
    /// Il grab impedisce alla tastiera di inviare eventi direttamente al sistema:
    /// tutti gli input devono passare dalla tastiera virtuale.
    pub fn open(info: &DeviceInfo) -> Result<Self> {
        let path = Path::new(&info.path);
        let mut device = Device::open(path).map_err(|e| Error::DeviceOpen {
            path: info.path.display().to_string(),
            source: e,
        })?;
        if device.supported_keys().map(|k| k.into_iter().count()).unwrap_or(0) == 0 {
            return Err(Error::DeviceOpen {
                path: info.path.display().to_string(),
                source: std::io::Error::new(
                    std::io::ErrorKind::Unsupported,
                    "il dispositivo non espone eventi EV_KEY",
                ),
            });
        }
        set_nonblocking(&device);
        device
            .grab()
            .map_err(|e| Error::DeviceOpen {
                path: info.path.display().to_string(),
                source: std::io::Error::other(format!("EVIOCGRAB fallito: {e}")),
            })?;
        log::info!("grab attivo su {} ({})", info.path.display(), info.name);
        Ok(Self {
            device,
            info: info.clone(),
        })
    }

    /// Legge tutti gli eventi disponibili (chiamata non bloccante).
    pub fn poll(&mut self) -> Result<Vec<InputEvent>> {
        match self.device.fetch_events() {
            Ok(sync) => Ok(sync.collect()),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => Ok(Vec::new()),
            Err(e) => Err(Error::DeviceOpen {
                path: self.info.path.display().to_string(),
                source: e,
            }),
        }
    }

    /// Rilascia il grab, ripristinando il normale funzionamento della tastiera.
    pub fn release(&mut self) {
        let _ = self.device.ungrab();
        log::info!("grab rilasciato su {}", self.info.path.display());
    }

    /// File descriptor del dispositivo, per poll(2)/epoll.
    pub fn raw_fd(&self) -> std::os::fd::RawFd {
        use std::os::fd::AsRawFd;
        self.device.as_raw_fd()
    }

    /// Riconnette dopo una disconnessione: cerca nuovamente la tastiera.
    pub fn reconnect(cfg_path: &str, cfg_name: &str) -> Result<Self> {
        let info = crate::device::find(cfg_path, cfg_name)?;
        Self::open(&info)
    }
}



