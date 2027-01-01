# Sheprd's own agent harness: plan

Status: phase 1 core built, 2026-12-31: the `sheprd-harness` crate (ChatGPT
sign-in, Responses streaming, the turn loop, file/search/shell tools, modes
and permissions) and `sheprd-acp builtin` (`login`, `status`, `logout`, a
chat, and `serve`, its ACP server). Not yet: a Settings > Accounts page, the
`sheprd` entry in the agent picker (the agent table lives in moonkit), Codex
sharing the sign-in, and phases 2 onward. Nothing has run against OpenAI's
live service yet.

## Goal

Add a built-in agent, named `sheprd`, with its own agent loop and its own
tools. It calls model APIs directly, and people sign in with the provider's
own OAuth flow instead of pasting keys where the provider allows it.
ChatGPT comes first. The harness sits beside the existing ACP and translated
agents and does not replace them.

## Which providers, and how

Rule: only use a subscription sign-in when the provider's terms allow it for
third-party tools. Never reuse another product's tokens: no reading
`~/.codex/auth.json`, no Claude Code keychain item, no Gemini CLI login.

| Provider | Sign-in | Status (checked 2026-11-28) |
|---|---|---|
| ChatGPT (Plus/Pro) | official "Sign in with ChatGPT": PKCE on `127.0.0.1` loopback, public Responses API | allowed for open-source and local apps ([cookbook](https://developers.openai.com/cookbook/articles/sign-in-with-chatgpt)); commercial apps use the [interest form](https://openai.com/form/sign-in-with-chatgpt-interest/) |
| OpenRouter | official OAuth PKCE, which returns a user API key | allowed, built for apps ([docs](https://openrouter.ai/docs/guides/overview/auth/oauth)) |
| OpenAI API, any OpenAI-compatible endpoint | API key | allowed |
| GitHub Copilot | device flow | partner-only ([OpenCode partnership](https://github.blog/changelog/2026-01-16-github-copilot-now-supports-opencode/)); needs GitHub's approval, so do not ship without it |
| Kimi Code, Z.ai GLM, MiniMax, Qwen coding plans | device flow or plan token | terms not checked; check each one before adding it |
| Google Gemini / Antigravity sign-in | none | third-party use breaks Google's terms and gets accounts suspended; AI Studio API key or Vertex only |
| Claude (any) | none in the harness | Anthropic forbids subscription tokens outside Claude Code; Claude stays on the `claude/` translator (ACP) |

### ChatGPT through Codex

The OpenAI sign-in has a documented way to share tokens with Codex app-server
([page](https://developers.openai.com/siwc/token-sharing-open-source/codex-app-server)):
the app signs in itself and starts `codex app-server` with `ACCESS_TOKEN` in its
environment. Codex then calls `/v1/responses` with no separate Codex sign-in.
Sheprd uses one ChatGPT sign-in for both paths:

1. **Sheprd harness:** calls `/v1/responses` (`store: false`, `stream: true`)
   with the access token.
2. **Codex chats:** the existing `codex/` translator passes the same token as
   `ACCESS_TOKEN` and resumes with `thread/resume` after a refresh. People who
   already use `codex login` keep it; this is only an option.

Flow details from OpenAI's docs:
- The first authorize uses `client_id=dynamic_agent_client`. The callback
  returns an issued client ID, which is stored and reused.
- Scopes: `openid profile email offline_access resource.invoke
  chatgpt.tokens.use.direct`.
- Redirect `http://127.0.0.1:<port>/auth/callback`; only the port may change.
- The refresh token rotates on every refresh, so the access token, expiry,
  scopes and refresh token are replaced together.
- Each install has its own persistent host ID.
- Tokens are stored in `sheprd-credentials` (Keychain; `0600` file fallback).
- Usage comes out of the plan's Codex allowance, with a per-app cap the person
  sets in ChatGPT settings. When the limit is hit, show the error and do not
  fall back to an API key on our own.

## Shape

```
GUI / iOS ──attach socket──▶ sheprd-acp session (unchanged)
                                   │ Reach::Acp (stdio)
                                   ▼
                     sheprd-acp harness   ◀── new subcommand
                                   │
                         sheprd-harness (new lib crate)
              ┌──────────────┬─────────┴───────┬────────────┐
            auth          providers         loop          tools
       OAuth PKCE,     openai-responses,  turns,        fs, shell, web,
       device flow,    openai-compat      compaction,   MCP client,
       refresh                            permissions   Sheprd-native
```

- **ACP on stdio.** The harness runs as `sheprd-acp harness` and speaks ACP,
  so `Reach::Acp` and the whole session (transcript, threads, handoff, steering,
  phone) work unchanged, and `Start` needs no refactor.
- **New crate `sheprd-harness`** (library, no GPUI). It holds auth, providers,
  the loop and the tools. The loop is testable with a scripted fake provider.
- **The sign-in UI lives in Sheprd, not the harness.** Settings > Accounts runs
  the browser flow: it opens the authorize URL, the loopback listener takes the
  callback, and the token is saved. The harness only reads and refreshes
  tokens. The phone starts a sign-in on the desktop and shows the result there.
- **No Tokio** (engineering guide). Use blocking `ureq` 3 (already a workspace
  dependency) with an SSE reader on worker threads, and crossbeam, as
  `sheprd-t3` does. Tool calls in one turn run in parallel on scoped threads.
  Cancel with a flag checked between chunks, then close the body.

## Taken from Moltis

Moltis (`~/code/moltis`, MIT, ours) is the reference. Copy file by file and
adapt; do not depend on its crates (they pull in `moltis-config`, metrics and
sqlx).

| Moltis | Use |
|---|---|
| `agents/src/model/stream.rs` `LlmProvider`, `StreamEvent` | provider trait and stream events |
| `agents/src/model/{chat,types,convert}.rs` | neutral message model with a provider `metadata` map (for example OpenAI reasoning items) |
| `providers/src/openai/`, `openai_compat/` | Responses API and Chat Completions; tool schema normalization, strict mode |
| `providers/src/model_capabilities.rs`, catalogs | capabilities, static catalog plus `/models` discovery |
| `oauth/` (`pkce.rs`, `callback_server.rs`, `device_flow.rs`) | PKCE and loopback flow; device flow for later providers |
| `agents/src/runner/streaming.rs` | loop: stream, collect tool calls, run them, append, repeat; retries, malformed-call reprompt |
| `agents/src/{json_repair,tool_arg_validator,tool_loop_detector}.rs` | robustness |
| runner context budget, `chat/src/compaction_run/` | tool-result budget, then summary compaction |
| `tools/src/fs/`, `exec.rs`, `web_fetch.rs`, `ssrf.rs`, `approval.rs` | built-in tools and dangerous-command checks |

Do not copy `openai_codex.rs` (it calls the private `chatgpt.com/backend-api/codex`
and can reuse the Codex CLI login, which this plan rules out), Anthropic,
Gemini CLI auth, sessions/SQLite, gateway, WASM, sandboxes or local GGUF.

## Tools

- `Read`, `Write`, `Edit`, `MultiEdit`, `Glob`, `Grep` (honour `.gitignore`).
- `Bash`, with a live terminal (`ToolContent::Terminal`). Background runs
  appear as an `Activity` that can be stopped.
- `WebFetch` with an SSRF guard.
- `TodoWrite`, shown through `Change::Plan`.
- `Task` sub-agent (`ToolKind::Subagent`; child steps carry `parent`).
- MCP client (new; `sheprd-mcp` is server-only). It loads `sheprd-thread`,
  `sheprd mcp`, and the user's servers.
- Sheprd-native tools for panes, browser tabs, memory, PRs and machines.

All of these map onto existing protocol types, so v1 needs no protocol change.

## Permissions and modes

- ACP `session/request_permission` drives Sheprd's existing prompt and
  auto-accept.
- Modes: `default` (ask before writes and shell), `accept-edits`, `plan`
  (read-only), `bypass`.
- Dangerous commands always ask.
- Writes stay inside the workspace unless approved.

## Accounts, models, usage

- Config: `[harness]` default account and model.
  `[harness.providers.<id>]` sets `kind = openai | openai-compat`, `base_url`,
  `auth = oauth | key`. This covers proxies, Azure, LiteLLM and local servers
  (Ollama, LM Studio).
- Models and reasoning effort reach the phone as the existing `ConfigOption`s.
- `Change::Usage` reports tokens per turn. The plan allowance shown comes from
  `sheprd-usage`'s OpenAI provider.

## Sessions and resume

The harness keeps the provider-shaped history as JSONL in the thread directory
and supports ACP `session/load`. Switching model inside `sheprd` re-renders
the neutral history. Switching to another agent (for example Claude) uses the
existing handoff.

## Phases

1. **ChatGPT sign-in and core loop.** Settings > Accounts with the OpenAI PKCE
   flow and token refresh. Add the `sheprd-harness` crate, Responses streaming,
   the loop, the fs tools and `Bash`, and permissions. Add the `sheprd-acp
   harness` command and the `sheprd` agent entry. *Done when: a chat signed in
   with ChatGPT edits a file in a worktree from the phone.*
2. **Codex shares the sign-in** (`ACCESS_TOKEN` to `codex app-server`).
   OpenRouter OAuth. OpenAI-compatible endpoints with keys. Model discovery,
   reasoning effort, usage.
3. **Context.** Tool-result budget, compaction, `session/load` resume.
4. **MCP client, `Task` sub-agents, `TodoWrite`,** background shells.
5. **Sheprd-native tools.**
6. **More providers once their terms are checked.** Kimi, Z.ai, MiniMax, Qwen;
   Copilot only with GitHub's approval; Gemini by API key or Vertex.

Each phase is one PR. Each updates the crate map, `docs/cli.md` and the help text.

## Open questions

1. Sheprd is open source, so `dynamic_agent_client` should apply. Should we
   still fill in OpenAI's interest form, in case Sheprd is treated as a hosted
   or commercial app?
2. Bash in a visible Herdr pane or a hidden PTY?
3. Write our own system prompt, or follow Codex's (since the first models are
   GPT models)?
