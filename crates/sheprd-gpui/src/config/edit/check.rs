//! What is wrong with an overrides file's text, each problem at the place to
//! change, for the editor in Settings and `sheprd config check`.
//!
//! Loading stops at the first thing it refuses and seldom says where that is.
//! Rather than teach every setting's check to carry a position, this loads
//! parts of the file: the setting at fault is the one refused on its own, or
//! the one without which the rest loads.
use super::super::{Config, DEFAULT_CONFIG, Daemon, daemon_config_path, daemon_settings};
use std::{ops::Range, path::Path};
use toml::{Table, Value};
use toml_edit::{Document, Item, TableLike};

/// The largest text checked. Far above any real file; past it only whether
/// the whole loads is known.
const MAX_TEXT: usize = 256 * 1024;
/// The most refused settings looked for, each costing some dozen loads.
const MAX_REFUSED: usize = 20;

/// What to change, and how the change reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Fix {
    pub(crate) range: Range<usize>,
    pub(crate) text: String,
}

/// What a value is written as instead of what its setting takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Quotes {
    /// Text where a number belongs.
    AroundNumber,
    /// Text where `true` or `false` belongs.
    AroundSwitch,
    /// A number or switch where text belongs.
    Missing,
}

#[derive(Debug)]
pub(crate) enum Trouble {
    /// Not TOML: the parser's own words.
    Syntax(String),
    /// A value the app refuses to load.
    Refused(crate::Error),
    /// A value that loads once its quotes are changed.
    Quotes(Quotes),
    /// A name no setting has, and the one it was likely meant as. Some
    /// sections refuse it, and the file with it; the rest ignore it.
    Unknown {
        key: String,
        meant: Option<String>,
        refused: bool,
    },
}

#[derive(Debug)]
pub(crate) struct Problem {
    /// The bytes of the text at fault, empty at its start when unknown.
    pub(crate) range: Range<usize>,
    pub(crate) trouble: Trouble,
    pub(crate) fix: Option<Fix>,
}

impl Problem {
    /// Whether the app would refuse the file, rather than ignore a part of it.
    pub(crate) fn is_error(&self) -> bool {
        !matches!(self.trouble, Trouble::Unknown { refused: false, .. })
    }

    /// The line it is on in `text`, counted from 0.
    pub(crate) fn line(&self, text: &str) -> usize {
        let start = self.range.start.min(text.len());
        text.as_bytes()[..start]
            .iter()
            .filter(|byte| **byte == b'\n')
            .count()
    }
}

impl Config {
    /// Every problem in `text` as the overrides file, in its order. Reads
    /// Herdr's own file, as loading does, so run it off the UI thread.
    pub(crate) fn problems(text: &str) -> Vec<Problem> {
        Self::problems_over(text, &daemon_config_path(sheprd_client::local_var))
    }

    pub(in crate::config) fn problems_over(text: &str, daemon: &Path) -> Vec<Problem> {
        let base = daemon_settings(daemon);
        let document = match Document::parse(text) {
            Ok(document) => document,
            Err(error) => {
                return vec![Problem {
                    range: error.span().unwrap_or(0..0),
                    trouble: Trouble::Syntax(error.message().to_owned()),
                    fix: None,
                }];
            }
        };
        let whole = match text.parse::<Table>() {
            Ok(table) if text.len() <= MAX_TEXT => table,
            parsed => {
                let error = parsed
                    .err()
                    .map(crate::Error::from)
                    .or_else(|| Self::load_over(text, &base).err());
                return error
                    .map(|error| Problem {
                        range: 0..0,
                        trouble: Trouble::Refused(error),
                        fix: None,
                    })
                    .into_iter()
                    .collect();
            }
        };
        let root = document.as_table();
        let (mut problems, accepted) = refused(whole, root, &base);
        problems.extend(unknown(&accepted, root, &base));
        problems.sort_by_key(|problem| problem.range.start);
        problems
    }

    /// Loads `text` on its own, then over the managed defaults, as loading
    /// and [`Config::edit_key_at`] check it.
    fn load_over(text: &str, base: &Daemon) -> crate::Result<Self> {
        Self::parse_over(text, base)?;
        Self::parse_layers([DEFAULT_CONFIG, text], base)
    }
}

