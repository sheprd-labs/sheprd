# Settings > Configuration > Config file: the person's own settings file,
# config-gpui.local.toml, edited as text. TOML is the file's format.

config-file-section = Config file
config-file-lead = Every setting, as text. Changes apply when you save.
config-file-search = editor, raw, toml, text, advanced, check, errors
# In the find field. link_previews is a setting's name; keep it as written.
config-file-find = Find a key, such as link_previews
config-file-find-none = Not in this file
# What a screen reader calls the large text field.
config-file-text = Config file text

# Under a line of the file, saying what is wrong with it.
# $error is the TOML parser's message, in English.
config-file-syntax = This is not valid TOML: { $error }
# $error says what is wrong with the value.
config-file-refused = Sheprd can't use this value: { $error }
# Shown instead for a hidden password or token, which the reason may quote.
config-file-refused-hidden = Sheprd can't use this value
config-file-quoted-number = This needs a number, without quotes.
config-file-quoted-switch = This needs true or false, without quotes.
config-file-unquoted = This needs quotes around it.
config-file-unknown = No such setting.
# $name is the setting's name in the file.
config-file-unknown-meant = No such setting. Did you mean { $name }?
# A button that makes the change the message suggests.
config-file-fix = Fix

# The line under the text. $errors and $warnings count the problems.
config-file-problems =
    { $errors ->
        [0] { $warnings ->
            [0] No problems
            [one] { $warnings } warning
           *[other] { $warnings } warnings
        }
        [one] { $warnings ->
            [0] { $errors } error. Fix it to save.
            [one] { $errors } error, { $warnings } warning. Fix the error to save.
           *[other] { $errors } error, { $warnings } warnings. Fix the error to save.
        }
       *[other] { $warnings ->
            [0] { $errors } errors. Fix them to save.
            [one] { $errors } errors, { $warnings } warning. Fix the errors to save.
           *[other] { $errors } errors, { $warnings } warnings. Fix the errors to save.
        }
    }
config-file-checking = Checking…
config-file-saving = Saving…
config-file-save = Save
config-file-undo = Undo changes
config-file-show-secrets = Show passwords and tokens
config-file-hide-secrets = Hide passwords and tokens
# A button beside what the setting at the cursor does: takes the setting out
# of the file, so Sheprd's own choice applies.
config-file-use-default = Use the default
config-file-unsaved = Unsaved changes

config-file-loading = Opening the file…
# $error says why.
config-file-unreadable = Could not open the file: { $error }
config-file-too-large = This file is too large to edit here. Open it in an editor instead.
config-file-retry = Try again

# Above the text, when another app or window saved the file meanwhile.
config-file-elsewhere = The file changed while you were editing it.
# Two buttons: take the file as it is now and drop the edits, or go on with
# the edits, which replace the file when saved.
config-file-elsewhere-load = Use the new version
config-file-elsewhere-keep = Keep mine
