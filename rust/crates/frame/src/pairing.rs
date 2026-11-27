use ente_cast::CastPayload;
use ente_core::crypto::Key;
use serde::{Deserialize, Serialize};

use crate::{Result, secret::Secret};

pub const PAIRING_CODE_LIFETIME_SECONDS: u64 = 60 * 60;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Pairing {
    #[serde(rename = "collectionID")]
    collection_id: i64,
    cast_token: Secret,
    collection_key: Secret,
}

impl Pairing {
    pub fn from_payload(payload: CastPayload) -> Result<Self> {
        let collection_key = Secret::new(payload.collection_key);
        collection_key.key()?;
        Ok(Self {
            collection_id: payload.collection_id,
            cast_token: Secret::new(payload.cast_token),
            collection_key,
        })
    }

    pub fn collection_id(&self) -> i64 {
        self.collection_id
    }

    pub(crate) fn cast_token(&self) -> &str {
        self.cast_token.expose()
    }

    pub(crate) fn collection_key(&self) -> Result<Key> {
        self.collection_key.key()
    }
}

#[derive(Debug, Eq, PartialEq)]
pub enum PairingStatus {
    Waiting,
    Paired(Pairing),
    Expired,
}

#[cfg(test)]
mod tests {
    use super::*;
    use ente_core::b64;

    fn payload(collection_key: String) -> CastPayload {
        CastPayload {
            collection_id: 7,
            cast_token: "cast_secret_token".into(),
            collection_key,
        }
    }

    #[test]
    fn round_trips_through_json_without_leaking_in_debug() {
        let key = Key::generate();
        let pairing = Pairing::from_payload(payload(b64::encode(key.as_bytes()))).unwrap();
        let debug = format!("{pairing:?}");
        assert!(!debug.contains("cast_secret_token"));
        assert!(!debug.contains(&b64::encode(key.as_bytes())));

        let json = serde_json::to_string(&pairing).unwrap();
        assert!(json.contains(r#""collectionID":7"#));
        let restored: Pairing = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, pairing);
        assert_eq!(restored.collection_key().unwrap(), key);
        assert_eq!(restored.cast_token(), "cast_secret_token");
    }

    #[test]
    fn rejects_invalid_collection_key() {
        assert!(Pairing::from_payload(payload("not base64".into())).is_err());
        assert!(Pairing::from_payload(payload(b64::encode(&[0; 16]))).is_err());
    }
}