/// The settings that keep `whole` from loading, and the rest, which loads
/// unless more was wrong than is looked for.
fn refused(mut whole: Table, root: &dyn TableLike, base: &Daemon) -> (Vec<Problem>, Table) {
    let mut problems = Vec::new();
    while problems.len() < MAX_REFUSED
        && let Some(error) = refusal(&whole, base)
    {
        let path = at_fault(&whole, &error, base);
        let place = locate(root, &path);
        if let Some(names) = accepted_names(&error)
            && place.found
        {
            problems.push(misnamed(
                &path,
                place,
                names.iter().map(String::as_str),
                root,
                true,
            ));
            whole = without(&whole, &path);
            continue;
        }
        let quotes = value_at(&whole, &path)
            .and_then(requoted)
            .filter(|(_, value)| {
                let mut changed = whole.clone();
                replace(&mut changed, &path, value.clone())
                    && refusal(&only(&changed, &path), base).is_none()
            });
        let (trouble, fix) = match quotes {
            Some((quotes, value)) => (
                Trouble::Quotes(quotes),
                place.value.clone().map(|range| Fix {
                    range,
                    text: value.to_string(),
                }),
            ),
            None => (Trouble::Refused(error), None),
        };
        problems.push(Problem {
            range: place.range(),
            trouble,
            fix,
        });
        if path.is_empty() {
            break;
        }
        whole = without(&whole, &path);
    }
    (problems, whole)
}

/// The names in `accepted` that no setting has.
fn unknown(accepted: &Table, root: &dyn TableLike, base: &Daemon) -> Vec<Problem> {
    let Ok(config) = Config::parse_over(&accepted.to_string(), base) else {
        return Vec::new();
    };
    config
        .unknown_keys
        .into_iter()
        .map(|key| {
            let path: Vec<String> = key.split('.').map(str::to_owned).collect();
            let place = locate(root, &path);
            let prefix: String = path[..path.len() - 1]
                .iter()
                .map(|parent| format!("{parent}."))
                .collect();
            let names = Config::described()
                .keys()
                .filter_map(|key| key.strip_prefix(&prefix)?.split('.').next());
            misnamed(&path, place, names, root, false)
        })
        .collect()
}

fn refusal(table: &Table, base: &Daemon) -> Option<crate::Error> {
    Config::load_over(&table.to_string(), base).err()
}

/// The path of the smallest part of `whole` that `error` is about, empty when
/// it is about the file as a whole.
fn at_fault(whole: &Table, error: &crate::Error, base: &Daemon) -> Vec<String> {
    let said = error.to_string();
    let mut path = Vec::new();
    while let Some(table) = table_at(whole, &path) {
        let child = |name: &String| {
            let mut child = path.clone();
            child.push(name.clone());
            child
        };
        // Refused the same way alone, so its siblings have no part in it.
        // Else it is their mix, which one of them leaving settles.
        let found = table
            .keys()
            .find(|name| {
                refusal(&only(whole, &child(name)), base)
                    .is_some_and(|error| error.to_string() == said)
            })
            .or_else(|| {
                table
                    .keys()
                    .find(|name| refusal(&without(whole, &child(name)), base).is_none())
            });
        match found {
            Some(name) => path.push(name.clone()),
            None => break,
        }
    }
    path
}

fn table_at<'a>(whole: &'a Table, path: &[String]) -> Option<&'a Table> {
    path.iter()
        .try_fold(whole, |table, name| table.get(name)?.as_table())
}

fn value_at<'a>(whole: &'a Table, path: &[String]) -> Option<&'a Value> {
    let (last, parents) = path.split_last()?;
    table_at(whole, parents)?.get(last)
}

/// `whole` with nothing but the value at `path`.
fn only(whole: &Table, path: &[String]) -> Table {
    let mut alone = Table::new();
    if let Some(value) = value_at(whole, path) {
        let value = path
            .iter()
            .skip(1)
            .rev()
            .fold(value.clone(), |value, name| {
                Value::Table(Table::from_iter([(name.clone(), value)]))
            });
        if let Some(first) = path.first() {
            alone.insert(first.clone(), value);
        }
    }
    alone
}

fn without(whole: &Table, path: &[String]) -> Table {
    let mut rest = whole.clone();
    if let Some((last, parents)) = path.split_last()
        && let Some(table) = parent_mut(&mut rest, parents)
    {
        table.remove(last);
    }
    rest
}

fn replace(whole: &mut Table, path: &[String], value: Value) -> bool {
    path.split_last()
        .and_then(|(last, parents)| parent_mut(whole, parents)?.insert(last.clone(), value))
        .is_some()
}

