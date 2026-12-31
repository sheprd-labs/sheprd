//! The built-in agent's own tools. Each is a closed variant, so what the
//! model may call, how a chat shows it and whether it needs permission are
//! decided in one place.

mod files;
mod search;
mod shell;

use std::{
    path::{Component, Path, PathBuf},
    sync::atomic::AtomicBool,
};

use serde_json::{Value, json};

use crate::ToolSpec;

/// The most text a tool hands back to the model.
pub(crate) const OUTPUT_LIMIT: usize = 30 * 1024;

/// A built-in tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Tool {
    Read,
    Write,
    Edit,
    Find,
    Search,
    Shell,
}

/// What kind of work a tool does, as chats group it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Read,
    Edit,
    Search,
    Execute,
}

impl Tool {
    pub const ALL: [Self; 6] = [
        Self::Read,
        Self::Write,
        Self::Edit,
        Self::Find,
        Self::Search,
        Self::Shell,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Read => "read_file",
            Self::Write => "write_file",
            Self::Edit => "edit_file",
            Self::Find => "find_files",
            Self::Search => "search_files",
            Self::Shell => "run_command",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tool| tool.name() == name)
    }

    pub const fn kind(self) -> Kind {
        match self {
            Self::Read => Kind::Read,
            Self::Write | Self::Edit => Kind::Edit,
            Self::Find | Self::Search => Kind::Search,
            Self::Shell => Kind::Execute,
        }
    }

    /// Whether it only looks, so a plan may use it and it never asks.
    pub const fn reads_only(self) -> bool {
        matches!(self.kind(), Kind::Read | Kind::Search)
    }

    pub fn spec(self) -> ToolSpec {
        let (description, parameters) = match self {
            Self::Read => (
                "Read a text file. Lines come numbered. Use offset and limit for long files.",
                json!({"type": "object", "properties": {
                    "path": {"type": "string", "description": "Absolute, or relative to the workspace"},
                    "offset": {"type": "integer", "description": "First line, from 1"},
                    "limit": {"type": "integer", "description": "Lines to read, at most 2000"}
                }, "required": ["path"]}),
            ),
            Self::Write => (
                "Create a file or replace all of its content. Prefer edit_file for changes to an existing file.",
                json!({"type": "object", "properties": {
                    "path": {"type": "string"},
                    "content": {"type": "string"}
                }, "required": ["path", "content"]}),
            ),
            Self::Edit => (
                "Replace text in a file. old_string must match exactly once, including whitespace, unless replace_all is true. Read the file first.",
                json!({"type": "object", "properties": {
                    "path": {"type": "string"},
                    "old_string": {"type": "string"},
                    "new_string": {"type": "string"},
                    "replace_all": {"type": "boolean"}
                }, "required": ["path", "old_string", "new_string"]}),
            ),
            Self::Find => (
                "List files whose path matches a glob such as **/*.rs, skipping what .gitignore ignores.",
                json!({"type": "object", "properties": {
                    "pattern": {"type": "string"},
                    "path": {"type": "string", "description": "Directory to look in; the workspace by default"}
                }, "required": ["pattern"]}),
            ),
            Self::Search => (
                "Search file contents with a regular expression, skipping what .gitignore ignores. Returns path:line: text.",
                json!({"type": "object", "properties": {
                    "pattern": {"type": "string"},
                    "path": {"type": "string"},
                    "glob": {"type": "string", "description": "Only files matching this glob"},
                    "ignore_case": {"type": "boolean"}
                }, "required": ["pattern"]}),
            ),
            Self::Shell => (
                "Run a shell command in the workspace and return its output. Prefer the other tools to read, find, and edit files.",
                json!({"type": "object", "properties": {
                    "command": {"type": "string"},
                    "timeout_seconds": {"type": "integer", "description": "At most 600; 120 by default"}
                }, "required": ["command"]}),
            ),
        };
        ToolSpec {
            name: self.name(),
            description,
            parameters,
        }
    }
}

/// A file change a call would make, worked out before it is made, so the
/// person sees the diff when asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub path: PathBuf,
    /// The content before, `None` for a new file.
    pub old: Option<String>,
    pub new: String,
    /// Whether the path really was inside the workspace when planned.
    pub inside: bool,
}

/// What a call returned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    /// What the model reads.
    pub output: String,
    pub failed: bool,
}

impl Outcome {
    pub(crate) fn ok(output: impl Into<String>) -> Self {
        Self {
            output: output.into(),
            failed: false,
        }
    }

    pub(crate) fn failed(output: impl Into<String>) -> Self {
        Self {
            output: output.into(),
            failed: true,
        }
    }
}

