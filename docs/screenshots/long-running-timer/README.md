# Long-running turn timer alerts (> 20m)

Red alerts for agent turns that run past 20 minutes: a tinted red stopwatch pill
in the chat working row, a red stopwatch `ChatMark` across the worktree list,
agents list, and tabs, and a subtle red row wash with an inline red duration
pill on overdue worktrees.

- [Light](light.png)
- [Dark](dark.png)

Build the fixture with:

```sh
cargo build --locked -p sheprd-gpui --bin sheprd --features integration-test,mockup
```

Run it with `HERDR_TEST_RICH_CHAT=long-running`,
`HERDR_TEST_RICH_CHAT_CAPTURE=/absolute/output.png`, and `--sidebar-test`, and
`HERDR_TEST_RICH_CHAT_THEME=light` for the light capture. Use private `HOME`,
`XDG_CONFIG_HOME`, `XDG_STATE_HOME`, `XDG_CACHE_HOME`, `XDG_DATA_HOME`, and
`HERDR_CONFIG_PATH` when capturing. Captures were resized to 1600 px wide.
