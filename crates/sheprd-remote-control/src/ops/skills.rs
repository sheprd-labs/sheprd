//! Host-side handlers for `skills.scan` and `skills.install`.

use crate::skills;
use sheprd_client::link::{
    Refusal,
    ops::{SkillInstalled, SkillInventory, SkillsInstall},
};

pub(super) fn scan(local: bool) -> Result<SkillInventory, Refusal> {
    skills::scan_home(local).map_err(|error| error.to_refusal())
}

pub(super) fn install(request: &SkillsInstall) -> Result<SkillInstalled, Refusal> {
    skills::install_home(request).map_err(|error| error.to_refusal())?;
    Ok(SkillInstalled {})
}
