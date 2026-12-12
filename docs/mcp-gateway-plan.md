# Plan: MCP gateway

One place in Sheprd's Settings to add the MCP servers a person uses (Linear,
Notion, Sentry, a local command, and so on), sign in to each once, and have
every agent they switch between use them: Claude, Codex, OpenCode, and any
other ACP agent, on every paired host. Sheprd keeps the tokens and refreshes
them; agents never see a token and the person never signs in again unless a
sign-in is revoked. Read `AGENTS.md` first; its rules apply throughout.

This is the reverse of `docs/mcp-plan.md`, where Sheprd is an MCP server for
other clients. Here Sheprd is an MCP client of the person's servers and hands
them on to its agents.

## What exists

- `crates/sheprd-acp/src/mcp.rs` gives each chat's agent its stdio MCP
  servers (the thread reader and the rail): ACP agents in `session/new` and
  `session/load`, Claude with `--mcp-config`, Codex with `-c mcp_servers.*`.
  `app.rs` builds the list; `restore/core.rs` passes none today.
- `crates/sheprd-review` already has Streamable HTTP MCP (`mcp.rs`) and OAuth
  2.0 + PKCE with RFC 9728 discovery, RFC 8414 metadata, RFC 7591 dynamic
  client registration, a loopback callback, and refresh (`oauth.rs`,
  `store.rs`), written for Greptile.
- `crates/sheprd-mcp` is a bounded stdio MCP server core.
- `crates/sheprd-credentials` stores secrets in the platform store or a
  private `0600` file.
- `crates/sheprd-gpui/src/mcp/setup.rs` prints MCP config for other clients.
- `crates/sheprd-remote-control` runs once per host as a user service and owns
  the relays, the end-to-end tunnel, and the fleet's signed log.

## Decisions

| Question | Decision |
| --- | --- |
| Where the gateway runs | One per host, inside the `sheprd-remote-control` daemon, behind a private Unix socket (named pipe on Windows). Not one per chat: one owner refreshes tokens, one HTTP session per server is shared, stdio servers start once, Settings has one place to ask for status, and multi-host sync has a home. |
| How agents reach it | Agents start MCP servers over stdio, and not every ACP agent takes HTTP MCP, so each chat keeps a thin `sheprd-acp mcp-gateway` forwarder. It holds no token and relays JSON-RPC to the host's gateway. |
| Without the daemon | The forwarder runs the gateway in-process, refreshing only for that host under the credential store's process lock, so a chat still works on a host without remote control installed. |
| Tool names | Prefixed `SERVER__TOOL` so servers cannot collide; each description names its server. |
| Secrets | Tokens, API keys, and secret environment values live in `sheprd-credentials`, never in `config.toml`, argv, an agent's environment, a transcript, or a log. |
| Multi-host | The server list syncs through the fleet log. Each sign-in has one home host that alone holds the refresh token; other hosts get short-lived access tokens from it over the end-to-end tunnel. |
| Who gets it | Every chat agent by default when a server is enabled. Agents in plain terminal tabs get it through an explicit "Add to…" action. |

## Shape

```text
Settings > MCP ──► config.toml [mcp]       (servers, no secrets)
                   sheprd-credentials      (tokens, keys, secret env)
                   fleet log               (server list, synced)

chat: sheprd-acp ──stdio──► sheprd-acp mcp-gateway (forwarder, per chat)
                                   │ private socket
                                   ▼
                  sheprd-remote-control: gateway (per host)
                    ├─► Linear   (HTTP + OAuth, refreshed here or fetched
                    ├─► Sentry    from the sign-in's home host)
                    └─► local cmd (stdio, one per workspace when cwd matters)
```

## Phases

### 1. Generic MCP client and OAuth

- Move the Streamable HTTP transport and the OAuth flow out of
  `sheprd-review` into a `client` feature of `sheprd-mcp`, without
  Greptile's defaults. `sheprd-review` then uses it, so one OAuth
  implementation remains.
