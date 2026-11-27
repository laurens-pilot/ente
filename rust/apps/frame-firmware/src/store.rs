use anyhow::Result;
use ente_frame::Pairing;
use esp_idf_svc::nvs::{EspDefaultNvs, EspDefaultNvsPartition};

const NAMESPACE: &str = "frame";
const PAIRING_KEY: &str = "pairing";
const PAIRING_MAX_BYTES: usize = 1024;

pub struct Store {
    nvs: EspDefaultNvs,
}

impl Store {
    pub fn open(partition: EspDefaultNvsPartition) -> Result<Self> {
        Ok(Self {
            nvs: EspDefaultNvs::new(partition, NAMESPACE, true)?,
        })
    }

    pub fn pairing(&self) -> Result<Option<Pairing>> {
        let mut buffer = vec![0; PAIRING_MAX_BYTES];
        match self.nvs.get_blob(PAIRING_KEY, &mut buffer)? {
            Some(bytes) => Ok(Some(serde_json::from_slice(bytes)?)),
            None => Ok(None),
        }
    }

    pub fn save(&self, pairing: &Pairing) -> Result<()> {
        self.nvs
            .set_blob(PAIRING_KEY, &serde_json::to_vec(pairing)?)?;
        Ok(())
    }

    pub fn forget(&self) -> Result<()> {
        self.nvs.remove(PAIRING_KEY)?;
        Ok(())
    }
}
