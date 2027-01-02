//! Bound the work each helper response can cause before it reaches GPUI.
//! Never rewrite a destination to make it eligible for selection or consent.
use super::{Error, Snapshot, safe_identity};
use sheprd_client::providers::{MAX_FALLBACKS, Model, Provider};
use std::collections::HashSet;

// The wire limit bounds total bytes but not widget counts or repeated copies.
const MAX_ROWS: usize = 256;
const MAX_FIELD: usize = 4096;

pub(super) struct Catalog {
    pub snapshot: Snapshot,
    pub blocked: HashSet<String>,
    pub hidden: bool,
}

fn displayable(value: &str) -> bool {
    value.len() <= MAX_FIELD && safe_identity(value)
}

impl Catalog {
    pub fn prepare(mut snapshot: Snapshot) -> Result<Self, Error> {
        if snapshot.catalog.len() > MAX_ROWS
            || snapshot.providers.len() > MAX_ROWS
            || snapshot.imports.len() > MAX_ROWS
            || snapshot.local.as_ref().is_some_and(|state| {
                state.backends.len() > MAX_ROWS
                    || state.results.len() > MAX_ROWS
                    || state.models.len() > MAX_ROWS
                    || state.suggestions.len() > MAX_ROWS
            })
        {
            return Err(Error::Limit);
        }
        let mut hidden = false;
        let mut filter = |valid: bool| {
            hidden |= !valid;
            valid
        };
        snapshot.catalog.retain(|p| {
            filter(displayable(&p.name) && displayable(&p.endpoint) && p.kind.len() <= MAX_FIELD)
        });
        snapshot
            .imports
            .retain(|s| filter(displayable(&s.label) && displayable(&s.audience)));
        if let Some(state) = &mut snapshot.local {
            state.backends.retain(|b| filter(displayable(b)));
            state.results.retain(|r| filter(displayable(&r.id)));
            state.models.retain(|m| {
                filter(displayable(&m.name) && displayable(&m.id) && displayable(&m.backend))
            });
            state.suggestions.retain(|m| {
                filter(displayable(&m.name) && displayable(&m.id) && displayable(&m.backend))
            });
        }
        let mut blocked = HashSet::new();
        let mut ids = HashSet::new();
        for p in &mut snapshot.providers {
            if p.id.len() > MAX_FIELD || !ids.insert(&p.id) {
                return Err(Error::Incompatible);
            }
            // A malicious discovered ID must not lock the user out of the
            // account that supplied it. Drop just that model from the picker.
            p.models.retain(|m| {
                filter(
                    displayable(&m.id)
                        && m.choice.len() <= MAX_FIELD
                        && m.tuning.fallbacks.len() <= MAX_FALLBACKS,
                )
            });
            if !displayable(&p.alias)
                || !displayable(&p.endpoint)
                || p.kind.len() > MAX_FIELD
                || !p.manual.iter().all(|id| displayable(id))
            {
                p.ready = false;
                p.models.clear();
                p.manual.clear();
                p.alias = escaped(&p.alias);
                p.endpoint = escaped(&p.endpoint);
                blocked.insert(p.id.clone());
            }
        }
        Ok(Self {
            snapshot,
            blocked,
            hidden,
        })
    }
}

// Only used on a removal-only row. Make direction marks visible as code points.
fn escaped(value: &str) -> String {
    value
        .chars()
        .take(MAX_FIELD)
        .flat_map(char::escape_debug)
        .collect()
}

pub(super) fn destination<'a>(
    saved: &'a Snapshot,
    choice: &str,
) -> Option<(&'a Provider, &'a Model)> {
    let mut matches = saved.providers.iter().flat_map(|p| {
        p.models
            .iter()
            .filter(|m| m.choice == choice)
            .map(move |m| (p, m))
    });
    let result = matches.next()?;
    matches.next().is_none().then_some(result)
}
