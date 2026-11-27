use std::fmt;

use ente_core::{b64, crypto::Key};
use serde::{Deserialize, Serialize};

#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(transparent)]
pub(crate) struct Secret(String);

impl Secret {
    pub(crate) fn new(value: String) -> Self {
        Self(value)
    }

    pub(crate) fn from_key(key: &Key) -> Self {
        Self(b64::encode(key.as_bytes()))
    }

    pub(crate) fn expose(&self) -> &str {
        &self.0
    }

    pub(crate) fn key(&self) -> crate::Result<Key> {
        Ok(Key::try_from_slice(&b64::decode(&self.0)?)?)
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("<redacted>")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_output_is_redacted() {
        let key = Key::generate();
        let secret = Secret::from_key(&key);
        assert_eq!(format!("{secret:?}"), "<redacted>");
        assert_eq!(secret.key().unwrap(), key);
    }

    #[test]
    fn serializes_as_plain_string() {
        let secret = Secret::new("value".into());
        assert_eq!(serde_json::to_string(&secret).unwrap(), r#""value""#);
    }
}
