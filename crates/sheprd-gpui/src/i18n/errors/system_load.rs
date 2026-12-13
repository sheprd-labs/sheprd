//! CPU and memory reading failures, from `error-system-load.ftl`.

use super::Localize;
use crate::{i18n::fl, system_load::Error};

impl Localize for Error {
    fn localize(&self) -> String {
        match self {
            #[cfg(feature = "bedside")]
            Self::Bedside(_) => fl!("error-system-load-bedside"),
            #[cfg(feature = "bedside")]
            Self::BedsideProtocol(Some(version)) => {
                let ours = bedside_client::proto::VERSION;
                if *version < ours {
                    fl!(
                        "error-system-load-bedside-protocol-older",
                        version = *version,
                        ours = ours
                    )
                } else {
                    fl!(
                        "error-system-load-bedside-protocol-newer",
                        version = *version,
                        ours = ours
                    )
                }
            }
            #[cfg(feature = "bedside")]
            Self::BedsideProtocol(None) => fl!("error-system-load-bedside-protocol-unknown"),
            #[cfg(feature = "bedside")]
            Self::BedsideNoEvents => fl!("error-system-load-bedside-no-events"),
            #[cfg(feature = "bedside")]
            Self::BedsideUnsupported => fl!("error-system-load-bedside-unsupported"),
            Self::Output => fl!("error-system-load-output"),
            Self::Remote(_) => fl!("error-system-load-remote"),
            Self::Unsupported(system) => fl!(
                "error-system-load-unsupported",
                system = format!("{system:?}")
            ),
        }
    }
}
