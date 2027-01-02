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
        let mut section = String::new();
        while reader.at < text.len() {
            reader.statement(&mut section);
        }
        reader.outline
    }

    /// The setting written at `offset`, by dotted key.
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

    /// A name up to `=`, `]`, or the end of the line, its quotes taken off.
    fn name(&mut self) -> (Range<usize>, String) {
        let start = self.at;
        let mut name = String::new();
        while let Some(ch) = self.next() {
            match ch {
                '=' | ']' | '#' | '\n' | ',' | '{' | '}' => break,
                '"' | '\'' => {
                    let range = self.string();
                    name.push_str(self.text[range].trim_matches(ch));
                }
                _ => {
                    if !ch.is_whitespace() {
                        name.push(ch);
                    }
                    self.at += ch.len_utf8();
                }
            }
        }
        let end = start + self.text[start..self.at].trim_end().len();
        (start..end, name)
    }

    fn statement(&mut self, section: &mut String) {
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
                let key = dotted(section, &name);
                self.push(range.clone(), Part::Name);
                if self.next() == Some('=') {
                    self.at += 1;
                    self.value(&key);
                } else {
                    self.rest_of_line();
                }
                let end = range.start + self.text[range.start..self.at].trim_end().len();
                self.outline.settings.push((range.start..end, key));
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
        let mut depth = 0usize;
        // The name inside an inline table that the next value belongs to.
        let mut inner = key.to_owned();
        while let Some(ch) = self.next() {
            match ch {
                '\n' if depth == 0 => return,
                '#' if depth == 0 => return,
                '#' => self.comment(),
                '[' | '{' => {
                    depth += 1;
                    self.at += 1;
                }
                ']' | '}' => {
                    depth = depth.saturating_sub(1);
                    self.at += 1;
                }
                ',' | '=' => self.at += 1,
                _ if ch.is_whitespace() => self.at += ch.len_utf8(),
                _ => {
                    let quoted = matches!(ch, '"' | '\'');
                    let range = if quoted {
                        self.string()
                    } else {
                        self.take(|ch| {
                            !ch.is_whitespace()
                                && !matches!(ch, ',' | '=' | ']' | '}' | '#' | '[' | '{')
                        })
                    };
                    let word = &self.text[range.clone()];
                    if depth > 0 && self.rest().trim_start_matches([' ', '\t']).starts_with('=') {
                        inner = dotted(key, word.trim_matches(['"', '\'']));
                        self.push(range, Part::Name);
                        continue;
                    }
                    let switch = matches!(word, "true" | "false");
                    let part = if !switch && (secret_key(key) || secret_key(&inner)) {
                        Part::Secret
                    } else if quoted {
                        Part::Text
                    } else {
                        Part::Literal
                    };
                    self.push(range, part);
                }
            }
        }
    }
}

fn dotted(section: &str, name: &str) -> String {
    match section {
        "" => name.to_owned(),
        _ => format!("{section}.{name}"),
    }
}
