//! Reactions are part of the conversation. A person's reaction is a real
//! prompt. An agent can acknowledge a prompt without starting another turn.

use crate::{Automatic, Entry, EntryId, EntryKind, Relayed, Status, Transcript, TurnEnd};
use std::collections::HashMap;

/// Sent through the normal prompt channel, never as a permission response.
pub const AGREE: &str = "👍 I agree. Proceed with the proposed next step.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reaction {
    Eyes,
    Agree,
    Disagree,
    Heart,
    Celebrate,
}

impl Reaction {
    pub fn emoji(self) -> &'static str {
        match self {
            Self::Eyes => "👀",
            Self::Agree => "👍",
            Self::Disagree => "👎",
            Self::Heart => "❤️",
            Self::Celebrate => "🎉",
        }
    }
}

/// A choice sent to the agent. Only Proceed authorizes a next step.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplyReaction {
    Proceed,
    Disagree,
    Looking,
}

impl ReplyReaction {
    pub const ALL: [Self; 3] = [Self::Proceed, Self::Disagree, Self::Looking];

    pub fn prompt(self) -> &'static str {
        match self {
            Self::Proceed => AGREE,
            Self::Disagree => "👎 I disagree. Do not proceed with the proposed next step.",
            Self::Looking => "👀 I’m looking this over. Wait for me before proceeding.",
        }
    }

    pub fn badge(self) -> Reaction {
        match self {
            Self::Proceed => Reaction::Agree,
            Self::Disagree => Reaction::Disagree,
            Self::Looking => Reaction::Eyes,
        }
    }
}

/// Whether appending a chunk could still change the opening reaction.
pub fn opening_pending(text: &str) -> bool {
    "::react ".starts_with(text) || (text.starts_with("::react ") && !text.contains('\n'))
}

/// Only a standalone opening line is markup. Keep examples in code, unknown
/// reactions and anything the person typed verbatim.
pub fn split(text: &str) -> (Option<Reaction>, &str) {
    let Some(text_after) = text.strip_prefix("::react ") else {
        return (None, text);
    };
    let (line, rest) = text_after.split_once('\n').unwrap_or((text_after, ""));
    let emoji = match line.trim_end() {
        "👀" => Reaction::Eyes,
        "👍" => Reaction::Agree,
        "❤️" | "❤" => Reaction::Heart,
        "🎉" => Reaction::Celebrate,
        _ => return (None, text),
    };
    (Some(emoji), rest)
}

/// A suggestion line is hidden, but a fence enclosing an example is
/// visible in its own right. Stop at the first visible line.
pub fn has_body(text: &str) -> bool {
    let body = split(text).1;
    // Avoid searching an entire growing paragraph for a newline per frame.
    let first = body.trim_start();
    if !first.starts_with("::next") {
        return !first.is_empty();
    }
    body.lines()
        .any(|line| !line.trim().is_empty() && crate::next_step::next_line(line).is_none())
}

pub fn hidden(kind: &EntryKind) -> bool {
    matches!(kind, EntryKind::Agent { text } if !has_body(text))
}

#[derive(Default)]
pub struct Reactions {
    badges: HashMap<EntryId, Reaction>,
}

impl Reactions {
    pub fn badge(&self, id: EntryId) -> Option<Reaction> {
        self.badges.get(&id).copied()
    }

    /// Replay by entry order so history loads and streaming replacements
    /// produce the same badges as live replies.
    pub fn sync(
        &mut self,
        entries: &[Entry],
        non_personal: impl Fn(EntryId) -> bool,
    ) -> Vec<EntryId> {
        let mut badges = HashMap::new();
        let mut prompt = None;
        for (index, entry) in entries.iter().enumerate() {
            match &entry.kind {
                EntryKind::User {
                    text, guest, files, ..
                } => {
                    prompt = guest.is_none().then_some((entry.id, text));
                    if guest.is_none()
                        && *files == 0
                        && let Some(choice) =
                            ReplyReaction::ALL.into_iter().find(|r| r.prompt() == text)
                        && !non_personal(entry.id)
                        && let Some(reply) = completed_reply(&entries[..index])
                    {
                        badges.insert(reply, choice.badge());
                    }
                }
                EntryKind::Turn(_) | EntryKind::Handoff(_) => prompt = None,
                EntryKind::Agent { text } => {
                    if let Some((id, original)) = prompt
                        && let (Some(emoji), _) = split(text)
                        && !non_personal(id)
                        && Relayed::of(original).is_none()
                        && Automatic::of(original).is_none()
                    {
                        badges.insert(id, emoji);
                    }
                }
                _ => {}
            }
        }
        let changed = badges
            .keys()
            .filter(|id| self.badges.get(*id) != badges.get(*id))
            .chain(self.badges.keys().filter(|id| !badges.contains_key(id)))
            .copied()
            .collect();
        self.badges = badges;
        changed
    }
}