/// The folder the agent works in.
#[derive(Clone, Debug)]
pub struct Workspace {
    root: PathBuf,
}

impl Workspace {
    /// The workspace at `root`, with its links resolved so that paths
    /// compare with where they really lead.
    pub fn new(root: PathBuf) -> Self {
        let root = root.canonicalize().unwrap_or(root);
        Self { root }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// `path` made absolute against the workspace, with `.` and `..` worked
    /// out without touching the disk, since the file may not exist yet.
    pub fn resolve(&self, path: &str) -> PathBuf {
        let joined = self.root.join(path);
        let mut resolved = PathBuf::new();
        for component in joined.components() {
            match component {
                Component::ParentDir => {
                    resolved.pop();
                }
                Component::CurDir => {}
                other => resolved.push(other),
            }
        }
        resolved
    }

    /// Whether `path` really is inside the workspace, following any
    /// symbolic link on the way, so a link in the workspace cannot reach a
    /// file outside it. A path whose links cannot be resolved, such as a
    /// dangling one, counts as outside.
    pub fn contains(&self, path: &Path) -> bool {
        real(path).is_some_and(|real| real.starts_with(&self.root))
    }

    /// `path` relative to the workspace when it is inside it.
    pub(crate) fn display(&self, path: &Path) -> String {
        path.strip_prefix(&self.root)
            .unwrap_or(path)
            .display()
            .to_string()
    }
}

/// Where `path` leads: its deepest existing ancestor with links resolved,
/// followed by the parts that do not exist yet.
fn real(path: &Path) -> Option<PathBuf> {
    let mut existing = path;
    let mut missing = Vec::new();
    loop {
        match std::fs::symlink_metadata(existing) {
            Ok(_) => break,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                missing.push(existing.file_name()?);
                existing = existing.parent()?;
            }
            Err(_) => return None,
        }
    }
    let mut real = existing.canonicalize().ok()?;
    for part in missing.into_iter().rev() {
        real.push(part);
    }
    Some(real)
}

/// The path argument of a call, resolved.
pub fn path_of(workspace: &Workspace, args: &Value) -> Option<PathBuf> {
    args.get("path")
        .and_then(Value::as_str)
        .map(|path| workspace.resolve(path))
}

/// A short title for a call, as a chat shows it.
pub fn title(tool: Tool, workspace: &Workspace, args: &Value) -> String {
    let path =
        || path_of(workspace, args).map_or_else(|| "a file".to_owned(), |p| workspace.display(&p));
    let field = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or_default();
    match tool {
        Tool::Read => format!("Read {}", path()),
        Tool::Write => format!("Write {}", path()),
        Tool::Edit => format!("Edit {}", path()),
        Tool::Find => format!("Find {}", field("pattern")),
        Tool::Search => format!("Search for {}", field("pattern")),
        Tool::Shell => {
            let command = field("command");
            let mut lines = command.lines();
            let first = lines.next().unwrap_or_default();
            match lines.count() {
                0 => format!("`{first}`"),
                more => format!("`{first}` (+{more} more)"),
            }
        }
    }
}

/// The change a write or edit would make, or the failed outcome saying why
/// it cannot be made.
pub fn plan_change(
    tool: Tool,
    workspace: &Workspace,
    args: &Value,
) -> Option<Result<Change, Outcome>> {
    match tool {
        Tool::Write => Some(files::plan_write(workspace, args)),
        Tool::Edit => Some(files::plan_edit(workspace, args)),
        _ => None,
    }
}

/// Runs a call. A planned change is applied as planned.
pub fn run(
    tool: Tool,
    workspace: &Workspace,
    args: &Value,
    change: Option<Change>,
    cancel: &AtomicBool,
) -> Outcome {
    match tool {
        Tool::Read => files::read(workspace, args),
        Tool::Write | Tool::Edit => match change {
            Some(change) => files::apply(workspace, &change),
            None => Outcome::failed("Nothing to change."),
        },
        Tool::Find => search::find(workspace, args),
        Tool::Search => search::grep(workspace, args),
        Tool::Shell => shell::run(workspace, args, cancel),
    }
}

/// Text cut to `limit` bytes, keeping its start and end, at character
/// boundaries.
pub(crate) fn clip(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    let half = limit / 2;
    let mut head = half;
    while !text.is_char_boundary(head) {
        head -= 1;
    }
    let mut tail = text.len() - half;
    while !text.is_char_boundary(tail) {
        tail += 1;
    }
    format!(
        "{}\n[… {} bytes left out …]\n{}",
        &text[..head],
        tail - head,
        &text[tail..]
    )
}

#[cfg(test)]
mod tests;
