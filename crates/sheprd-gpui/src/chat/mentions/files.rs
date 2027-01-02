//! The files and folders under a chat's folder, as Git lists them there.
//! Blocking, so for the background executor only.

use crate::{git, teleport::Host};
use sheprd_client::shell_quote;
use std::{
    collections::BTreeSet,
    path::{Component, Path},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

/// The most files listed, which bounds what a monorepo costs to keep and rank.
const MAX_FILES: usize = 50_000;
/// The longest listing read.
const MAX_BYTES: usize = 16 << 20;
const DEADLINE: Duration = Duration::from_secs(30);

/// Files Git tracks or would, relative to the folder it runs in.
const LIST: [&str; 5] = [
    "ls-files",
    "-z",
    "--cached",
    "--others",
    "--exclude-standard",
];

/// What is under `folder` on `host`: folders end in `/`, and what is nearest
/// the top comes first.
pub(super) fn read(
    host: &Host,
    folder: &str,
    cancelled: &AtomicBool,
) -> crate::Result<Vec<String>> {
    let listing = if host.is_local() {
        git::git_bytes(
            folder,
            &LIST,
            "list files", // i18n: data
            Instant::now() + DEADLINE,
            &|| cancelled.load(Ordering::Acquire),
            MAX_BYTES,
        )?
    } else {
        host.capture_within(&script(folder), DEADLINE, cancelled)?
    };
    Ok(entries(&listing))
}

/// [`LIST`] in `folder`, as a script that fails outside a checkout and cuts
/// an overlong listing rather than refusing it.
pub(super) fn script(folder: &str) -> String {
    format!(
        // i18n: data
        "cd {} && git rev-parse --git-dir >/dev/null || exit 1\n\
         git -c core.fsmonitor=false {} | head -c {MAX_BYTES}\n",
        shell_quote(folder),
        LIST.join(" "),
    )
}

/// The names in a NUL-separated listing and the folders they are in. A name
/// cut short, not UTF-8, outside the folder, or that would not show as it
/// reads is left out.
pub(super) fn entries(listing: &[u8]) -> Vec<String> {
    let whole = listing
        .iter()
        .rposition(|byte| *byte == 0)
        .map_or(&[][..], |end| &listing[..end]);
    let mut found = BTreeSet::new();
    for name in whole
        .split(|byte| *byte == 0)
        .filter_map(|name| std::str::from_utf8(name).ok())
        .filter(|name| plain(name))
        .take(MAX_FILES)
    {
        // A folder already met has its own parents listed.
        for (at, _) in name.rmatch_indices('/') {
            if !found.insert(name[..=at].to_owned()) {
                break;
            }
        }
        found.insert(name.to_owned());
    }
    let mut found: Vec<String> = found.into_iter().collect();
    found.sort_by_key(|name| name.trim_end_matches('/').matches('/').count());
    found
}

fn plain(name: &str) -> bool {
    !name.is_empty()
        && !name.chars().any(sheprd_client::text::unsafe_char)
        && Path::new(name)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}
