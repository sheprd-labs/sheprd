use super::{files::entries, *};
use crate::chat::view::{split_name, within};
use core::prelude::v1::test;

fn query(text: &str) -> Option<String> {
    mention_at(text, text.len()).map(|mention| mention.query)
}

fn listing(names: &[&str]) -> Vec<u8> {
    names
        .iter()
        .flat_map(|name| [name.as_bytes(), b"\0"].concat())
        .collect()
}

#[test]
fn an_at_sign_starts_a_mention_only_at_the_start_of_a_word() {
    assert_eq!(query("@"), Some(String::new()));
    assert_eq!(query("fix @src/ma"), Some("src/ma".into()));
    assert_eq!(query("one\n@b"), Some("b".into()));
    assert_eq!(query("(@b"), Some("b".into()));
    assert_eq!(query("看@b"), Some("b".into()));
    assert_eq!(query("@img/icon@2x"), Some("img/icon@2x".into()));
    for text in [
        "",
        "me@example.com",
        "`@derive",
        "@done ",
        "a.b@c",
        "no mention",
    ] {
        assert_eq!(query(text), None, "{text}");
    }
    assert_eq!(query(&format!("@{}", "a".repeat(MAX_QUERY + 1))), None);
}

#[test]
fn a_mention_needs_the_caret_at_its_end() {
    assert_eq!(mention_at("@src/main", 4), None);
    let mention = mention_at("see @ma) now", 7).unwrap();
    assert_eq!((mention.at, mention.query.as_str()), (4..7, "ma"));
    assert_eq!(mention_at("看@b", 1), None, "inside a character");
}

#[test]
fn completing_keeps_the_rest_of_the_draft() {
    let complete = |text: &str, at, path, into| {
        completed(text, &mention_at(text, at).unwrap(), path, into).unwrap()
    };
    assert_eq!(
        complete("see @ma", 7, "src/main.rs", false),
        ("see @src/main.rs ".into(), 17)
    );
    // The space already there is not doubled.
    assert_eq!(
        complete("see @ma now", 7, "a.rs", false),
        ("see @a.rs now".into(), 9)
    );
    assert_eq!(
        complete("@my", 3, "my file.md", false),
        ("@\"my file.md\" ".into(), 14)
    );
    assert_eq!(complete("@s", 2, "src/", true), ("@src/".into(), 5));
    assert_eq!(complete("@s", 2, "src/", false), ("@src/ ".into(), 6));
    // A quoted folder cannot stay open: a space ends the word.
    assert_eq!(
        complete("@m", 2, "my dir/", true),
        ("@\"my dir/\" ".into(), 11)
    );
}

#[test]
fn a_listing_names_files_and_their_folders_top_first() {
    let found = entries(&listing(&[
        "src/a/b.rs",
        "Cargo.toml",
        "src/lib.rs",
        "Cargo.toml",
    ]));
    assert_eq!(
        found,
        ["Cargo.toml", "src/", "src/a/", "src/lib.rs", "src/a/b.rs"]
    );
}

#[test]
fn a_listing_leaves_out_unsafe_and_cut_names() {
    let mut bytes = listing(&[
        "ok.rs",
        "../up.rs",
        "/etc/passwd",
        "line\nbreak",
        "a\u{202e}b",
    ]);
    bytes.extend(b"\xff\xfe\0cut-sho");
    assert_eq!(entries(&bytes), ["ok.rs"]);
    assert!(entries(b"").is_empty());
}

#[test]
fn escape_closes_one_mention_and_not_the_next() {
    let mut mentions = Mentions::default();
    assert!(mentions.typed(mention_at("@a", 2)));
    mentions.dismiss();
    assert!(!mentions.typed(mention_at("@ab", 3)));
    assert!(mentions.open.is_none());
    mentions.typed(mention_at("@ab ", 4));
    assert!(mentions.typed(mention_at("@ab @c", 6)));
}

#[test]
fn another_folder_is_read_at_once_and_a_known_one_when_it_ages() {
    let now = Instant::now();
    let folder = |path: &str| Folder {
        route: Route::Local,
        path: path.into(),
    };
    let mut mentions = Mentions::default();
    assert!(mentions.due(&folder("/a"), true, now));
    mentions.read = Some(now);
    assert!(!mentions.due(&folder("/a"), true, now), "already reading");
    mentions.listing = Listing::Ready(Arc::default());
    assert!(!mentions.due(&folder("/a"), true, now));
    assert!(mentions.due(&folder("/a"), true, now + FRESH));
    assert!(
        !mentions.due(&folder("/a"), false, now + FRESH),
        "not while typing"
    );
    let stop = mentions.cancelled.clone();
    assert!(mentions.due(&folder("/b"), false, now));
    assert!(stop.load(Ordering::Acquire));
    assert!(matches!(mentions.listing, Listing::Reading));
}

#[test]
fn highlights_split_between_the_name_and_its_folder() {
    assert_eq!(split_name("src/a/b.rs"), ("b.rs", "src/a/"));
    assert_eq!(split_name("src/a/"), ("a/", "src/"));
    assert_eq!(split_name("b.rs"), ("b.rs", ""));
    assert_eq!(within(&[2..8, 9..10], 0..6), vec![2..6]);
    assert_eq!(within(&[2..8, 9..10], 6..10), vec![0..2, 3..4]);
}

#[cfg(unix)]
#[test]
fn a_remote_listing_runs_in_the_chats_folder_and_fails_outside_a_checkout() {
    let root = tempfile::tempdir().unwrap();
    let run = |folder: &std::path::Path| {
        std::process::Command::new("/bin/sh")
            .args(["-c", &files::script(folder.to_str().unwrap())])
            .env("GIT_CEILING_DIRECTORIES", root.path().parent().unwrap())
            .output()
            .unwrap()
    };
    // A quote in the folder's name stays part of it.
    let inner = root.path().join("it's here");
    std::fs::create_dir_all(inner.join("src")).unwrap();
    assert!(!run(&inner).status.success());
    let git = std::process::Command::new("git")
        .args(["init", "-q"])
        .arg(root.path())
        .status()
        .unwrap();
    assert!(git.success());
    std::fs::write(root.path().join("outside"), "").unwrap();
    std::fs::write(inner.join(".gitignore"), "*.log").unwrap();
    std::fs::write(inner.join("src/a b.rs"), "").unwrap();
    std::fs::write(inner.join("x.log"), "").unwrap();
    let output = run(&inner);
    assert!(output.status.success());
    assert_eq!(
        entries(&output.stdout),
        [".gitignore", "src/", "src/a b.rs"]
    );
}
