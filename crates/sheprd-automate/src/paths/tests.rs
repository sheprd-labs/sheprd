use super::*;
use std::collections::HashMap;

fn from(vars: &[(&str, &str)]) -> Paths {
    let vars = vars
        .iter()
        .map(|(name, value)| ((*name).to_owned(), PathBuf::from(value)))
        .collect::<HashMap<_, _>>();
    Paths::from_vars(|name| vars.get(name).cloned()).unwrap()
}

#[test]
fn the_service_directories_win_over_everything_else() {
    let paths = from(&[
        ("HOME", "/home/me"),
        ("HERDR_AUTOMATE_HOME", "/elsewhere"),
        (STATE_DIR, "/state/herdr-automate"),
        (CONFIG_DIR, "/config/herdr-automate"),
    ]);
    assert_eq!(paths.state, PathBuf::from("/state/herdr-automate"));
    assert_eq!(paths.config, PathBuf::from("/config/herdr-automate"));
    // Both are needed; one alone is ignored.
    let paths = from(&[("HERDR_AUTOMATE_HOME", "/elsewhere"), (STATE_DIR, "/state")]);
    assert_eq!(paths, Paths::under(Path::new("/elsewhere")));
}

#[test]
fn strips_windows_verbatim_drive_and_unc_prefixes() {
    assert_eq!(
        strip_windows_verbatim_prefix(
            r"\\?\C:\Users\dev\AppData\Roaming\herdr-automate\automations\example.luau"
        ),
        r"C:\Users\dev\AppData\Roaming\herdr-automate\automations\example.luau"
    );
    assert_eq!(
        strip_windows_verbatim_prefix(r"\\?\d:\repo\.herdr\automations\example.luau"),
        r"d:\repo\.herdr\automations\example.luau"
    );
    assert_eq!(
        strip_windows_verbatim_prefix(r"\\?\UNC\server\share\automations\example.luau"),
        r"\\server\share\automations\example.luau"
    );
    for unchanged in [
        r"\\?\GLOBALROOT\Device\HarddiskVolume1\example.luau",
        r"\\?\Volume{00000000-0000-0000-0000-000000000000}\example.luau",
        r"\\?\C:\work\repo \example.luau",
        r"\\?\C:\work\repo.\example.luau",
        r"\\?\C:\work\example.luau ",
        r"\\?\UNC\server\share \example.luau",
        r"\\?\UNC\server\share\dir.\example.luau",
        r"\\?\C:",
        r"\\?\UNC\",
        r"\\?\UNC\server",
        r"\\?\UNC\server\",
        r"\\?\UNC\\share",
        r"\\?\UNC\server\\share",
        r"C:\Users\dev\example.luau",
        r"\\server\share\example.luau",
        "/tmp/example.luau",
        "",
    ] {
        assert_eq!(
            strip_windows_verbatim_prefix(unchanged),
            unchanged,
            "{unchanged}"
        );
    }
    let long = format!(r"\\?\C:\{}\example.luau", "a".repeat(260));
    assert_eq!(strip_windows_verbatim_prefix(&long), long.as_str());
    let long_unc = format!(r"\\?\UNC\server\share\{}\example.luau", "a".repeat(260));
    assert_eq!(strip_windows_verbatim_prefix(&long_unc), long_unc.as_str());
}
