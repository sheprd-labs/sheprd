use super::*;
use sheprd_chat_protocol::{ConfigOption, OptionKind, OptionValue, Setting, Transcript};

#[test]
fn the_new_chat_copies_the_model_choice_only() {
    let mut transcript = Transcript::new("Codex");
    transcript.options = [
        (OptionCategory::Model, "model", "gpt-6.2-sol"),
        (OptionCategory::ThoughtLevel, "reasoning", "high"),
    ]
    .into_iter()
    .map(|(category, id, current)| ConfigOption {
        category,
        description: None,
        id: id.into(),
        kind: OptionKind::Select {
            choices: Vec::new(),
            current: current.into(),
        },
        name: id.into(),
    })
    .collect();
    let LastPromptModel(agent, settings) = model_only(Agent::Codex, &transcript);
    assert_eq!(agent, Agent::Codex);
    assert_eq!(
        settings.options,
        [Setting {
            id: "model".into(),
            value: OptionValue::Choice {
                id: "gpt-6.2-sol".into()
            },
        }]
    );
    assert!(!settings.auto_accept);
}
