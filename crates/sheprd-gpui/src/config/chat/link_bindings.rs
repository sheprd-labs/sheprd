use std::collections::BTreeMap;

use gpui::Modifiers;
use serde::{Deserialize, Deserializer, de::Error as _};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LinkCommand {
    SplitIfNeeded,
    NewBrowserTab,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LinkBindings(Vec<(Modifiers, Vec<LinkCommand>)>);

impl LinkBindings {
    pub(crate) fn commands(&self, modifiers: Modifiers) -> Option<Vec<LinkCommand>> {
        self.0
            .iter()
            .find(|(bound, commands)| *bound == modifiers && !commands.is_empty())
            .map(|(_, commands)| commands.clone())
    }
}

impl<'de> Deserialize<'de> for LinkBindings {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let bindings = BTreeMap::<String, Vec<LinkCommand>>::deserialize(deserializer)?;
        let mut clicks = Vec::new();
        for (gesture, commands) in bindings {
            let stroke = crate::keymap::parse_keystroke(&gesture)
                .ok()
                .filter(|stroke| stroke.key == "click")
                .ok_or_else(|| D::Error::custom(format!("{gesture:?} must name a click")))?;
            if clicks.iter().any(|(bound, _)| *bound == stroke.modifiers) {
                return Err(D::Error::custom(format!(
                    "{gesture:?} repeats a click binding"
                )));
            }
            if !matches!(
                commands.as_slice(),
                [] | [LinkCommand::NewBrowserTab]
                    | [LinkCommand::SplitIfNeeded, LinkCommand::NewBrowserTab]
            ) {
                return Err(D::Error::custom(
                    "A web link stack must open a new browser tab, optionally after splitting",
                ));
            }
            clicks.push((stroke.modifiers, commands));
        }
        Ok(Self(clicks))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_chat_link_bindings() {
        for source in [
            "alt-t = []",
            r#"alt-click = ["split_if_needed"]"#,
            r#"alt-click = ["new_browser_tab", "split_if_needed"]"#,
            r#"alt-click = ["unknown_command"]"#,
            "alt-shift-click = []\nshift-alt-click = []",
        ] {
            assert!(toml::from_str::<LinkBindings>(source).is_err(), "{source}");
        }
    }
}
