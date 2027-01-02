use crate::config::{Outline, Part};

fn parts(text: &str) -> Vec<(&str, Part)> {
    Outline::of(text)
        .parts
        .into_iter()
        .map(|(range, part)| (&text[range], part))
        .collect()
}

#[test]
fn every_part_of_a_file_is_told() {
    assert_eq!(
        parts("# Mine\ntheme = \"No#rd\" # kept\n[terminal]\nsize = 16\n"),
        [
            ("# Mine", Part::Comment),
            ("theme", Part::Name),
            ("\"No#rd\"", Part::Text),
            ("# kept", Part::Comment),
            ("[terminal]", Part::Section),
            ("size", Part::Name),
            ("16", Part::Literal),
        ]
    );
    assert_eq!(
        parts("a = [\n  \"x\", # one\n  { b = true },\n]\nc = '''\n# not a comment\n'''\n"),
        [
            ("a", Part::Name),
            ("\"x\"", Part::Text),
            ("# one", Part::Comment),
            ("b", Part::Name),
            ("true", Part::Literal),
            ("c", Part::Name),
            ("'''\n# not a comment\n'''", Part::Text),
        ]
    );
}

#[test]
fn credentials_are_told_wherever_they_are() {
    for text in [
        "api_token = \"hunter2\"",
        "[chat.env]\nANYTHING = \"hunter2\"",
        "[chat]\nenv = { ANYTHING = \"hunter2\" }",
        "chat.env.ANYTHING = \"hunter2\"",
        "[code]\nurl = \"hunter2\"",
        "[[servers]]\npassword = 'hunter2'",
        // Tables in tables.
        "chat = { env = { ANYTHING = \"hunter2\" } }",
        "chat = { a = { b = 1 }, env = { X = 1, ANYTHING = \"hunter2\" } }",
        "chat = { env . ANYTHING = \"hunter2\" }",
        "chat = { env.\"ANY THING\" = \"hunter2\" }",
        "chat = { \"env\" = {\n  ANYTHING = \"hunter2\",\n} }",
        "servers = [{ password = { value = \"hunter2\" } }]",
        "[servers.password]\nvalue = [\"hunter2\"]",
        // Names spelt with escapes.
        "\"\\u0070assword\" = \"hunter2\"",
        "[\"\\u0063hat\".env]\nANYTHING = \"hunter2\"",
        "chat = { \"\\u0065nv\" = { ANYTHING = \"hunter2\" } }",
        // Words that are no name do not hide the one after them.
        "chat = { x x, env = { ANYTHING = \"hunter2\" } }",
        // Still being typed.
        "chat = { env = { ANYTHING = \"hunter2",
        "api_token = \"hunter2",
    ] {
        let found = parts(text);
        let secret = found.iter().find(|(part, _)| part.contains("hunter2"));
        assert_eq!(secret.map(|(_, kind)| *kind), Some(Part::Secret), "{text}");
    }
    assert_eq!(parts("show_token = true")[1].1, Part::Literal);
    // What comes after a credential's table is not in it.
    let after = parts("chat = { env = { A = \"b\" }, font = \"Menlo\" }");
    assert_eq!(after.last(), Some(&("\"Menlo\"", Part::Text)));
}

#[test]
fn the_setting_at_the_caret_has_its_section() {
    let text = "theme = \"Nord\"\n\n[terminal]\nsize = 16 # big\n\"family\" = \"Menlo\"\n";
    let outline = Outline::of(text);
    let at = |needle| outline.setting_at(text.find(needle).unwrap_or(text.len()));
    assert_eq!(at("Nord"), Some("theme"));
    assert_eq!(at("16"), Some("terminal.size"));
    assert_eq!(at("Menlo"), Some("terminal.family"));
    assert_eq!(at("[terminal]"), None);
}

#[test]
fn a_name_with_a_dot_is_one_name_to_take_out() {
    let text = "[chat.env]\n\"A.B\" = \"x\"\nA = { B = \"y\" }\n\n[\"c.d\"]\ne = 1\n";
    let outline = Outline::of(text);
    let without = |needle| {
        let key = outline.setting_at(text.find(needle).unwrap_or(text.len()));
        (
            key,
            key.and_then(|key| crate::config::Config::text_without(text, key))
                .unwrap_or_default(),
        )
    };
    let (key, left) = without("\"x\"");
    assert_eq!(key, Some("chat.env.\"A.B\""));
    assert!(!left.contains("A.B") && left.contains("\"y\""), "{left}");
    let (key, left) = without("= 1");
    assert_eq!(key, Some("\"c.d\".e"));
    assert!(!left.contains("e = 1") && left.contains("A.B"), "{left}");
}

#[test]
fn a_broken_file_is_read_to_its_end() {
    for text in [
        "[",
        "=",
        "a =",
        "a = [",
        "\"",
        "'''",
        "a = \"\\",
        "é = \"é",
        "]",
        "{}",
        "a = é # ü",
        "a.=.b",
        "\r\n\r",
        "a = ]]\nb = 1",
        "a = { b",
        "a = { b = ",
        "a = { = é, \"é = { [ }",
        "a = { é . = ] }",
    ] {
        for (range, _) in Outline::of(text).parts {
            assert!(text.get(range).is_some(), "{text:?}");
        }
    }
}

#[test]
fn a_long_unfinished_line_is_read_once() {
    // Searching the rest again for every word, or copying the whole path for
    // every table, would take the square of the length.
    let words = format!("chat = {{ {}", "x ".repeat(128 * 1024));
    assert_eq!(parts(&words).len(), 1 + 128 * 1024);
    let nested = format!("chat = {}\"hunter2\"", "{ env = ".repeat(32 * 1024));
    assert_eq!(parts(&nested).last(), Some(&("\"hunter2\"", Part::Secret)));
}
