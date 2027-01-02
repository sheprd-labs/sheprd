use super::*;

#[test]
fn strips_windows_verbatim_drive_and_unc_prefixes() {
    assert_eq!(
        strip_windows_verbatim_prefix(
            r"\\?\C:\Users\runneradmin\AppData\Local\Temp\.tmp123\main\.git"
        ),
        r"C:\Users\runneradmin\AppData\Local\Temp\.tmp123\main\.git"
    );
    assert_eq!(
        strip_windows_verbatim_prefix(r"\\?\d:\repo\.git"),
        r"d:\repo\.git"
    );
    assert_eq!(strip_windows_verbatim_prefix(r"\\?\C:\"), r"C:\");
    assert_eq!(
        strip_windows_verbatim_prefix(r"\\?\UNC\server\share"),
        r"\\server\share"
    );
    assert_eq!(
        strip_windows_verbatim_prefix(r"\\?\UNC\server\share\repo\.git"),
        r"\\server\share\repo\.git"
    );

    for unchanged in [
        r"\\?\GLOBALROOT\Device\HarddiskVolume1\repo\.git",
        r"\\?\Volume{00000000-0000-0000-0000-000000000000}\repo\.git",
        r"\\?\C:",
        r"\\?\UNC\",
        r"\\?\UNC\server",
        r"\\?\UNC\server\",
        r"\\?\UNC\\share",
        r"\\?\UNC\server\\repo",
        r"C:\Users\dev\repo\.git",
        r"\\server\share\repo\.git",
        "/tmp/repo/.git",
        "",
    ] {
        assert_eq!(
            strip_windows_verbatim_prefix(unchanged),
            unchanged,
            "{unchanged}"
        );
    }
}

#[test]
fn only_windows_rewrites_verbatim_worktree_arguments() {
    let input = r"\\?\C:\Users\me\worktrees\repo\chat-fork-1";
    let expected = if cfg!(windows) {
        r"C:\Users\me\worktrees\repo\chat-fork-1"
    } else {
        input
    };
    assert_eq!(path_argument(input), expected);
}
