//! Finding files by name and searching their content, honouring
//! `.gitignore` the way ripgrep does.

use std::{fs, io::Read, path::PathBuf};

use ignore::{WalkBuilder, overrides::OverrideBuilder};
use regex::RegexBuilder;
use serde_json::Value;

use super::{OUTPUT_LIMIT, Outcome, Workspace, path_of};

const MAX_FILES: usize = 500;
const MAX_MATCHES: usize = 200;
const MAX_SEARCHED: u64 = 4 * 1024 * 1024;
const MATCH_WIDTH: usize = 300;

pub(super) fn find(workspace: &Workspace, args: &Value) -> Outcome {
    let Some(pattern) = args.get("pattern").and_then(Value::as_str) else {
        return Outcome::failed("pattern is required.");
    };
    let walker = match walk(workspace, args, Some(pattern)) {
        Ok(walker) => walker,
        Err(outcome) => return outcome,
    };
    let mut found: Vec<String> = Vec::new();
    let mut more = false;
    for entry in walker.flatten() {
        if !entry.file_type().is_some_and(|kind| kind.is_file()) {
            continue;
        }
        if found.len() == MAX_FILES {
            more = true;
            break;
        }
        found.push(workspace.display(entry.path()));
    }
    found.sort();
    if found.is_empty() {
        return Outcome::ok("No files match.");
    }
    let mut output = found.join("\n");
    if more {
        output.push_str(&format!(
            "\n[stopped at {MAX_FILES} files; narrow the pattern]"
        ));
    }
    Outcome::ok(output)
}

pub(super) fn grep(workspace: &Workspace, args: &Value) -> Outcome {
    let Some(pattern) = args.get("pattern").and_then(Value::as_str) else {
        return Outcome::failed("pattern is required.");
    };
    let ignore_case = args
        .get("ignore_case")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let regex = match RegexBuilder::new(pattern)
        .case_insensitive(ignore_case)
        .size_limit(1 << 20)
        .build()
    {
        Ok(regex) => regex,
        Err(error) => return Outcome::failed(format!("Not a valid pattern: {error}")),
    };
    let glob = args.get("glob").and_then(Value::as_str);
    let walker = match walk(workspace, args, glob) {
        Ok(walker) => walker,
        Err(outcome) => return outcome,
    };
    let mut output = String::new();
    let mut matches = 0;
    'files: for entry in walker.flatten() {
        if !entry.file_type().is_some_and(|kind| kind.is_file()) {
            continue;
        }
        let Some(text) = text(entry.path().to_path_buf()) else {
            continue;
        };
        let shown = workspace.display(entry.path());
        for (index, line) in text.lines().enumerate() {
            if !regex.is_match(line) {
                continue;
            }
            if matches == MAX_MATCHES || output.len() > OUTPUT_LIMIT {
                output.push_str("[stopped early; narrow the pattern or path]\n");
                break 'files;
            }
            let line = match line.char_indices().nth(MATCH_WIDTH) {
                Some((end, _)) => format!("{}…", &line[..end]),
                None => line.to_owned(),
            };
            output.push_str(&format!("{shown}:{}: {}\n", index + 1, line.trim_end()));
            matches += 1;
        }
    }
    if output.is_empty() {
        return Outcome::ok("No matches.");
    }
    Outcome::ok(output)
}

/// A walk of the `path` argument, or the workspace, limited to `glob`.
fn walk(workspace: &Workspace, args: &Value, glob: Option<&str>) -> Result<ignore::Walk, Outcome> {
    let root = path_of(workspace, args).unwrap_or_else(|| workspace.root().to_path_buf());
    if !root.exists() {
        return Err(Outcome::failed(format!(
            "{} does not exist.",
            root.display()
        )));
    }
    let mut builder = WalkBuilder::new(&root);
    builder
        .hidden(false)
        .filter_entry(|entry| entry.file_name() != ".git");
    if let Some(glob) = glob {
        let mut overrides = OverrideBuilder::new(&root);
        if let Err(error) = overrides.add(glob) {
            return Err(Outcome::failed(format!("Not a valid glob: {error}")));
        }
        match overrides.build() {
            Ok(overrides) => {
                builder.overrides(overrides);
            }
            Err(error) => return Err(Outcome::failed(format!("Not a valid glob: {error}"))),
        }
    }
    Ok(builder.build())
}

/// A file's text when it is small, readable and not binary.
fn text(path: PathBuf) -> Option<String> {
    let file = fs::File::open(path).ok()?;
    if file.metadata().ok()?.len() > MAX_SEARCHED {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_SEARCHED).read_to_end(&mut bytes).ok()?;
    if bytes.iter().take(8192).any(|&byte| byte == 0) {
        return None;
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}
