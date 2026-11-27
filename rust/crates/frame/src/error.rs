use crate::{image::ImageError, transport::TransportError};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Transport(#[from] TransportError),
    #[error("failed to read the response body: {0}")]
    Io(#[from] std::io::Error),
    #[error("the cast token was revoked")]
    Unpaired,
    #[error("unexpected HTTP status {0}")]
    Status(u16),
    #[error("invalid response: {0}")]
    InvalidResponse(&'static str),
    #[error("response exceeds {0} bytes")]
    TooLarge(u64),
    #[error("the diff cursor did not advance")]
    CursorDidNotAdvance,
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Base64(#[from] ente_core::b64::DecodeError),
    #[error(transparent)]
    Crypto(#[from] ente_core::crypto::Error),
    #[error(transparent)]
    Cast(#[from] ente_cast::Error),
    #[error(transparent)]
    Image(#[from] ImageError),
    #[error("the embedded font is invalid")]
    InvalidFont,
}

impl Error {
    pub fn is_unpaired(&self) -> bool {
        matches!(self, Self::Unpaired)
    }
}

pub type Result<T> = std::result::Result<T, Error>;