- Add what arbitrary servers need: discovery from a 401's
  `WWW-Authenticate` header, the `resource` parameter (RFC 8707) that MCP
  2025-06-18 requires, the scopes each server advertises, and a pasted client
  ID for servers without dynamic registration.
- Keep the existing bounds: response size, tool pages, timeouts, no
  redirects, bearer redaction.

### 2. Config and secrets

- An `[mcp]` table: per server a `name` (letters, digits, `-`, `_`), either
  `url` or `command` with `args` and non-secret `env`, `enabled`, and `auth`
  (`oauth`, `bearer`, `header`, or `none`).
- Credentials keyed per server in `sheprd-credentials`, with the home host
  and expiry beside the token.

### 3. Per-host gateway

- In `sheprd-remote-control`: read the config, connect to enabled servers
  lazily on the first `tools/list`, cache tool lists, and answer
  `notifications/tools/list_changed` when servers change.
- Refresh an access token shortly before expiry, and once on a 401 before
  retrying. When refresh fails, the tool returns an error that says to sign in
  again in Settings > MCP.
- Stdio servers start once per host, or once per working directory when the
  server is marked as depending on it.
- The private socket admits only the same user (peer credentials on Unix, the
  pipe's ACL on Windows). Bounds on connections, tools per server, message
  size, and call time.

### 4. Giving it to every agent

- `sheprd-acp mcp-gateway`: a `sheprd-mcp` server forwarding to the socket,
  falling back to the in-process gateway when no daemon answers.
- Add `Server::gateway()` to the list in `app.rs` beside the thread and rail
  servers whenever a server is enabled, and to the restore path in
  `restore/core.rs`, so restores and agent switches keep it.
- Settings > MCP offers "Add to Claude Code / Codex / Cursor…" for terminal
  agents, reusing `setup.rs`.
- Import: read servers already in `~/.claude.json` and `~/.codex/config.toml`
  and offer to move them into Sheprd, so an agent does not see each twice.

### 5. Settings > MCP

- Installed: one row per server with its state (connected, needs sign-in,
  waiting for its home host, error), tool count, hosts where it works, and
  sign-in, toggle, and remove actions.
- Recommended: search and a curated list of hosted servers. Check each URL
  against the provider's documentation when adding it.
- "Add MCP server": a URL or a command; Sheprd probes it and starts sign-in.
- Built from the existing settings components. Sign-in shows its pending state
  within 50 ms and each step after (discovering, browser opened, exchanging,
  connected), per the UI feedback rules.

### 6. CLI, docs, and tests

- `sheprd mcp servers list|add|remove|enable|disable|sign-in|sign-out|status --json`,
  with help and `docs/cli.md`, per the CLI contract.
- `docs/mcp-gateway.md` for users; the crate map updated.
- Tests: a fake OAuth + Streamable HTTP server covering discovery,
  registration, sign-in, refresh, rotation, and a 401 retry; prefixes and
  collisions; the gateway listed for ACP, Claude, and Codex agents and after
  a restore; the forwarder's fallback; no secret in argv, env, or logs.

### 7. Multi-host

- The server list (no secrets) is a fleet log entry, so every paired host
  sees the same servers.
- A sign-in's home host is where it was made, and only it holds the refresh
  token. Copying a refresh token to every host is refused by design: rotating
  providers would invalidate the others, and some revoke the whole grant on
  reuse.
- Other hosts ask the home host for an access token over the end-to-end
  tunnel when theirs nears expiry or a call returns 401, and keep it in their
  own credential store.
- With the home host offline, others work until their access tokens expire,
  then show "waiting for HOST" with **Move sign-in here**: one browser sign-in
  on this host makes it the new home.
- Secret environment values of stdio servers are sent the same way; each host
  reports whether the command exists there.

## Open questions

- Whether the fleet log's entry types can take a new kind without breaking
  older clients; check before phase 7.
- Per-tool switches and per-agent server choice.
- The same list in the iOS and Android settings.