/// A reaction has no quoted context, so it only makes sense for the
/// unanswered reply of a successfully completed turn.
pub fn latest(t: &Transcript) -> Option<EntryId> {
    if !t.can_react
        || t.asleep
        || t.status != Status::Idle
        || t.turn.is_some()
        || t.read_only
        || !t.permissions.is_empty()
        || !t.queued.is_empty()
        || t.auth.is_some()
    {
        return None;
    }
    completed_reply(&t.entries)
}

// Replay a reaction against exactly the reply that could offer it live.
fn completed_reply(entries: &[Entry]) -> Option<EntryId> {
    let mut entries = entries.iter().rev();
    let end = entries.find(|entry| !matches!(entry.kind, EntryKind::Notice { .. }))?;
    if !matches!(&end.kind, EntryKind::Turn(summary) if summary.end == TurnEnd::Done) {
        return None;
    }
    for entry in entries {
        match &entry.kind {
            // A separate closing message of suggestions shows nothing to react to.
            EntryKind::Agent { text } if has_body(text) => return Some(entry.id),
            EntryKind::Turn(_) | EntryKind::User { .. } | EntryKind::Handoff(_) => return None,
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use crate::reaction::{Reaction, Reactions, ReplyReaction, latest, split};
    use crate::{Entry, EntryId, EntryKind, Status, Transcript, TurnEnd, TurnSummary};

    fn user(id: u64) -> Entry {
        Entry {
            id: EntryId(id),
            kind: EntryKind::User {
                text: "check this".into(),
                files: 0,
                note: None,
                guest: None,
            },
        }
    }

    fn reply(id: u64, text: &str) -> Entry {
        Entry {
            id: EntryId(id),
            kind: EntryKind::Agent { text: text.into() },
        }
    }

    fn end(id: u64, end: TurnEnd) -> Entry {
        Entry {
            id: EntryId(id),
            kind: EntryKind::Turn(TurnSummary {
                duration_ms: 0,
                ended_ms: None,
                end,
                model: None,
                patch: None,
                tokens: None,
            }),
        }
    }

    #[test]
    fn reactions_only_consume_supported_opening_lines() {
        assert_eq!(
            split("::react 👀\r\nChecking."),
            (Some(Reaction::Eyes), "Checking.")
        );
        assert_eq!(split("::react ❤️"), (Some(Reaction::Heart), ""));
        for text in [
            "::react 👍 ok",
            "::react 🔥",
            "example\n::react 👍",
            "```\n::react 👀\n```",
        ] {
            assert_eq!(split(text), (None, text));
        }
    }

    #[test]
    fn reactions_follow_the_prompt_and_replay_after_streaming() {
        let mut state = Reactions::default();
        let mut entries = vec![user(1), reply(2, "::react 👀")];
        assert_eq!(state.sync(&entries, |_| false), [EntryId(1)]);
        assert_eq!(state.badge(EntryId(1)), Some(Reaction::Eyes));
        entries.extend([
            reply(3, "::react 👍\nAgreed."),
            end(4, TurnEnd::Done),
            reply(5, "::react ❤️"),
            user(6),
            reply(7, "::react 🎉"),
        ]);
        let mut changed = state.sync(&entries, |_| false);
        changed.sort();
        assert_eq!(changed, [EntryId(1), EntryId(6)]);
        assert_eq!(state.badge(EntryId(1)), Some(Reaction::Agree));
        assert_eq!(state.badge(EntryId(6)), Some(Reaction::Celebrate));
        let mut replay = Reactions::default();
        replay.sync(&entries, |_| false);
        assert_eq!(state.badges, replay.badges);
        entries[6] = reply(7, "::react 🎉 example");
        assert_eq!(state.sync(&entries, |_| false), [EntryId(6)]);
        assert_eq!(state.badge(EntryId(6)), None);
    }

    #[test]
    fn relayed_prompts_do_not_receive_personal_reactions() {
        for from in crate::Relayed::ALL {
            let mut relayed = user(2);
            if let EntryKind::User { text, .. } = &mut relayed.kind {
                *text = format!("{}\n\nAdd a test.", from.header());
            }
            let mut state = Reactions::default();
            assert!(
                state
                    .sync(&[user(1), relayed, reply(3, "::react 👀")], |_| false)
                    .is_empty()
            );
        }
    }

    #[test]
    fn replay_preserves_each_choice_and_requires_the_exact_prompt() {
        let mut state = Reactions::default();
        for choice in ReplyReaction::ALL {
            let mut entries = [user(1), reply(2, "Ready?"), end(3, TurnEnd::Done), user(4)];
            for (text, expected) in [
                (choice.prompt(), Some(choice.badge())),
                (choice.badge().emoji(), None),
            ] {
                if let EntryKind::User { text: prompt, .. } = &mut entries[3].kind {
                    *prompt = text.to_owned();
                }
                state.sync(&entries, |_| false);
                assert_eq!(state.badge(EntryId(2)), expected);
            }
        }
    }

    #[test]
    fn agreement_replays_on_the_completed_reply_only() {
        let agree = |id| Entry {
            id: EntryId(id),
            kind: EntryKind::User {
                text: crate::reaction::AGREE.into(),
                guest: None,
                files: 0,
                note: None,
            },
        };
        let mut entries = vec![
            user(1),
            reply(2, "::react 👀\nChecking."),
            reply(3, "Proceed?"),
            end(4, TurnEnd::Done),
            agree(5),
            reply(6, "Done."),
            end(7, TurnEnd::Cancelled),
            agree(8),
        ];
        let mut state = Reactions::default();
        state.sync(&entries, |_| false);
        assert_eq!(state.badge(EntryId(1)), Some(Reaction::Eyes));
        assert_eq!(state.badge(EntryId(2)), None);
        assert_eq!(state.badge(EntryId(3)), Some(Reaction::Agree));
        assert_eq!(state.badge(EntryId(6)), None);
        if let EntryKind::User { guest, .. } = &mut entries[4].kind {
            *guest = Some(crate::Guest::new("Taylor", "tool"));
        }
        assert_eq!(state.sync(&entries, |_| false), [EntryId(3)]);
        assert_eq!(state.badge(EntryId(3)), None);
    }

    #[test]
    fn non_personal_entries_neither_receive_nor_give_agreement() {
        let mut entries = vec![
            user(1),
            reply(2, "Ready?"),
            end(3, TurnEnd::Done),
            user(4),
            reply(5, "::react 👀"),
        ];
        if let EntryKind::User { text, .. } = &mut entries[3].kind {
            *text = crate::reaction::AGREE.into();
        }
        let mut state = Reactions::default();
        assert!(state.sync(&entries, |id| id == EntryId(4)).is_empty());
        assert_eq!(state.sync(&entries, |_| false).len(), 2);
        assert_eq!(state.sync(&entries, |id| id == EntryId(4)).len(), 2);
    }

    #[test]
    fn agreement_requires_an_unanswered_successful_reply() {
        let mut t = Transcript::new("Codex");
        t.can_react = true;
        t.status = Status::Idle;
        t.entries = vec![
            user(1),
            reply(2, "Looking"),
            reply(3, "Continue?"),
            end(4, TurnEnd::Done),
        ];
        assert_eq!(latest(&t), Some(EntryId(3)));
        t.asleep = true;
        assert_eq!(latest(&t), None);
        t.asleep = false;
        t.read_only = true;
        assert_eq!(latest(&t), None);
        t.read_only = false;
        t.status = Status::Working;
        assert_eq!(latest(&t), None);
        t.status = Status::Idle;
        t.entries.push(user(5));
        assert_eq!(latest(&t), None);
        t.entries.pop();
        t.entries[3] = end(4, TurnEnd::Cancelled);
        assert_eq!(latest(&t), None);
        t.entries[3] = end(4, TurnEnd::Done);
        for text in [
            "::react 👍",
            "::next Go",
            "::react 👍\n  ::next Go\n::next Wait",
        ] {
            t.entries[2] = reply(3, text);
            assert_eq!(latest(&t), Some(EntryId(2)));
            let visible = std::mem::replace(&mut t.entries[1], reply(2, text));
            assert_eq!(latest(&t), None);
            t.entries[1] = visible;
        }
        for text in ["Done.\n::next Go", "```\n::next Go\n```"] {
            t.entries[2] = reply(3, text);
            assert_eq!(latest(&t), Some(EntryId(3)));
        }
        t.can_react = false;
        assert_eq!(latest(&t), None);
    }
}
