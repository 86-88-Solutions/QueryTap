use querytap_detect::Tuning;

use crate::{Result, Store};

const KEY: &str = "tuning";

impl Store {
    pub fn tuning(&self) -> Result<Tuning> {
        self.setting(KEY)
    }

    /// Saves per-listener rules, muted queries and excluded tables. They apply to queries
    /// stored from now on, and to a re-check.
    pub fn set_tuning(&mut self, tuning: &Tuning) -> Result<()> {
        self.set_setting(KEY, tuning)?;
        self.detector.set_tuning(tuning.clone());
        Ok(())
    }

    /// Hides a query shape from Issues and stops flagging it. Its stored issues stay, so
    /// unmuting brings them back.
    pub fn mute(&mut self, fingerprint: &str) -> Result<()> {
        let mut tuning = self.tuning()?;
        if !tuning.muted.iter().any(|m| m == fingerprint) {
            tuning.muted.push(fingerprint.to_owned());
            self.set_tuning(&tuning)?;
        }
        Ok(())
    }

    pub fn unmute(&mut self, fingerprint: &str) -> Result<()> {
        let mut tuning = self.tuning()?;
        tuning.muted.retain(|m| m != fingerprint);
        self.set_tuning(&tuning)
    }
}
