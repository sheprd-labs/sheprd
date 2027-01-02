//! An overrides file's text read line by line: what each part is, which
//! setting it belongs to, and what in it is a credential. Unlike the parser
//! it also makes sense of a file that is being typed, and so is broken.
use crate::config::catalog::secret_key;
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Comment,
    Section,
    Name,
    Text,
    /// A number, a date, `true`, or `false`.
    Literal,
    /// A value nobody should read over the person's shoulder.
    Secret,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Outline {
    /// The parts, in order and apart. Punctuation is in none.
    pub(crate) parts: Vec<(Range<usize>, Part)>,
    /// Each setting from its name to the end of its value, by dotted key.
    settings: Vec<(Range<usize>, String)>,
}

impl Outline {
    pub(crate) fn of(text: &str) -> Self {
        let mut reader = Reader {
            text,
            at: 0,
            outline: Self::default(),
        };
        let mut section = Vec::new();
        while reader.at < text.len() {
            reader.statement(&mut section);
        }
        reader.outline
    }

    /// The setting written at `offset`, by dotted key as TOML writes it, a name
    /// with a dot in quotes.
    pub(crate) fn setting_at(&self, offset: usize) -> Option<&str> {
        self.settings
            .iter()
            .find(|(range, _)| (range.start..=range.end).contains(&offset))
            .map(|(_, key)| key.as_str())
    }
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
    outline: Outline,
}

impl Reader<'_> {
    fn rest(&self) -> &str {
        &self.text[self.at..]
    }

    fn next(&self) -> Option<char> {
        self.rest().chars().next()
    }

    /// Moves past what `keep` takes, and gives where it was.
    fn take(&mut self, keep: impl Fn(char) -> bool) -> Range<usize> {
        let start = self.at;
        let rest = self.rest();
        self.at += rest.find(|ch| !keep(ch)).unwrap_or(rest.len());
        start..self.at
    }

    fn push(&mut self, range: Range<usize>, part: Part) {
        if !range.is_empty() {
            self.outline.parts.push((range, part));
        }
    }

    fn comment(&mut self) {
        let range = self.take(|ch| ch != '\n');
        self.push(range, Part::Comment);
    }

    /// A string from its opening quote to its end: the closing quotes, or the
    /// end of the line when they are missing.
    fn string(&mut self) -> Range<usize> {
        let start = self.at;
        let rest = self.rest();
        let quote = if rest.starts_with('"') { "\"" } else { "'" };
        let long = rest.starts_with(&quote.repeat(3));
        let close = if long {
            quote.repeat(3)
        } else {
            quote.to_owned()
        };
        let mut skip = false;
        let mut end = rest.len();
        for (index, ch) in rest.char_indices() {
            if index < close.len() {
                continue;
            }
            if skip {
                skip = false;
            } else if ch == '\\' && quote == "\"" {
                skip = true;
            } else if rest[index..].starts_with(&close) {
                end = index + close.len();
                break;
            } else if ch == '\n' && !long {
                end = index;
                break;
            }
        }
        self.at += end;
        start..self.at
    }

    /// The names up to `=`, `]`, or the end of the line that dots part, their
    /// quotes taken off.
    fn name(&mut self) -> (Range<usize>, Vec<String>) {
        let start = self.at;
        let mut names = Vec::new();
        let mut name = String::new();
        while let Some(ch) = self.next() {
            match ch {
                '=' | ']' | '#' | '\n' | ',' | '{' | '}' => break,
                '"' | '\'' => {
                    let range = self.string();
                    name.push_str(&unquoted(&self.text[range], ch));
                }
                _ => {
                    if ch == '.' {
                        names.push(std::mem::take(&mut name));
                    } else if !ch.is_whitespace() {
                        name.push(ch);
                    }
                    self.at += ch.len_utf8();
                }
            }
        }
        let end = start + self.text[start..self.at].trim_end().len();
        names.push(name);
        (start..end, names)
    }

    fn statement(&mut self, section: &mut Vec<String>) {
        self.take(char::is_whitespace);
        match self.next() {
            None => {}
            Some('#') => self.comment(),
            Some('[') => {
                let start = self.at;
                self.take(|ch| ch == '[' || ch == ' ');
                let (_, name) = self.name();
                self.take(|ch| ch == ']');
                *section = name;
                self.push(start..self.at, Part::Section);
                self.rest_of_line();
            }
            Some(_) => {
                let (range, name) = self.name();
                let key = [section.as_slice(), &name].concat();
                self.push(range.clone(), Part::Name);
                if self.next() == Some('=') {
                    self.at += 1;
                    self.value(&key.join("."));
                } else {
                    self.rest_of_line();
                }
                let end = range.start + self.text[range.start..self.at].trim_end().len();
                self.outline
                    .settings
                    .push((range.start..end, written(&key)));
                self.rest_of_line();
            }
        }
    }

    /// What follows a statement on its line: a comment, or a mistake.
    fn rest_of_line(&mut self) {
        self.take(|ch| ch != '#' && ch != '\n');
        if self.next() == Some('#') {
            self.comment();
        }
    }

    /// The value of `key`, over as many lines as its brackets are open.
    fn value(&mut self, key: &str) {
        let mut open: Vec<Bracket> = Vec::new();
        // The setting the next value belongs to, inside tables in tables too.
        let mut inner = Place::of(key.to_owned());
        // No name ends before here, so that words are not searched twice.
        let mut nameless = 0;
        while let Some(ch) = self.next() {
            match ch {
                '\n' | '#' if open.is_empty() => return,
                '#' => self.comment(),
                '[' | '{' => {
                    open.push(Bracket {
                        place: inner.clone(),
                        names: ch == '{',
                    });
                    self.at += 1;
                }
                ']' | '}' => {
                    if let Some(closed) = open.pop() {
                        inner = closed.place;
                    }
                    self.at += 1;
                }
                ',' => {
                    if let Some(around) = open.last() {
                        inner.clone_from(&around.place);
                    }
                    self.at += 1;
                }
                '=' => self.at += 1,
                _ if ch.is_whitespace() => self.at += ch.len_utf8(),
                _ => {
                    if let Some(table) = open
                        .last()
                        .filter(|around| around.names && self.at >= nameless)
                    {
                        let start = self.at;
                        let (range, name) = self.name();
                        if self.next() == Some('=') {
                            inner = table.place.inside(&name.join("."));
                            self.push(range, Part::Name);
                            self.at += 1;
                            self.take(|ch| ch == ' ' || ch == '\t');
                            if matches!(
                                self.next(),
                                None | Some('\n' | '#' | '[' | '{' | ']' | '}' | ',' | '=')
                            ) {
                                continue;
                            }
                        } else {
                            nameless = self.at;
                            self.at = start;
                        }
                    }
                    self.word(inner.secret);
                }
            }
        }
    }

    /// One value without brackets.
    fn word(&mut self, secret: bool) {
        let quoted = matches!(self.next(), Some('"' | '\''));
        let range = if quoted {
            self.string()
        } else {
            self.take(|ch| {
                !ch.is_whitespace() && !matches!(ch, ',' | '=' | ']' | '}' | '#' | '[' | '{')
            })
        };
        let switch = matches!(&self.text[range.clone()], "true" | "false");
        let part = if !switch && secret {
            Part::Secret
        } else if quoted {
            Part::Text
        } else {
            Part::Literal
        };
        self.push(range, part);
    }
}

