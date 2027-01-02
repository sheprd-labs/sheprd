//! Sheprd's skills on another machine: what a host gets, and the scripts
//! that look for them, write them, and take them off. The same rules as on
//! this computer apply ([`super::agent_roots`]): the shared `~/.agents` is always
//! used, and a skill of the same name without this app's marker is the
//! user's and is left alone.
use super::{
    AUTOMATIONS_NAME, MODS, MODS_NAME, NAME, NAMES, REVIEW_SERVICES, REVIEW_SERVICES_NAME, naming,
    supporting_files, text_naming,
};
use crate::remote_update::APP_CANDIDATES;

/// Starts a file in [`bundle`]; the rest of the line is its path.
const FILE: &str = "@@sheprd-skill-file ";
/// Ends [`bundle`], so a cut-off transfer installs nothing.
const END: &str = "@@sheprd-skills-end";

/// What [`install_script`] prints when it adds a skill rather than updates it.
pub(crate) const ADDED: &str = "added";

/// Prints each agent directory the host's skills go in, one per line.
// i18n: data
const ROOTS: &str = r#"skill_roots() {
    printf '%s\n' "$HOME/.agents"
    if [ -d "$HOME/.claude" ] || command -v claude >/dev/null 2>&1; then printf '%s\n' "$HOME/.claude"; fi
    for sign in config antigravity antigravity-cli; do
        if [ -d "$HOME/.gemini/$sign" ]; then printf '%s\n' "$HOME/.gemini/config"; break; fi
    done
}
"#;

/// The host's own Sheprd programs, which the skills name when it has them.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Programs {
    app: Option<String>,
    automate: Option<String>,
}

/// Prints where the host's own Sheprd programs are.
pub(crate) fn programs_script() -> String {
    format!(
        // i18n: data
        r#"find_first() {{
    key=$1; shift
    for program in "$@"; do
        found=$(command -v "$program" 2>/dev/null) || continue
        printf '%s\t%s\n' "$key" "$found"
        return 0
    done
}}
find_first app {APP_CANDIDATES}
find_first automate sheprd-automate herdr-automate "$HOME/.local/bin/sheprd-automate" /Applications/Sheprd.app/Contents/MacOS/sheprd-automate "$HOME/Applications/Sheprd.app/Contents/MacOS/sheprd-automate"
"#
    )
}

/// Reads [`programs_script`]'s answer. Only a plain absolute path is taken:
/// it becomes part of the commands agents run.
pub(crate) fn programs(report: &str) -> Programs {
    let mut programs = Programs::default();
    for line in report.lines() {
        let Some((key, path)) = line.split_once('\t') else {
            continue;
        };
        if !path.starts_with('/') || path.len() > 512 || path.chars().any(char::is_control) {
            continue;
        }
        match key {
            "app" => programs.app = Some(path.to_owned()),
            "automate" => programs.automate = Some(path.to_owned()),
            _ => {}
        }
    }
    programs
}

/// The skills `names` for a host, as [`install_script`] reads them: the
/// browser skill names `shim`, the others the host's own programs.
pub(crate) fn bundle(names: &[&str], shim: &str, programs: &Programs) -> String {
    let mut out = String::new();
    let mut push = |path: String, text: &str| {
        out.push_str(FILE);
        out.push_str(&path);
        out.push('\n');
        out.push_str(text);
        if !text.ends_with('\n') {
            out.push('\n');
        }
    };
    let app = programs.app.as_deref();
    for name in NAMES.into_iter().filter(|name| names.contains(name)) {
        let text = match name {
            NAME => text_naming(shim),
            AUTOMATIONS_NAME => super::automations_naming(app, programs.automate.as_deref()),
            MODS_NAME => naming(MODS, app),
            _ => naming(REVIEW_SERVICES, app),
        };
        push(format!("{name}/SKILL.md"), &text);
        for (relative, text) in supporting_files(name) {
            push(format!("{name}/{relative}"), text);
        }
    }
    out.push_str(END);
    out.push('\n');
    out
}

