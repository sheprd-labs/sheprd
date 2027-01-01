//! The curated `Chrome` fields preferences sync carries in phase 1, and
//! the lossless mapping both ways. The keys are the chrome file's own
//! spellings minus the `_px` suffixes, so they read the same in either
//! file; everything the sync does not curate — per-endpoint or
//! machine-local state like `device_order`, `activity_last_opened`, and
//! the chat rail's layout — stays out of the document entirely.
//!
//! The anti-echo rule lives here: a field is only recorded when the
//! chrome's value differs from the merged document's winning value, so
//! applying a remote document to the chrome and saving it back records
//! nothing. A field whose winner is another member can only flip to
//! this writer when the user actually changes it.

use crate::preferences::{AgentSort, Chrome, DetailsPosition};
use sheprd_remote_control::control::preferences_sync::{LwwEntry, PrefsDocument};

/// The phase-1 field keys, as the document names them.
pub(crate) const KEY_SIDEBAR_WIDTH: &str = "sidebar_width";
pub(crate) const KEY_SIDEBAR_SPLIT: &str = "sidebar_split";
pub(crate) const KEY_AGENT_SORT: &str = "agent_sort";
pub(crate) const KEY_DETAILS_POSITION: &str = "details_position";

/// A field's value as the document carries it: `serde_json::Value` in
/// both directions. Widths are numbers, the enums their stored strings.
fn number(width: f32) -> serde_json::Value {
    serde_json::Value::from(width as f64)
}

fn as_f32(value: &serde_json::Value) -> Option<f32> {
    value
        .as_f64()
        .map(|width| width as f32)
        .filter(|width| width.is_finite() && *width > 0.0)
}

fn agent_sort_value(sort: AgentSort) -> serde_json::Value {
    serde_json::Value::from(sort.to_string())
}

fn parse_agent_sort(value: &serde_json::Value) -> Option<AgentSort> {
    match value.as_str()? {
        "grouped" => Some(AgentSort::Grouped),
        "priority" => Some(AgentSort::Priority),
        _ => None,
    }
}

fn parse_details_position(value: &serde_json::Value) -> Option<DetailsPosition> {
    serde_json::from_value(value.clone()).ok()
}

fn details_position_value(position: DetailsPosition) -> serde_json::Value {
    serde_json::to_value(position).unwrap_or(serde_json::Value::Null)
}

/// The value a field holds in `chrome`; `None` when the chrome keeps
/// the field's default, which the document reads as a tombstone.
fn chrome_value(chrome: &Chrome, key: &str) -> serde_json::Value {
    match key {
        KEY_SIDEBAR_WIDTH => chrome
            .sidebar_width
            .filter(|width| width.is_finite() && *width > 0.0)
            .map(number)
            .unwrap_or(serde_json::Value::Null),
        KEY_SIDEBAR_SPLIT => chrome
            .sidebar_split
            .filter(|split| split.is_finite() && (0.1..=0.9).contains(split))
            .map(number)
            .unwrap_or(serde_json::Value::Null),
        KEY_AGENT_SORT => chrome
            .agent_sort
            .map(agent_sort_value)
            .unwrap_or(serde_json::Value::Null),
        KEY_DETAILS_POSITION => match chrome.details_position {
            DetailsPosition::Initial => serde_json::Value::Null,
            position => details_position_value(position),
        },
        _ => serde_json::Value::Null,
    }
}

/// What applying `value` to the chrome and reading it back gives: the
/// value itself when this build understands it, `null` when it does not.
/// A newer build's value for a known field reads as the default here, so
/// a chrome that still holds that default has not changed the field.
fn applied_value(key: &str, value: &serde_json::Value) -> serde_json::Value {
    let read = match key {
        KEY_SIDEBAR_WIDTH => as_f32(value).map(number),
        KEY_SIDEBAR_SPLIT => as_f32(value)
            .filter(|split| (0.1..=0.9).contains(split))
            .map(number),
        KEY_AGENT_SORT => parse_agent_sort(value).map(agent_sort_value),
        KEY_DETAILS_POSITION => parse_details_position(value)
            .filter(|position| *position != DetailsPosition::Initial)
            .map(details_position_value),
        _ => None,
    };
    read.unwrap_or(serde_json::Value::Null)
}

/// Folds the curated fields of `chrome` into `document` as entries of
/// `writer` at `now_ms`. Only a field whose chrome value differs from
/// the document's winning value is written — equal values are already
/// applied, and a remote winner's value saved back unchanged must not
/// flip the field's ownership, or two computers would echo each
/// other's changes forever. A winning value this build cannot read
/// counts as the default it applies, so an older build never resets a
/// newer build's value without a real edit. Tombstones work the same:
/// resetting to a default writes `null` with this writer's clock.
///
/// A new entry's clock always passes the one it replaces, so two saves
/// in one millisecond still give every peer the same winner.
///
/// Returns whether any entry changed.
pub(crate) fn record_chrome(
    document: &mut PrefsDocument,
    chrome: &Chrome,
    writer: &str,
    now_ms: u64,
) -> bool {
    document.v = document
        .v
        .max(sheprd_remote_control::control::preferences_sync::DOCUMENT_VERSION);
    let mut changed = false;
    for key in [
        KEY_SIDEBAR_WIDTH,
        KEY_SIDEBAR_SPLIT,
        KEY_AGENT_SORT,
        KEY_DETAILS_POSITION,
    ] {
        let value = chrome_value(chrome, key);
        let winning = document.fields.get(key);
        // Number equality compares exact bits; chrome writes f32 as
        // f64, so a round-tripped width always equals itself. A field
        // the document never held and the chrome keeps at its default
        // is no entry either: absence already reads as the default.
        let unchanged = match winning {
            Some(entry) => applied_value(key, &entry.value) == value,
            None => value.is_null(),
        };
        if unchanged {
            continue;
        }
        let updated_at_ms = winning.map_or(now_ms, |entry| {
            now_ms.max(entry.updated_at_ms.saturating_add(1))
        });
        document.fields.insert(
            key.to_owned(),
            LwwEntry {
                value,
                updated_at_ms,
                writer_id: writer.to_owned(),
            },
        );
        changed = true;
    }
    changed
}

/// Applies the document's winning values to `chrome`, field by field.
/// The base chrome keeps everything the sync does not curate; a
/// tombstone or an unknown-or-damaged winning value resets the field to
/// its default rather than blocking the rest. `activity_last_opened` is
/// taken from the base as-is.
pub(crate) fn fields_to_chrome(document: &PrefsDocument, base: &Chrome) -> Chrome {
    let mut chrome = base.clone();
    for (key, entry) in &document.fields {
        match key.as_str() {
            KEY_SIDEBAR_WIDTH => {
                chrome.sidebar_width = as_f32(&entry.value);
            }
            KEY_SIDEBAR_SPLIT => {
                chrome.sidebar_split =
                    as_f32(&entry.value).filter(|split| (0.1..=0.9).contains(split));
            }
            KEY_AGENT_SORT => {
                chrome.agent_sort = parse_agent_sort(&entry.value);
            }
            KEY_DETAILS_POSITION => {
                chrome.details_position = parse_details_position(&entry.value).unwrap_or_default();
            }
            // A newer format's fields are preserved in the document but
            // never applied here.
            _ => {}
        }
    }
    chrome
}
