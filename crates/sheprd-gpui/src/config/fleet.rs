//! `[fleet]`: how this computer takes part in fleet-wide features.
//! Preferences sync stays opt-in: nothing about the sidebar leaves the
//! machine until the user turns it on.

use serde::Deserialize;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct FleetConfig {
    #[serde(rename = "preferences-sync")]
    pub preferences_sync: PreferencesSyncConfig,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct PreferencesSyncConfig {
    /// Sync the curated sidebar preferences across this fleet's
    /// computers. Off means no traffic at all: the worker never starts.
    /// `false` is the default, so the feature is strictly opt-in.
    pub enabled: bool,
}