/// Writes a [`bundle`] of `names` from standard input into every agent
/// directory the host has, each file replaced whole. Prints [`ADDED`] for
/// each skill that was not there before.
pub(crate) fn install_script(names: &[&str]) -> String {
    let names: Vec<&str> = NAMES
        .into_iter()
        .filter(|name| names.contains(name))
        .collect();
    format!(
        // i18n: data
        r#"set -eu
{ROOTS}
stage=$(mktemp -d "${{TMPDIR:-/tmp}}/sheprd-skills.XXXXXX")
trap 'rm -rf "$stage"' EXIT
cd "$stage"
mkdir -p {folders}
awk 'index($0, "{FILE}") == 1 {{ if (out != "") close(out); out = substr($0, {skip}); next }}
$0 == "{END}" {{ ended = 1; exit }}
out != "" {{ print > out }}
END {{ exit !ended }}'
skill_roots | while IFS= read -r root; do
    for name in {names}; do
        dir="$root/skills/$name"
        file="$dir/SKILL.md"
        if [ -e "$file" ] || [ -L "$file" ]; then
            grep -q herdr-gpui-managed-skill "$file" 2>/dev/null || continue
        else
            echo {ADDED}
        fi
        find "$name" -type f | while IFS= read -r part; do
            to="$root/skills/$part"
            mkdir -p "${{to%/*}}"
            cp "$part" "$to.new.$$"
            mv -f "$to.new.$$" "$to"
        done
    done
done"#,
        folders = folders(&names).join(" "),
        names = names.join(" "),
        skip = FILE.len() + 1,
    )
}

/// Each folder the files of `names` sit in, under the skills folder.
fn folders(names: &[&str]) -> Vec<String> {
    let mut folders = Vec::new();
    for name in names {
        folders.push((*name).to_owned());
        for (relative, _) in supporting_files(name) {
            if let Some((folder, _)) = relative.rsplit_once('/') {
                let folder = format!("{name}/{folder}");
                if !folders.contains(&folder) {
                    folders.push(folder);
                }
            }
        }
    }
    folders
}

/// Prints `missing-skills` unless every skill, whoever wrote it, is in each
/// agent directory the host has.
pub(crate) fn survey_script() -> String {
    format!(
        // i18n: data
        r#"{ROOTS}
if ! ( skill_roots | while IFS= read -r root; do
    for name in {names}; do
        [ -f "$root/skills/$name/SKILL.md" ] || exit 1
    done
done ); then printf 'missing-skills\n'; fi
"#,
        names = NAMES.join(" "),
    )
}

/// Removes the skills this app wrote, and the folders that leaves empty,
/// keeping files the user wrote under the same names.
pub(crate) fn remove_script() -> String {
    let mut extra = String::new();
    for (relative, _) in supporting_files(REVIEW_SERVICES_NAME) {
        extra.push_str(&format!(" \"$dir/{relative}\""));
    }
    let subfolders = folders(&[REVIEW_SERVICES_NAME])
        .iter()
        .filter_map(|folder| folder.strip_prefix(&format!("{REVIEW_SERVICES_NAME}/")))
        .map(|folder| format!(" \"$dir/{folder}\""))
        .collect::<String>();
    format!(
        // i18n: data
        r#"for root in "$HOME/.claude" "$HOME/.agents" "$HOME/.gemini/config"; do
    for name in {names}; do
        dir="$root/skills/$name"
        if [ -f "$dir/SKILL.md" ] && grep -q herdr-gpui-managed-skill "$dir/SKILL.md"; then
            rm -f "$dir/SKILL.md"
            if [ "$name" = {REVIEW_SERVICES_NAME} ]; then
                rm -f{extra}
                rmdir{subfolders} 2>/dev/null || :
            fi
            rmdir "$dir" 2>/dev/null || :
        fi
    done
done"#,
        names = NAMES.join(" "),
    )
}
