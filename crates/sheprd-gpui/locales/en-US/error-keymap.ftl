# Keybindings that could not be used. keybindings and pane_keys are config
# tables; cmd, ctrl, alt, and fn are modifier key names. $keystroke is a key
# as the config writes it, quoted, such as "cmd-t". $command is a command's
# config name, such as new_tab.

# prefix- starts a prefix chord in the config.
error-keymap-chord-without-key = keybindings.{ $command }: prefix- needs the key typed after the prefix
# $first and $second are command names.
error-keymap-duplicate-keystroke = keybindings: { $keystroke } is bound to both { $first } and { $second }
error-keymap-duplicate-pane-key = pane_keys: { $keystroke } is listed twice
error-keymap-empty-pane-key-text = pane_keys.{ $keystroke }: text: needs something to send
error-keymap-invalid-keystroke = keybindings.{ $command }: invalid keystroke { $keystroke }
error-keymap-invalid-pane-key = pane_keys: invalid keystroke { $keystroke }
error-keymap-keystroke-without-modifier = keybindings.{ $command }: { $keystroke } needs a cmd, ctrl, alt, or fn modifier so typing still reaches the terminal
error-keymap-pane-key-bound = pane_keys: { $keystroke } is also bound to keybindings.{ $command }
# $limit is a size in bytes.
error-keymap-pane-key-text-too-long = pane_keys.{ $keystroke }: text may be at most { $limit } bytes
error-keymap-pane-key-without-modifier = pane_keys: { $keystroke } needs a cmd, ctrl, alt, or fn modifier so typing still reaches the terminal
error-keymap-too-many-keystrokes = keybindings.{ $command } must list at most 8 keystrokes
# $limit is the most keys the table may list.
error-keymap-too-many-pane-keys = pane_keys must list at most { $limit } keystrokes
error-keymap-unknown-keybinding = keybindings.{ $command } is not a command; see the keybindings list in config-gpui.toml
# $from is the key pressed and $to the key a pane would be sent, both quoted.
error-keymap-unsendable-pane-key = pane_keys.{ $from }: a pane cannot receive { $to }

# [sequences] is a config table: each named entry runs several steps from
# one key. $name is a sequence's name, such as claude. text: starts a step
# that types text.
# $first and $second are sequence names.
error-keymap-duplicate-sequence-key = sequences: { $keystroke } is bound to both { $first } and { $second }
error-keymap-empty-sequence = sequences.{ $name }: run needs at least one step
error-keymap-empty-sequence-text = sequences.{ $name }: text: needs something to type
error-keymap-invalid-sequence-key = sequences.{ $name }: invalid keystroke { $keystroke }
# prefix- starts a prefix chord in the config.
error-keymap-sequence-chord = sequences.{ $name }: { $keystroke } is a prefix- chord; a sequence needs a direct keystroke
# $owner is a command's config name, pane_keys, or sequences.
error-keymap-sequence-key-bound = sequences.{ $name }: { $keystroke } is already bound to { $owner }
error-keymap-sequence-key-without-modifier = sequences.{ $name }: { $keystroke } needs a cmd, ctrl, alt, or fn modifier so typing still reaches the terminal
# $limit is a size in bytes.
error-keymap-sequence-text-too-long = sequences.{ $name }: text may be at most { $limit } bytes
error-keymap-too-many-sequence-keys = sequences.{ $name } must list at most 8 keystrokes
# $limit is the most entries the table may have.
error-keymap-too-many-sequences = sequences must list at most { $limit } sequences
# $limit is the most steps one sequence may run.
error-keymap-too-many-steps = sequences.{ $name } must run at most { $limit } steps
# $step is the step as written, quoted.
error-keymap-unknown-sequence-step = sequences.{ $name }: { $step } is neither a command nor text:

# The keybindings a host publishes. [keys] is a table in them.
error-keymap-daemon-missing = the host did not publish its keybindings
error-keymap-daemon-no-keys = the host's keybindings have no [keys] table
# $error is the TOML parser's text.
error-keymap-daemon-parse = the host's keybindings are not valid TOML: { $error }
# $max is a size in bytes.
error-keymap-daemon-too-large = the host's keybindings exceed { $max } bytes