/// A name without its quotes, its escapes read as the parser would: `"\u0065nv"`
/// is `env`. One with a mistake in it is given as written.
fn unquoted(quoted: &str, quote: char) -> String {
    let read = (quote == '"' && quoted.contains('\\'))
        .then(|| toml::from_str::<toml::Table>(&format!("name = {quoted}")).ok())
        .flatten();
    match read.as_ref().and_then(|table| table.get("name")?.as_str()) {
        Some(name) => name.to_owned(),
        None => quoted.trim_matches(quote).to_owned(),
    }
}

/// A bracket still open in a value.
struct Bracket {
    /// The setting it is the value of.
    place: Place,
    /// Whether it is a table, with names in it, and not a list.
    names: bool,
}

/// The longest path kept for what is nested in it. Every setting known by its
/// whole path is far shorter, and a copy is made for each table.
const MAX_PATH: usize = 256;

/// The setting a value belongs to.
#[derive(Clone)]
struct Place {
    path: String,
    /// Whether it, or a table it is in, holds a credential.
    secret: bool,
}

impl Place {
    fn of(path: String) -> Self {
        let secret = in_secret(&path);
        let path = if path.len() > MAX_PATH {
            "…".to_owned()
        } else {
            path
        };
        Self { path, secret }
    }

    fn inside(&self, name: &str) -> Self {
        let mut inside = Self::of(format!("{}.{name}", self.path));
        inside.secret |= self.secret;
        inside
    }
}

/// Whether `key`, or a table it is in, holds a credential.
fn in_secret(key: &str) -> bool {
    secret_key(key)
        || key
            .match_indices('.')
            .any(|(dot, _)| secret_key(&key[..dot]))
}

/// The names as one dotted key, in quotes where TOML wants them.
fn written(names: &[String]) -> String {
    let names: Vec<_> = names
        .iter()
        .map(|name| match name.as_str() {
            // Not typed yet.
            "" => String::new(),
            name => toml_edit::Key::new(name).to_string(),
        })
        .collect();
    names.join(".")
}
