use super::*;
use crate::config::{Problem, Quotes, Trouble};

fn problems(text: &str) -> Vec<Problem> {
    Config::problems_over(text, Path::new("/absent/herdr.toml"))
}

/// `text` with every offered fix made.
fn fixed(text: &str, problems: &[Problem]) -> String {
    let mut text = text.to_owned();
    for fix in problems.iter().rev().filter_map(|found| found.fix.as_ref()) {
        text.replace_range(fix.range.clone(), &fix.text);
    }
    text
}

#[test]
fn a_file_that_loads_has_no_problems() {
    for text in [
        "",
        "# Mine\n",
        "theme = \"Nord\"\n\n[terminal]\nsize = 16\n",
    ] {
        assert!(problems(text).is_empty(), "{text}: {:?}", problems(text));
    }
}

#[test]
fn broken_toml_is_reported_on_its_line() {
    let text = "theme = \"Nord\"\n[terminal\nsize = 16\n";
    let found = problems(text);
    assert_eq!(found.len(), 1);
    assert!(matches!(found[0].trouble, Trouble::Syntax(_)));
    assert!(found[0].is_error());
    assert_eq!(found[0].line(text), 1);
}

#[test]
fn a_quoted_number_offers_the_number() {
    let text = "theme = \"Nord\"\n\n[terminal]\nsize = \"16\"\n";
    let found = problems(text);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        matches!(found[0].trouble, Trouble::Quotes(Quotes::AroundNumber)),
        "{found:?}"
    );
    assert_eq!(found[0].line(text), 3);
    let fixed = fixed(text, &found);
    assert!(fixed.contains("size = 16\n"), "{fixed}");
    assert!(problems(&fixed).is_empty());
}

#[test]
fn several_settings_at_fault_are_all_found() {
    let text = "theme = 3\n[terminal]\nsize = \"16\"\nfontt = \"x\"\n[sidebar]\nsize = \"big\"\n";
    let found = problems(text);
    let lines: Vec<_> = found.iter().map(|found| found.line(text)).collect();
    assert_eq!(lines, [0, 2, 3, 5], "{found:?}");
    assert!(matches!(found[0].trouble, Trouble::Quotes(Quotes::Missing)));
    assert!(matches!(found[2].trouble, Trouble::Unknown { .. }));
    // No number is meant by "big", so nothing is offered for it.
    assert!(matches!(found[3].trouble, Trouble::Refused(_)));
    assert!(found[3].fix.is_none());
}

#[test]
fn a_misspelled_setting_names_the_one_meant() {
    let text = "[chat]\nlink_preview = false\n";
    let found = problems(text);
    assert_eq!(found.len(), 1, "{found:?}");
    // `[chat]` refuses names it does not know, and the whole file with them.
    assert!(found[0].is_error());
    match &found[0].trouble {
        Trouble::Unknown { key, meant, .. } => {
            assert_eq!(key, "chat.link_preview");
            assert_eq!(meant.as_deref(), Some("link_previews"));
        }
        other => panic!("{other:?}"),
    }
    assert!(problems(&fixed(text, &found)).is_empty());

    // Taken already, so renaming would set it twice.
    let both = "[chat]\nlink_previews = true\nlink_preview = false\n";
    assert!(problems(both)[0].fix.is_none());
    // Other places ignore them.
    let ignored = problems("[terminal]\nfamly = \"Menlo\"\n");
    assert!(!ignored[0].is_error(), "{ignored:?}");
    assert!(ignored[0].fix.is_some(), "{ignored:?}");
    let nothing_like_it = problems("zzzzqqqq = 1\n");
    assert!(nothing_like_it[0].fix.is_none());
}

#[test]
fn values_out_of_range_point_at_their_setting() {
    let text = "[terminal]\nfamily = \"Menlo\"\nsize = 100000\n";
    let found = problems(text);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(matches!(found[0].trouble, Trouble::Refused(_)));
    assert_eq!(found[0].line(text), 2);
}

#[test]
fn two_settings_refused_alike_are_told_apart() {
    let text = "[terminal]\nsize = 1000\n\n[sidebar]\nsize = \"big\"\n\n[tabs]\nsize = \"huge\"\n";
    let found = problems(text);
    let lines: Vec<_> = found.iter().map(|found| found.line(text)).collect();
    assert_eq!(lines, [1, 4, 7], "{found:?}");
}

#[test]
fn the_whole_file_is_replaced_only_when_it_loads_and_nobody_changed_it() -> anyhow::Result<()> {
    let temp = TempDirectory::new()?;
    let local = temp.0.join("config-gpui.local.toml");
    let daemon = temp.0.join("absent.toml");
    fs::write(&local, "theme = \"Nord\"\n")?;
    let replace = |text, over| Config::replace_overrides_at(&local, &daemon, text, over);

    assert!(replace("theme = 3\n", "theme = \"Nord\"\n").is_err());
    assert!(matches!(
        replace("theme = \"Dracula\"\n", "theme = \"Gruvbox\"\n"),
        Err(crate::Error::Settings(Error::ChangedElsewhere))
    ));
    assert_eq!(fs::read_to_string(&local)?, "theme = \"Nord\"\n");

    // A name nobody knows is only a warning.
    let text = "# Mine\ntheme = \"Dracula\"\nzzzz = 1\n";
    replace(text, "theme = \"Nord\"\n")?;
    assert_eq!(fs::read_to_string(&local)?, text);
    Ok(())
}

#[test]
fn a_setting_is_taken_out_with_its_empty_section() {
    let text = "theme = \"Nord\"\n\n[terminal]\nsize = 16\n";
    let without = Config::text_without(text, "terminal.size").unwrap_or_default();
    assert!(!without.contains("terminal"), "{without}");
    assert!(without.contains("theme = \"Nord\""), "{without}");
    assert_eq!(Config::text_without(text, "terminal.family"), None);
    assert_eq!(Config::text_without("[broken", "terminal.size"), None);
}

#[test]
fn problems_in_a_list_are_each_found_in_their_own_entry() {
    let text = r#"[[chat.mirrors]]
pane = "1"
endpoint = "0123456789abcdef0123456789abcdef"
hosst = "x"

[[chat.mirrors]]
pane = "2"

[[chat.mirrors]]
pane = 3
endpoint = "0123456789abcdef0123456789abcdef"

[[chat.mirrors]]
pane = "4"
endpoint = "0123456789abcdef0123456789abcdef"
"#;
    let found = problems(text);
    let lines: Vec<_> = found.iter().map(|found| found.line(text)).collect();
    // The second lacks its endpoint, so the whole entry is at fault.
    assert_eq!(lines, [3, 5, 9], "{found:?}");
    match &found[0].trouble {
        Trouble::Unknown { key, meant, .. } => {
            assert_eq!(key, "chat.mirrors.0.hosst");
            assert_eq!(meant.as_deref(), Some("host"));
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(found[1].trouble, Trouble::Refused(_)));
    assert!(matches!(found[2].trouble, Trouble::Quotes(Quotes::Missing)));
    let fixed = fixed(text, &found);
    assert!(fixed.contains("\nhost = \"x\"\n"), "{fixed}");
    assert!(fixed.contains("\npane = \"3\"\n"), "{fixed}");
}
