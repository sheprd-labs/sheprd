//! Session metadata and the mapping from saved entries to live rows.

use super::{EntryId, is_false};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SessionInfo {
    /// Saved thread IDs to live transcript IDs for entries replayed at startup.
    /// Entries created in this session keep their own IDs.
    #[serde(
        default,
        deserialize_with = "restored_entries",
        skip_serializing_if = "std::collections::BTreeMap::is_empty"
    )]
    pub restored_entries: std::collections::BTreeMap<EntryId, EntryId>,
    /// The agent accepts a queued message inside its running turn.
    #[serde(default, skip_serializing_if = "is_false")]
    pub can_steer: bool,
    /// The notice that closes the conversation a continued session brought
    /// with it, such as a terminal agent's moved into this chat: entries up
    /// to it came before this chat, and a client may fold them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continued: Option<EntryId>,
    #[serde(default)]
    pub cwd: Option<String>,
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
}

/// Reads [`SessionInfo::restored_entries`]. JSON writes the map's keys as
/// text, and serde reads text keys as numbers only when it reads the map
/// straight from JSON. Inside an internally tagged message, such as
/// `ServerMessage::Snapshot`, serde first buffers the frame and then rejects
/// the key `"1"` as a number, so this reads each key from a number or text.
fn restored_entries<'de, D>(
    deserializer: D,
) -> Result<std::collections::BTreeMap<EntryId, EntryId>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(PartialEq, Eq, PartialOrd, Ord)]
    struct Key(EntryId);

    impl<'de> Deserialize<'de> for Key {
        fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            struct Visitor;

            impl serde::de::Visitor<'_> for Visitor {
                type Value = Key;

                fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                    f.write_str("an entry ID as a number or as its decimal digits")
                }

                fn visit_u64<E: serde::de::Error>(self, value: u64) -> Result<Key, E> {
                    Ok(Key(EntryId(value)))
                }

                fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Key, E> {
                    // Only the digits a number serializes to: "01" or "+1"
                    // would otherwise replace the mapping of key 1.
                    let canonical = value.bytes().all(|byte| byte.is_ascii_digit())
                        && (value == "0" || !value.starts_with('0'));
                    canonical
                        .then(|| value.parse().ok())
                        .flatten()
                        .map(|id| Key(EntryId(id)))
                        .ok_or_else(|| E::invalid_value(serde::de::Unexpected::Str(value), &self))
                }
            }

            deserializer.deserialize_any(Visitor)
        }
    }

    let map: std::collections::BTreeMap<Key, EntryId> = Deserialize::deserialize(deserializer)?;
    Ok(map
        .into_iter()
        .map(|(Key(saved), live)| (saved, live))
        .collect())
}
