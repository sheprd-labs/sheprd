//! Codex's skills as the chat's slash commands. Once the thread opens, the
//! bridge asks `skills/list` for the thread's folder and offers each enabled
//! skill as `/name`; `skills/changed` asks again. A prompt that starts with
//! `/name` of a listed skill reaches Codex as `$name` with a `skill` input
//! item, so Codex reads that skill's instructions at once.
//!
//! For example, `/ship-stack https://github.com/o/r/pull/7` is sent as the
//! text `$ship-stack https://github.com/o/r/pull/7` and the item
//! `{"type": "skill", "name": "ship-stack", "path": ".../SKILL.md"}`.

use super::*;

/// More skills than a slash menu can usefully list.
const MAX_SKILLS: usize = 256;
/// The longest skill name or path kept; Codex's own are far shorter.
const MAX_FIELD: usize = 4096;

/// An enabled skill the slash menu offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Skill {
    name: String,
    path: String,
}

impl Bridge {
    /// Asks Codex for the skills of the thread's folder. `reload` reads them
    /// from disk again, as `skills/changed` asks.
    pub(super) fn list_skills(&mut self, reload: bool) -> Out {
        let params = json!({"cwds": [self.cwd], "forceReload": reload});
        self.call("skills/list", params, Pending::Skills)
    }

    /// Keeps the enabled skills of `listed` and offers them as commands.
    /// Without a list, as from a Codex too old to have one, nothing changes.
    pub(super) fn skills_listed(&mut self, listed: Result<Value, String>) -> Vec<Out> {
        let Ok(listed) = listed else {
            return Vec::new();
        };
        let Some(entries) = listed.get("data").and_then(Value::as_array) else {
            return Vec::new();
        };
        let entry = entries
            .iter()
            .find(|entry| entry.get("cwd").and_then(Value::as_str) == Some(self.cwd.as_str()))
            .or_else(|| entries.first());
        let skills = entry
            .and_then(|entry| entry.get("skills"))
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let mut commands = Vec::new();
        self.skills.clear();
        for skill in skills {
            if self.skills.len() == MAX_SKILLS {
                break;
            }
            let text = |key: &str| skill.get(key).and_then(Value::as_str);
            let (Some(name), Some(path)) = (text("name"), text("path")) else {
                continue;
            };
            if skill.get("enabled") == Some(&Value::Bool(false))
                || !usable_name(name)
                || path.is_empty()
                || path.len() > MAX_FIELD
                || self.skills.iter().any(|known| known.name == name)
            {
                continue;
            }
            let description = skill
                .pointer("/interface/shortDescription")
                .and_then(Value::as_str)
                .or_else(|| text("description"))
                .map(items::bounded_text)
                .unwrap_or_default();
            commands.push(wire::AvailableCommand::new(name, description));
            self.skills.push(Skill {
                name: name.to_owned(),
                path: path.to_owned(),
            });
        }
        vec![out::update(
            self.session(),
            wire::SessionUpdate::AvailableCommandsUpdate(wire::AvailableCommandsUpdate::new(
                commands,
            )),
        )]
    }

    /// Rewrites a prompt whose words start with `/name` of a listed skill
    /// as Codex invokes one: `$name` in the text, and the skill as an item.
    /// Sheprd's context note and a handoff can come before the person's
    /// words, so the first text item that names a skill is the command.
    pub(super) fn invoke_skill(&self, input: &mut Vec<Value>) {
        let found = input.iter().enumerate().find_map(|(index, item)| {
            if item.get("type").and_then(Value::as_str) != Some("text") {
                return None;
            }
            let text = item.get("text").and_then(Value::as_str)?;
            let (skill, rest) = self.skill_named(text)?;
            Some((index, format!("${}{rest}", skill.name), skill))
        });
        let Some((index, text, skill)) = found else {
            return;
        };
        let item = json!({"type": "skill", "name": skill.name, "path": skill.path});
        input[index]["text"] = json!(text);
        input.push(item);
    }

    /// The listed skill `text` starts with as `/name`, and what follows it.
    fn skill_named<'a>(&self, text: &'a str) -> Option<(&Skill, &'a str)> {
        let named = text.strip_prefix('/')?;
        let end = named.find(char::is_whitespace).unwrap_or(named.len());
        let (name, rest) = named.split_at(end);
        self.skills
            .iter()
            .find(|skill| skill.name == name)
            .map(|skill| (skill, rest))
    }
}

/// A name the composer can type after `/` and find again: one word.
fn usable_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= MAX_FIELD && !name.chars().any(char::is_whitespace)
}
