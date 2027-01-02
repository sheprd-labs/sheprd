//! Telling a core whose holder stopped answering from a healthy one. The
//! core still lists its terminals then, but names no program in any of them,
//! so no chat is recognised, and every start fails.

use crate::{
    Core, Result,
    wire::{Run, Terminal, TerminalState},
};

/// Whether `terminals` look like those of a core cut off from its holder:
/// some run here, and the core names the program in front of none. Only a
/// hint, as a core that just started has yet to name them: [`confirm`] it.
pub fn suspected(terminals: &[Terminal]) -> bool {
    // A terminal on a machine this core added (`box/t7`) has its own holder.
    let mut live = terminals
        .iter()
        .filter(|terminal| {
            terminal.state == TerminalState::Live
                && terminal.pid.is_some()
                && !terminal.address.contains('/')
        })
        .peekable();
    live.peek().is_some() && live.all(|terminal| terminal.foreground.is_none())
}

/// Whether `core`'s holder is stuck, by starting a program that ends at
/// once: true only when the core itself says the holder did not answer.
/// Any other failure is an error, never a verdict. Blocking, for up to
/// twenty seconds when it is stuck.
pub fn confirm(core: &Core) -> Result<bool> {
    let argv = ["/bin/sh", "-c", ":"].map(str::to_owned);
    match core.run(&Run {
        argv: &argv,
        ..Run::default()
    }) {
        Ok(_) => Ok(false),
        Err(error) if error.stalled_holder() => Ok(true),
        Err(error) => Err(error),
    }
}
