//! Codex reports cumulative thread usage and the context of its last generation.
//! A prompt can span several generations, including identical ones around a tool.

use acp::v1 as wire;
use serde_json::{Value, json};
use sheprd_chat_protocol::Tokens;

use super::{Bridge, Out, out};

#[derive(Debug, Default)]
enum Baseline {
    #[default]
    Unknown,
    Prior(Tokens),
    Observed(Tokens),
}

impl Baseline {
    fn counts(&self) -> Option<Tokens> {
        match self {
            Self::Unknown => None,
            Self::Prior(n) | Self::Observed(n) => Some(*n),
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct Usage {
    baseline: Baseline,
    prompt: Option<Tokens>,
    last: Option<Tokens>,
    provisional: Option<Tokens>,
}

impl Usage {
    pub(super) fn open(fresh: bool) -> Self {
        Self {
            baseline: if fresh {
                Baseline::Prior(Tokens::default())
            } else {
                Baseline::Unknown
            },
            ..Self::default()
        }
    }

    pub(super) fn start_prompt(&mut self) {
        self.prompt = None;
        self.last = None;
        self.provisional = None;
    }

    fn record(&mut self, usage: &Value, running: bool) {
        let total = counts(&usage["total"]);
        if !running {
            // Resume can replay the previous turn before the new turn starts.
            if let Some(total) = total
                && self
                    .baseline
                    .counts()
                    .is_none_or(|prev| total.total >= prev.total)
            {
                self.baseline = Baseline::Prior(total);
            }
            return;
        }
        let last = counts(&usage["last"]);
        let Some(now) = total else {
            // Without a cumulative counter two identical generations cannot
            // be distinguished from a replay. A later total can resolve this.
            if let Some(n) = last
                && self.last != last
            {
                add(&mut self.provisional, n);
                self.last = last;
            }
            return;
        };

        let prior_last = self.last;
        self.last = last;
        let previous = self.baseline.counts();
        self.baseline = Baseline::Observed(now);
        if let Some(before) = previous {
            // Compaction can change 'last' to a context estimate while
            // leaving the cumulative counters unchanged.
            if now.total == before.total {
                return;
            }
            if let Some(delta) = difference(now, before) {
                self.provisional = None;
                add(&mut self.prompt, delta);
                return;
            }
        }

        // No known baseline on a fork/resume, or the counters reset. Only
        // the last generation is safe to attribute to this prompt.
        let repeated = self.provisional.is_some() && last == prior_last;
        self.commit_provisional();
        if !repeated && let Some(n) = last.filter(|n| n.total <= now.total) {
            add(&mut self.prompt, n);
        }
    }

    fn commit_provisional(&mut self) {
        if let Some(n) = self.provisional.take() {
            add(&mut self.prompt, n);
        }
    }

    pub(super) fn finish_prompt(&mut self) -> Option<Value> {
        // A missing final counter must not spill usage into the next turn.
        // An unchanged total still confirms the baseline after compaction.
        self.baseline = match self.baseline {
            Baseline::Observed(n) if self.provisional.is_none() => Baseline::Prior(n),
            _ => Baseline::Unknown,
        };
        self.commit_provisional();
        let n = self.prompt.take()?;
        Some(json!({
            "inputTokens": n.input, "cachedReadTokens": n.cached,
            "outputTokens": n.output, "thoughtTokens": n.thought,
            "totalTokens": n.total,
        }))
    }
}

impl Bridge {
    pub(super) fn usage_update(&mut self, params: &Value) -> Vec<Out> {
        if let (Some(active), Some(turn)) = (&self.turn, params["turnId"].as_str())
            && active != turn
        {
            return Vec::new();
        }
        let usage = &params["tokenUsage"];
        self.usage
            .record(usage, self.prompt.is_some() && self.turn.is_some());

        let last = &usage["last"];
        let used = last["inputTokens"]
            .as_u64()
            .zip(last["outputTokens"].as_u64())
            .map(|(input, output)| input.saturating_add(output))
            .filter(|&size| size > 0)
            .or_else(|| last["totalTokens"].as_u64());
        let (Some(used), Some(size)) = (used, usage["modelContextWindow"].as_u64()) else {
            return Vec::new();
        };
        vec![out::update(
            self.session(),
            wire::SessionUpdate::UsageUpdate(wire::UsageUpdate::new(used, size)),
        )]
    }
}

fn counts(value: &Value) -> Option<Tokens> {
    let input = value["inputTokens"].as_u64()?;
    let output = value["outputTokens"].as_u64()?;
    let total = value["totalTokens"]
        .as_u64()
        .unwrap_or_else(|| input.saturating_add(output));
    // A compacted context can have an estimated size but no input or output.
    if input == 0 && output == 0 && total != 0 {
        return None;
    }
    let cached = value["cachedInputTokens"].as_u64().unwrap_or(0).min(input);
    Some(Tokens {
        input: input - cached,
        cached,
        output,
        thought: value["reasoningOutputTokens"]
            .as_u64()
            .unwrap_or(0)
            .min(output),
        total,
    })
}

/// Any regressing counter makes the difference unreliable (e.g. a reset).
fn difference(now: Tokens, before: Tokens) -> Option<Tokens> {
    Some(Tokens {
        input: now.input.checked_sub(before.input)?,
        output: now.output.checked_sub(before.output)?,
        cached: now.cached.checked_sub(before.cached)?,
        thought: now.thought.checked_sub(before.thought)?,
        total: now.total.checked_sub(before.total)?,
    })
}

fn add(sum: &mut Option<Tokens>, n: Tokens) {
    let sum = sum.get_or_insert_default();
    sum.input = sum.input.saturating_add(n.input);
    sum.output = sum.output.saturating_add(n.output);
    sum.cached = sum.cached.saturating_add(n.cached);
    sum.thought = sum.thought.saturating_add(n.thought);
    sum.total = sum.total.saturating_add(n.total);
}
