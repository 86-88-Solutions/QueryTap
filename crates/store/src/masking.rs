use querytap_proxy::MaskConfig;

use crate::{Result, Store};

impl Store {
    pub fn masking(&self) -> Result<MaskConfig> {
        self.setting("masking")
    }

    pub fn set_masking(&self, masking: &MaskConfig) -> Result<()> {
        self.set_setting("masking", masking)
    }
}
