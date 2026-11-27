use thiserror::Error;

#[derive(Error, Debug)]
pub enum Error {
    #[error("impossibile aprire il dispositivo {path}: {source}")]
    DeviceOpen {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("dispositivo non trovato (nome atteso: {0})")]
    DeviceNotFound(String),
    #[error("chiave non valida nella configurazione: {0}")]
    InvalidKey(String),
    #[error("configurazione non valida: {0}")]
    InvalidConfig(String),
    #[error("errore uinput: {0}")]
    Uinput(String),
}

pub type Result<T> = std::result::Result<T, Error>;
