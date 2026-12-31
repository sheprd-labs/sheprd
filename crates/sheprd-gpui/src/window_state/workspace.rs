//! The workspace a window's record names, and how to find it again after a
//! restart of the computer.
use serde::{Deserialize, Serialize};

/// The longest text kept of one field, in bytes. Most of them come from a
/// daemon, maybe on another computer, and the records of the most windows must
/// always fit in the file.
const MAX_TEXT_BYTES: usize = 1024;
/// The same for a folder: the longest path Linux takes (`PATH_MAX`), which is
/// four times that of macOS. In a new Herdr 1 process only it finds the
/// workspace.
const MAX_FOLDER_BYTES: usize = 4096;
/// The most bytes of JSON a [`Workspace`]'s five texts take, as [`fits_in`] says.
pub(super) const MAX_JSON_BYTES: usize = 4 * MAX_JSON_TEXT_BYTES + 2 * MAX_FOLDER_BYTES;
/// The most bytes of JSON one other text takes.
pub(super) const MAX_JSON_TEXT_BYTES: usize = 2 * MAX_TEXT_BYTES;

/// Whether `text` may be kept: at most `most` bytes, and twice that in JSON,
/// which takes two for a quote and up to six for a control character.
fn fits_in(text: &str, most: usize) -> bool {
    let escaped = |byte: u8| match byte {
        b'"' | b'\\' => 2,
        ..b' ' => 6,
        _ => 1,
    };
    text.len() <= most && text.bytes().map(escaped).sum::<usize>() <= 2 * most
}

/// Whether `text`, any but a folder, may be kept.
pub(super) fn fits(text: &str) -> bool {
    fits_in(text, MAX_TEXT_BYTES)
}

/// A workspace as a window last showed it.
///
/// The app's own IDs for the workspaces it keeps (herdr-core, tmux) are never
/// given to another one. Herdr 1 keeps its IDs when it restores its session,
/// but numbers from the start again when it starts without one: an ID is only
/// certain within one daemon process, and the folder counts beyond it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Workspace {
    pub(crate) id: String,
    /// The Herdr 1 process that gave the ID; `None` for a kept workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) boot: Option<String>,
    /// The folder it was opened in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) folder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) branch: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) name: String,
}

impl Workspace {
    /// Without the texts that do not [fit](fits). `None` when the ID or the
    /// process does not: cut short, or without its process, the ID could be
    /// another workspace's.
    pub(super) fn bounded(mut self) -> Option<Self> {
        if !fits(&self.id) || !self.boot.as_deref().is_none_or(fits) {
            return None;
        }
        self.folder
            .take_if(|folder| !fits_in(folder, MAX_FOLDER_BYTES));
        self.branch.take_if(|branch| !fits(branch));
        if !fits(&self.name) {
            self.name.clear();
        }
        Some(self)
    }

