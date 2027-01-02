# Skills across computers

Open Settings → Agents & chat → Skills or run **sheprd ui settings skills**.
The source is this computer’s ~/.agents/skills folder. The other computers
are enabled SSH targets in this window. Duplicate sessions share one target.
Use a macOS or Linux desktop. Each SSH host needs Sheprd’s remote control (`sheprd-remote-control`).
Opening the page reads inventories. Press Refresh after editing files or changing hosts.

- **Skills** shows where an individual skill is available.
- **Hosts** shows what needs attention on a computer. Search includes ready
  items. Details lets you switch between views.
- **Sync** opens a review for the selected skill or host. The review covers
  the entire selection even during a search. Check the file list for private
  data. Missing skills start selected. Different copies start unchecked,
  since either computer could have the newer version.
- **Apply** sends only checked folders. Each copy is independent. Sheprd
  verifies the source and destination again and keeps the previous folder
  under `~/.agents/.sheprd-backups` on that host. If the skills directory is
  a separate mount, backups stay under `~/.agents/skills/.sheprd-backups`
  so the rename stays on one filesystem. If an edit invalidates the
  review, refresh and compare before trying again. Backups stay until you
  remove them. Closing the window cancels outstanding work.
  Each scan or folder transfer has a one-minute deadline.

If an update stops between renames, Sheprd pauses sync for that host. Look
in the backup directory’s `.pending/` folder shown in the error. If the
active folder is missing, move the original back into `~/.agents/skills/`.
If both exist, compare them first and move the pending folder to a safe
backup location outside `.pending`. Refresh once the pending directory is
empty. Sheprd never chooses between those versions for you.

Temporary copies live under `~/.agents/skills/.sheprd-backups/.incoming-*`.
A hard interruption can leave a temporary copy there. It does not count
toward the catalog limit or prevent recovery. Once all transfers have
stopped, you can inspect and remove leftover temporary copies.

Ready means the folder matches, including executable bits. For bloodshot-short
Sheprd also checks for macOS, FFmpeg, ffprobe, rsync, and an executable
scripts/bloodshot in the BLOODSHOT checkout or ~/code/bloodshot. The host's
noninteractive shell can have a different PATH from a terminal. Sheprd never
runs skill scripts or installs dependencies. Start a new agent session if
an existing one has cached its skills.

Sheprd's own skills (herdr-gpui-browser, herdr-automations, herdr-mods and
sheprd-review-services) are listed for every computer, this one included, even
where they are missing. Their text names each computer's commands, so **Sync**
installs them there rather than copying this computer's folder, into every
directory an agent on that computer reads. Installing one here also brings them
back after an earlier removal. Sheprd installs them on its own too: see
[`[agent_skill]`](../crates/sheprd-gpui/config-gpui.example.toml).

Only user folders containing SKILL.md are copied. Sheprd-managed files
are never copied or replaced by a copy. Repository
and plugin directories are outside this catalog. Copies are one way and on demand.
A remote-only skill stays on that computer. Each inventory allows 512 folders,
64 MiB and 16,384 entries in total. A single folder allows 256 files,
1,024 entries including directories, and 4 MiB. A full inventory prevents
additional copies that would put it over a limit. Links, special files,
hidden paths, common private key files and unsupported names block a copy.
A local `.installed-by-app` marker stays local. A destination protected by
such a marker cannot be replaced.
