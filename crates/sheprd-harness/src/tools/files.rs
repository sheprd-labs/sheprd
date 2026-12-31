//! Reading, writing and editing files.

use std::{fs, io::Read, path::Path};

use serde_json::Value;

use super::{Change, OUTPUT_LIMIT, Outcome, Workspace, path_of};

/// The largest file read or edited.
const FILE_LIMIT: u64 = 8 * 1024 * 1024;
const DEFAULT_LINES: usize = 2000;
const LINE_LIMIT: usize = 2000;

pub(super) fn read(workspace: &Workspace, args: &Value) -> Outcome {
    let Some(path) = path_of(workspace, args) else {
        return Outcome::failed("A path is required.");
    };
    let text = match load(&path) {
        Ok(Some(text)) => text,
        Ok(None) => return Outcome::failed(format!("{} does not exist.", path.display())),
        Err(outcome) => return outcome,
    };
    let number = |key: &str| {
        args.get(key)
            .and_then(Value::as_u64)
            .and_then(|n| usize::try_from(n).ok())
    };
    let offset = number("offset").unwrap_or(1).max(1);
    let limit = number("limit")
        .unwrap_or(DEFAULT_LINES)
        .clamp(1, DEFAULT_LINES);
    let total = text.lines().count();
    let mut output = String::new();
    for (index, line) in text.lines().enumerate().skip(offset - 1).take(limit) {
        let line = match line.char_indices().nth(LINE_LIMIT) {
            Some((end, _)) => format!("{}…", &line[..end]),
            None => line.to_owned(),
        };
        output.push_str(&format!("{:>6}\t{line}\n", index + 1));
        if output.len() > OUTPUT_LIMIT {
            output.push_str("[… stopped here; read on with a larger offset …]\n");
            break;
        }
    }
    if output.is_empty() {
        output = if total == 0 {
            "(empty file)".to_owned()
        } else {
            format!("(the file has {total} lines)")
        };
    } else if offset - 1 + limit < total {
        output.push_str(&format!("[{total} lines in all]\n"));
    }
    Outcome::ok(output)
}

pub(super) fn plan_write(workspace: &Workspace, args: &Value) -> Result<Change, Outcome> {
    let path = path_of(workspace, args).ok_or_else(|| Outcome::failed("A path is required."))?;
    let content = args
        .get("content")
        .and_then(Value::as_str)
        .ok_or_else(|| Outcome::failed("content is required."))?;
    Ok(Change {
        old: load(&path)?,
        inside: workspace.contains(&path),
        path,
        new: content.to_owned(),
    })
}

pub(super) fn plan_edit(workspace: &Workspace, args: &Value) -> Result<Change, Outcome> {
    let path = path_of(workspace, args).ok_or_else(|| Outcome::failed("A path is required."))?;
    let text = |key: &str| {
        args.get(key)
            .and_then(Value::as_str)
            .ok_or_else(|| Outcome::failed(format!("{key} is required.")))
    };
    let (old_string, new_string) = (text("old_string")?, text("new_string")?);
    let all = args
        .get("replace_all")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let Some(old) = load(&path)? else {
        return Err(Outcome::failed(format!(
            "{} does not exist; use write_file to create it.",
            path.display()
        )));
    };
    if old_string.is_empty() {
        return Err(Outcome::failed("old_string must not be empty."));
    }
    if old_string == new_string {
        return Err(Outcome::failed("old_string and new_string are the same."));
    }
    let new = match old.matches(old_string).count() {
        0 => {
            return Err(Outcome::failed(
                "old_string was not found. Read the file again and copy the text exactly.",
            ));
        }
        1 => old.replacen(old_string, new_string, 1),
        _ if all => old.replace(old_string, new_string),
        count => {
            return Err(Outcome::failed(format!(
                "old_string matches {count} times. Add surrounding lines to make it unique, or set replace_all."
            )));
        }
    };
    Ok(Change {
        inside: workspace.contains(&path),
        path,
        old: Some(old),
        new,
    })
}

/// Makes a planned change, unless the file changed since it was planned.
pub(super) fn apply(workspace: &Workspace, change: &Change) -> Outcome {
    // Whether it was inside decided whether to ask; a link swapped in since
    // must not move the write elsewhere.
    if workspace.contains(&change.path) != change.inside {
        return Outcome::failed("Where this path leads changed since it was approved.");
    }
    match load(&change.path) {
        Ok(current) if current == change.old => {}
        Ok(_) => {
            return Outcome::failed("The file changed since this edit was planned. Read it again.");
        }
        Err(outcome) => return outcome,
    }
    if let Some(parent) = change.path.parent()
        && let Err(error) = fs::create_dir_all(parent)
    {
        return Outcome::failed(format!("Could not create {}: {error}", parent.display()));
    }
    match fs::write(&change.path, &change.new) {
        Ok(()) => Outcome::ok(format!(
            "{} {}.",
            if change.old.is_some() {
                "Updated"
            } else {
                "Created"
            },
            workspace.display(&change.path)
        )),
        Err(error) => Outcome::failed(format!(
            "Could not write {}: {error}",
            change.path.display()
        )),
    }
}

/// A text file's content, `None` when there is none.
fn load(path: &Path) -> Result<Option<String>, Outcome> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(Outcome::failed(format!(
                "Could not open {}: {error}",
                path.display()
            )));
        }
    };
    if file.metadata().is_ok_and(|metadata| metadata.is_dir()) {
        return Err(Outcome::failed(format!(
            "{} is a directory; use find_files to list it.",
            path.display()
        )));
    }
    let mut bytes = Vec::new();
    if let Err(error) = file.take(FILE_LIMIT + 1).read_to_end(&mut bytes) {
        return Err(Outcome::failed(format!(
            "Could not read {}: {error}",
            path.display()
        )));
    }
    if bytes.len() as u64 > FILE_LIMIT {
        return Err(Outcome::failed(format!(
            "{} is larger than 8 MiB.",
            path.display()
        )));
    }
    if bytes.iter().take(8192).any(|&byte| byte == 0) {
        return Err(Outcome::failed(format!(
            "{} is not a text file.",
            path.display()
        )));
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| Outcome::failed(format!("{} is not UTF-8 text.", path.display())))
}
