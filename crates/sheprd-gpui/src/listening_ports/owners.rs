//! Which pane or terminal started each listening process, read from the
//! processes' own environment in one step for all of them.
//!
//! A server started in a Herdr pane inherits `HERDR_WORKSPACE_ID` (and a
//! herdr-core terminal's `HC_TERMINAL_ID`), so its environment names its
//! workspace exactly. Reading it per process used to take a dozen short
//! programs each (`tr`, `sed`, `head`, ...), some hundreds per scan on a
//! busy host; this step starts two or three whatever the count: one `grep`
//! over every listener's `/proc/<pid>/environ` and `cmdline` on Linux, or
//! one `ps -E` and one `ps` on macOS. Recent macOS shows no environments
//! through `ps -E`, so there a remote Mac's listeners name no workspace, as
//! with the per-process script before. This machine's listeners are read
//! inside this process instead (`local`), where macOS still gives a
//! process's own user its environment.

use super::native::Process;
use std::{collections::HashMap, fmt::Write as _};

/// The variables that name a listener's pane or terminal.
// i18n: data
pub(super) const VARIABLES: [&str; 5] = [
    "HERDR_WORKSPACE_ID",
    "HERDR_SOCKET_PATH",
    "HC_TERMINAL_ID",
    "HC_TERMINAL_SOCKET",
    "SHEPRD_TERMINAL_ID",
];

/// Separates `ps -E`'s environments from `ps`'s command lines on macOS.
// i18n: data
const ARGS_MARK: &str = "-- args";

/// The step reading `pids`' variables and, with `args`, their command
/// lines; None without pids. Linux has `/proc`: `grep -z` prints each
/// wanted variable and each argument as its own `/proc/<pid>/<file>:...`
/// record. Elsewhere `ps -E` prints each command with its environment, and
/// `ps` the command alone after [`ARGS_MARK`]. A process that exited, or is
/// another user's, prints nothing.
pub(super) fn command(pids: &[u32], args: bool) -> Option<String> {
    if pids.is_empty() {
        return None;
    }
    let files = |file: &str| {
        pids.iter().fold(String::new(), |mut out, pid| {
            let _ = write!(out, " /proc/{pid}/{file}");
            out
        })
    };
    let list = pids
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let pattern = VARIABLES.join("|");
    let linux_args = if args {
        format!("\n    grep -a -z -H ''{} 2>/dev/null", files("cmdline"))
    } else {
        String::new()
    };
    let macos_args = if args {
        format!(
            "\n    printf '%s\\n' '{ARGS_MARK}'\n    ps -ww -o pid=,args= -p {list} 2>/dev/null"
        )
    } else {
        String::new()
    };
    Some(format!(
        "if [ -r /proc/self/environ ]; then\n    \
         {{ grep -a -z -H -E '^({pattern})='{} 2>/dev/null{linux_args}; }} | tr '\\0\\n' '\\n '\n\
         else\n    \
         ps -E -ww -o pid=,command= -p {list} 2>/dev/null{macos_args}\n\
         fi\n\
         true",
        files("environ"),
    ))
}

/// What [`command`] printed: each process's wanted variables and its
/// arguments, by pid.
pub(super) fn parse(text: &str) -> HashMap<u32, Process> {
    let mut processes: HashMap<u32, Process> = HashMap::new();
    let mut in_args = false;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("/proc/") {
            let Some((pid, rest)) = rest.split_once('/') else {
                continue;
            };
            let (Ok(pid), Some((file, record))) = (pid.parse::<u32>(), rest.split_once(':')) else {
                continue;
            };
            let process = processes.entry(pid).or_default();
            match file {
                "environ" if wanted(record) => process.environment.push(record.to_owned()),
                "cmdline" => process.args.push(record.to_owned()),
                _ => {}
            }
            continue;
        }
        if line == ARGS_MARK {
            in_args = true;
            continue;
        }
        let mut words = line.split_whitespace();
        let Some(Ok(pid)) = words.next().map(str::parse::<u32>) else {
            continue;
        };
        let process = processes.entry(pid).or_default();
        if in_args {
            process.args = words.map(str::to_owned).collect();
        } else {
            // `ps -E` prints the environment after the command, each entry
            // a word of its own; only the wanted names are kept.
            process
                .environment
                .extend(words.filter(|word| wanted(word)).map(str::to_owned));
        }
    }
    processes
}

/// Whether `entry` sets one of [`VARIABLES`].
fn wanted(entry: &str) -> bool {
    entry
        .split_once('=')
        .is_some_and(|(name, _)| VARIABLES.contains(&name))
}