fn parent_mut<'a>(whole: &'a mut Table, parents: &[String]) -> Option<&'a mut Table> {
    parents
        .iter()
        .try_fold(whole, |table, name| table.get_mut(name)?.as_table_mut())
}

/// `value` with its quotes taken off or put on, when that makes sense of it.
fn requoted(value: &Value) -> Option<(Quotes, Value)> {
    match value {
        Value::String(text) => {
            let text = text.trim();
            if let Ok(switch) = text.parse::<bool>() {
                return Some((Quotes::AroundSwitch, Value::Boolean(switch)));
            }
            let number = text
                .parse()
                .map(Value::Integer)
                .ok()
                .or_else(|| text.parse().ok().map(Value::Float))?;
            Some((Quotes::AroundNumber, number))
        }
        Value::Integer(_) | Value::Float(_) | Value::Boolean(_) => {
            Some((Quotes::Missing, Value::String(value.to_string())))
        }
        _ => None,
    }
}

/// Where a setting's name and value are in the text, or its closest parent's.
#[derive(Default)]
struct Place {
    key: Option<Range<usize>>,
    value: Option<Range<usize>>,
    /// The whole path was there, not only a parent.
    found: bool,
}

impl Place {
    fn range(&self) -> Range<usize> {
        self.key
            .clone()
            .or_else(|| self.value.clone())
            .unwrap_or(0..0)
    }
}

fn locate(root: &dyn TableLike, path: &[String]) -> Place {
    enum At<'a> {
        Table(&'a dyn TableLike),
        Item(&'a Item),
    }
    let mut place = Place::default();
    let mut at = At::Table(root);
    for name in path {
        let table = match at {
            At::Table(table) => Some(table),
            At::Item(item) => item.as_table_like(),
        };
        if let Some(table) = table {
            let Some((key, item)) = table.get_key_value(name) else {
                return place;
            };
            place = Place {
                key: key.span().or_else(|| place.key.take()),
                value: item.span(),
                found: false,
            };
            at = At::Item(item);
        } else if let At::Item(item) = at
            && let Ok(index) = name.parse::<usize>()
        {
            // A list's entry has no name: its own place says which it is.
            if let Some(entry) = item
                .as_array_of_tables()
                .and_then(|tables| tables.get(index))
            {
                place = Place {
                    key: entry.span(),
                    value: entry.span(),
                    found: false,
                };
                at = At::Table(entry);
            } else if let Some(entry) = item.as_array().and_then(|array| array.get(index)) {
                place = Place {
                    key: entry.span(),
                    value: entry.span(),
                    found: false,
                };
                let Some(table) = entry.as_inline_table() else {
                    return place;
                };
                at = At::Table(table);
            } else {
                return place;
            }
        } else {
            return place;
        }
    }
    place.found = true;
    place
}

/// The names a section takes, when `error` is that it has no such setting.
fn accepted_names(error: &crate::Error) -> Option<Vec<String>> {
    let said = error.to_string();
    let (_, rest) = said.split_once("unknown field `")?;
    // Names are between the odd backticks: `taken`, expected one of `a`, `b`.
    Some(
        rest.split('`')
            .skip(2)
            .step_by(2)
            .map(str::to_owned)
            .collect(),
    )
}

/// The setting at `path` has a name that is not one of `names`. Offers the
/// closest, unless the file sets that too.
fn misnamed<'a>(
    path: &[String],
    place: Place,
    names: impl Iterator<Item = &'a str>,
    root: &dyn TableLike,
    refused: bool,
) -> Problem {
    let name = path.last().map_or("", String::as_str);
    // A short name has too many neighbours to guess among.
    let near = (name.chars().count() / 3).min(3);
    let meant = names
        .filter(|known| place.found && *known != name)
        .map(|known| (strsim::osa_distance(name, known), known))
        .filter(|(distance, _)| *distance <= near)
        .min()
        .map(|(_, known)| known.to_owned())
        .filter(|known| {
            let mut beside = path.to_vec();
            beside.pop();
            beside.push(known.clone());
            !locate(root, &beside).found
        });
    Problem {
        range: place.range(),
        fix: meant
            .clone()
            .zip(place.key)
            .map(|(text, range)| Fix { range, text }),
        trouble: Trouble::Unknown {
            key: path.join("."),
            meant,
            refused,
        },
    }
}