    /// Which of `listed`, the workspaces of a Herdr 1, this one of it now is.
    ///
    /// The ID alone decides while the process that gave it runs: when it is
    /// not listed, it was closed, and another one in its folder is not it. In
    /// another process it must have the same folder, or the same ID and name,
    /// as when its folder changed; the one with most in common wins, then the
    /// first.
    pub(crate) fn find<'a>(&self, listed: &'a [Self]) -> Option<&'a Self> {
        if listed.iter().any(|other| other.boot == self.boot) {
            let same = |other: &&Self| other.id == self.id && other.boot == self.boot;
            return listed.iter().find(same);
        }
        let likeness = |other: &Self| {
            let folder = self.folder.is_some() && other.folder == self.folder;
            let id = other.id == self.id;
            let name = other.name == self.name;
            (folder || id && name).then_some((folder, id, name, other.branch == self.branch))
        };
        let alike = listed
            .iter()
            .rev()
            .filter_map(|other| Some((likeness(other)?, other)));
        // The last of equals wins, which is the first one listed.
        alike.max_by_key(|(likeness, _)| *likeness).map(|(_, w)| w)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::Workspace;

    fn of(id: &str, boot: Option<&str>, folder: &str, name: &str) -> Workspace {
        Workspace {
            id: id.into(),
            boot: boot.map(str::to_owned),
            folder: (!folder.is_empty()).then(|| folder.into()),
            branch: Some("main".into()),
            name: name.into(),
        }
    }

    fn found<'a>(saved: &Workspace, listed: &'a [Workspace]) -> Option<&'a str> {
        saved.find(listed).map(|found| found.id.as_str())
    }

    #[test]
    fn the_id_decides_within_one_process() {
        let saved = of("w2", Some("one"), "/api", "api");
        let listed = [
            of("w1", Some("one"), "/api", "api"),
            of("w2", Some("one"), "/elsewhere", "renamed"),
        ];
        assert_eq!(found(&saved, &listed), Some("w2"));
    }

    #[test]
    fn another_one_in_the_folder_of_a_closed_one_is_not_it() {
        let saved = of("w2", Some("one"), "/api", "api");
        let listed = [
            of("w1", Some("one"), "/web", "web"),
            of("w3", Some("one"), "/api", "api"),
        ];
        assert_eq!(found(&saved, &listed), None);
    }

    #[test]
    fn a_daemon_started_afresh_is_searched_by_folder() {
        let saved = of("w1", Some("one"), "/api", "api");
        let listed = [
            of("w1", Some("two"), "/web", "web"),
            of("w2", Some("two"), "/api", "api"),
        ];
        assert_eq!(found(&saved, &listed), Some("w2"));
        assert_eq!(found(&saved, &listed[..1]), None, "other work, old ID");
    }

    #[test]
    fn a_restored_session_keeps_its_ids() {
        let saved = of("w2", Some("one"), "/api", "api");
        let listed = [
            of("w1", Some("two"), "/api", "api"),
            of("w2", Some("two"), "/api", "api"),
        ];
        assert_eq!(found(&saved, &listed), Some("w2"));
        // Its folder changed while the app was closed.
        let moved = [of("w2", Some("two"), "/api/src", "api")];
        assert_eq!(found(&saved, &moved), Some("w2"));
    }

    #[test]
    fn of_several_in_the_folder_the_likest_wins_and_then_the_first() {
        let mut other_branch = of("w5", Some("two"), "/api", "api");
        other_branch.branch = Some("fix".into());
        let saved = of("w9", Some("one"), "/api", "api");
        let listed = [
            other_branch,
            of("w6", Some("two"), "/api", "api"),
            of("w7", Some("two"), "/api", "api"),
        ];
        assert_eq!(found(&saved, &listed), Some("w6"));
        // No folder known is nothing in common.
        let unknown = of("w9", Some("one"), "", "x");
        assert_eq!(found(&unknown, &[of("w1", Some("two"), "", "x")]), None);
    }

    #[test]
    fn texts_too_long_to_keep_are_left_out() {
        // Too long as it is, and in JSON.
        for (character, folder, text) in [("x", 4097, 1025), ("\u{1}", 1366, 342)] {
            let text = character.repeat(text);
            let mut workspace = of("w1", None, &character.repeat(folder), &text);
            workspace.branch = Some(text);
            let bounded = workspace.bounded().unwrap();
            assert_eq!(bounded.id, "w1");
            assert_eq!((bounded.folder, bounded.branch), (None, None));
            assert!(bounded.name.is_empty());
        }
    }

    #[test]
    fn a_folder_may_be_as_long_as_a_path_and_hold_a_line_break() {
        for folder in ["x".repeat(4096), "\"".repeat(4096), "/a\nb".into()] {
            let workspace = of("w1", None, &folder, "api");
            assert_eq!(workspace.clone().bounded(), Some(workspace));
        }
    }

    #[test]
    fn an_id_or_process_too_long_to_keep_is_no_workspace() {
        let most = "x".repeat(super::MAX_TEXT_BYTES);
        let longer = format!("{most}x");
        let workspace = of(&most, Some(&most), "/api", "api");
        assert_eq!(workspace.clone().bounded(), Some(workspace));
        assert_eq!(of(&longer, None, "/api", "api").bounded(), None);
        assert_eq!(of("w1", Some(&longer), "/api", "api").bounded(), None);
    }
}
