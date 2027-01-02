use super::*;

fn var<'a>(set: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
    |name| {
        set.iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.into())
    }
}

#[test]
fn the_home_folder_is_the_profile_only_on_windows_without_a_home() {
    let profile = ("USERPROFILE", "/users/me");
    for (set, windows, expected) in [
        (&[("HOME", "/home/me"), profile][..], true, Some("/home/me")),
        (&[profile], true, Some("/users/me")),
        (&[("HOME", ""), profile], true, Some("/users/me")),
        (&[profile], false, None),
        (&[("HOME", ""), profile], false, None),
        (&[("HOME", ""), ("USERPROFILE", "")], true, None),
    ] {
        assert_eq!(
            home(&var(set), windows),
            expected.map(PathBuf::from),
            "{set:?}, windows: {windows}"
        );
    }
}

#[cfg(unix)]
#[test]
fn an_absolute_xdg_variable_comes_before_the_home_folder() {
    let home = [("HOME", "/home/me")];
    let xdg = [
        ("HOME", "/home/me"),
        ("XDG_CACHE_HOME", "/xdg/cache"),
        ("XDG_CONFIG_HOME", "/xdg/config"),
        ("XDG_STATE_HOME", "/xdg/state"),
    ];
    // Moonframe ignores these, as the specification says to.
    let relative = [
        ("HOME", "/home/me"),
        ("XDG_CACHE_HOME", "cache"),
        ("XDG_CONFIG_HOME", ""),
        ("XDG_STATE_HOME", "state"),
    ];
    for (folder, at_home, at_xdg) in [
        (Folder::Cache, "/home/me/.cache/sheprd", "/xdg/cache/sheprd"),
        (
            Folder::Config,
            "/home/me/.config/sheprd",
            "/xdg/config/sheprd",
        ),
        (
            Folder::State,
            "/home/me/.local/state/sheprd",
            "/xdg/state/sheprd",
        ),
    ] {
        assert_eq!(folder.find(var(&home)), Some(at_home.into()));
        assert_eq!(folder.find(var(&relative)), Some(at_home.into()));
        assert_eq!(folder.find(var(&xdg)), Some(at_xdg.into()));
        assert_eq!(folder.find(var(&[])), None);
    }
}

#[cfg(windows)]
#[test]
fn a_windows_launch_finds_the_persons_copies_in_their_profile() {
    assert_eq!(
        Folder::Config.find(var(&[("USERPROFILE", r"C:\Users\me")])),
        Some(r"C:\Users\me\.config\sheprd".into())
    );
}
