//! Server-sent events, read one event at a time from a blocking body.

use std::io::{BufRead, Read};

use crate::{Error, Result};

/// The largest event kept; a model's whole reply item can arrive in one.
const EVENT_LIMIT: usize = 16 * 1024 * 1024;
/// The longest line read before giving up on a stream.
const LINE_LIMIT: u64 = EVENT_LIMIT as u64;

/// One event: its `event:` name, if any, and its `data:` lines joined.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct SseEvent {
    pub name: Option<String>,
    pub data: String,
}

/// Reads events from `reader`.
pub(crate) struct Events<R> {
    reader: R,
    line: Vec<u8>,
}

impl<R: BufRead> Events<R> {
    pub(crate) fn new(reader: R) -> Self {
        Self {
            reader,
            line: Vec::new(),
        }
    }

    /// The next event, or `None` at the end of the stream.
    pub(crate) fn next_event(&mut self) -> Result<Option<SseEvent>> {
        let mut event = SseEvent::default();
        let mut started = false;
        let mut has_data = false;
        loop {
            self.line.clear();
            let read = (&mut self.reader)
                .take(LINE_LIMIT + 1)
                .read_until(b'\n', &mut self.line)?;
            if read == 0 {
                return Ok(started.then_some(event));
            }
            if self.line.len() as u64 > LINE_LIMIT {
                return Err(Error::TooLarge);
            }
            let line = String::from_utf8_lossy(&self.line);
            let line = line.trim_end_matches(['\n', '\r']);
            if line.is_empty() {
                if started {
                    return Ok(Some(event));
                }
                continue;
            }
            if line.starts_with(':') {
                continue;
            }
            let (field, value) = line.split_once(':').unwrap_or((line, ""));
            let value = value.strip_prefix(' ').unwrap_or(value);
            match field {
                "event" => {
                    event.name = Some(value.to_owned());
                    started = true;
                }
                "data" => {
                    if has_data {
                        event.data.push('\n');
                    }
                    if event.data.len() + value.len() > EVENT_LIMIT {
                        return Err(Error::TooLarge);
                    }
                    event.data.push_str(value);
                    has_data = true;
                    started = true;
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests;
