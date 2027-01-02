//! The file of a video an agent linked in a chat on another computer. The
//! path in its message is only compared with what that computer's library
//! recorded for the conversation; it never names a file here.
use super::{
    Error,
    service::{self, Remote, Service},
};
use gpui::{App, BorrowAppContext as _, Task};
use sheprd_library::{Author, Filter, Item, Kind, Library, MAX_LIMIT};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};

/// A video as an agent's message links it.
#[derive(Clone, Debug)]
pub(crate) struct Sent {
    pub(crate) thread: String,
    pub(crate) entry: u64,
    pub(crate) path: String,
}

#[derive(Debug)]
pub(crate) enum Found {
    Here(PathBuf),
    /// On its computer still, and larger than was asked for.
    Large(u64),
    /// Not recorded, or its computer's library was not read since.
    Unknown,
}

/// Reads `sent` from its computer unless it is here or takes more than
/// `most` bytes. `None` without a library.
pub(crate) fn fetch(
    sent: Sent,
    most: u64,
    cancelled: Arc<AtomicBool>,
    cx: &App,
) -> Option<Task<Result<Found, Error>>> {
    let service = cx.try_global::<Service>()?;
    let (path, remotes) = (service.path().to_owned(), service.remotes());
    Some(
        cx.background_executor()
            .spawn(async move { read(&path, &remotes, &sent, most, &cancelled) }),
    )
}

/// The library's sequence: a video not found is looked for again once it
/// moves.
pub(crate) fn sequence(cx: &App) -> i64 {
    cx.try_global::<Service>()
        .map_or(0, |service| service.generation().0)
}

/// Reads the library of the machine at `route` at its next turn.
pub(crate) fn hasten(route: &str, cx: &mut App) {
    if cx.has_global::<Service>() {
        cx.update_global::<Service, _>(|service, _| service.hasten(route));
    }
}

pub(super) fn read(
    path: &Path,
    remotes: &[Remote],
    sent: &Sent,
    most: u64,
    cancelled: &AtomicBool,
) -> Result<Found, Error> {
    let Some(library) = Library::open_read_only(path)? else {
        return Ok(Found::Unknown);
    };
    let Some(item) = find(&library, sent)? else {
        return Ok(Found::Unknown);
    };
    if let Some(size) = item.size.filter(|size| *size > most)
        && library.file(item.id).is_err()
    {
        return Ok(Found::Large(size));
    }
    service::named(path, remotes, &item, cancelled).map(Found::Here)
}

/// The video `sent` names among its conversation's: the one its own message
/// sent, else the latest from that path.
fn find(library: &Library, sent: &Sent) -> Result<Option<Item>, Error> {
    let mut filter = Filter {
        author: Some(Author::Agent),
        kind: Some(Kind::Media),
        session: Some(sent.thread.clone()),
        ..Filter::default()
    };
    let mut latest = None;
    loop {
        let page = library.list(&filter, MAX_LIMIT)?;
        let more = page.len() == MAX_LIMIT;
        filter.before = page.last().map(|item| (item.at, item.id));
        for item in page {
            if !item.is_video() || !item.path.as_deref().is_some_and(|at| names(&sent.path, at)) {
                continue;
            }
            if item.source.entry == sent.entry {
                return Ok(Some(item));
            }
            latest.get_or_insert(item);
        }
        if !more {
            return Ok(latest);
        }
    }
}

/// Whether `written`, which may start at a home or working folder only its
/// own computer knows, can be the file recorded `at`.
pub(crate) fn names(written: &str, at: &str) -> bool {
    if written.starts_with('/') {
        return written == at;
    }
    let tail = written
        .strip_prefix("~/")
        .or_else(|| written.strip_prefix("./"))
        .unwrap_or(written);
    !tail.is_empty() && Path::new(at).ends_with(tail)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::{Found, Sent, names, read};
    use sheprd_library::{Author, Content, Host, Kind, Library, New, Source, mime_of};
    use std::{path::Path, sync::atomic::AtomicBool};

    fn sent(entry: u64, path: &Path) -> Sent {
        Sent {
            thread: "thread".into(),
            entry,
            path: path.to_str().unwrap().into(),
        }
    }

    #[test]
    fn a_written_path_matches_only_the_file_it_can_name() {
        let at = "/Users/me/work/target/clip.mp4"; // i18n: data
        for written in [
            at,
            "~/work/target/clip.mp4",
            "target/clip.mp4",
            "./clip.mp4",
        ] {
            assert!(names(written, at), "{written}");
        }
        for written in ["/clip.mp4", "lip.mp4", "", "./", "other/clip.mp4"] {
            assert!(!names(written, at), "{written}");
        }
    }

    #[test]
    fn a_video_is_found_by_its_conversation_and_path() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library").join("library.sqlite3");
        let mut library = Library::open(&path).unwrap();
        let host = Host {
            id: "studio".into(),
            label: "studio".into(),
        };
        let mut clip = |name: &str, entry: u64, bytes: &[u8]| {
            let file = dir.path().join(name);
            std::fs::write(&file, bytes).unwrap();
            let new = New {
                kind: Kind::Media,
                author: Author::Agent,
                at: i64::try_from(entry).unwrap(),
                title: None,
                detail: None,
                url: None,
                name: Some(name.into()),
                mime: Some(mime_of(&file).into()),
                content: Content::File(file.clone()),
                source: Source {
                    entry,
                    session: "thread".into(),
                    ..Source::default()
                },
            };
            library.record(&host, new).unwrap();
            file
        };
        let first = clip("clip.mp4", 1, b"first");
        clip("clip.mp4", 2, b"second");
        let picture = clip("still.png", 3, b"a picture");
        let calm = AtomicBool::new(false);
        let found = |sent: &Sent| read(&path, &[], sent, u64::MAX, &calm).unwrap();
        for (entry, bytes) in [(1, &b"first"[..]), (2, b"second"), (9, b"second")] {
            let Found::Here(file) = found(&sent(entry, &first)) else {
                panic!("entry {entry} was not found");
            };
            assert_eq!(std::fs::read(&file).unwrap(), bytes);
            assert_eq!(file.extension().unwrap(), "mp4");
        }
        let other = Sent {
            thread: "another".into(),
            ..sent(1, &first)
        };
        for unknown in [
            &other,
            &sent(1, Path::new("/etc/passwd")),
            &sent(3, &picture),
        ] {
            assert!(matches!(found(unknown), Found::Unknown), "{unknown:?}");
        }
    }
}
