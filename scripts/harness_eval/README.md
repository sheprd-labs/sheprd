# ACP harness evaluations

Compare the agent processes that Sheprd and Simple start. Each attempt uses a
new headless chat, private HOME, clean environment and empty workspace. The
driver reads the same chat socket as the desktop client. First text means
visible assistant text on that socket. Rendering is outside this measurement.

## Run offline

Use Linux, Bubblewrap, Python 3.10+ from the system, trusted agent binaries
on PATH and an executable temporary filesystem. From the Sheprd checkout:

```sh
cargo build --locked -p sheprd-acp --features lumen
export TMPDIR="$HOME/.cache"
helper="$PWD/target/debug/sheprd-acp"
python3 -B scripts/eval_harness.py --helper "$helper" --list
python3 -B scripts/eval_harness.py --helper "$helper" --runs 3 --json before.json > before.md
python3 -B scripts/eval_harness.py --helper "$helper" --runs 3 --baseline before.json --json after.json > after.md
python3 -B scripts/eval_harness.py --helper "$helper" --task long --timeout 120
python3 -B scripts/eval_harness.py --helper "$helper" --disk --task tool
```

The driver discovers the supported names from the protocol registry and checks
the helper inventory. Repeat `--agent` and `--task` to select subsets. Missing
agents and unsupported cases appear as skips. An attempted failure or zero
passes exits nonzero. The helper and executable snapshots need disk space.
Installing or fetching agents is outside the suite. Standalone executables
work best. Shims needing other files outside /usr may fail to launch.

| Offline task | Pass condition |
| --- | --- |
| stream | Exact assistant response. The server withholds the tail until the first visible delta. Thoughts, tools and prompt echoes cannot open the gate. |
| cancel | Stop after the first delta. Require a cancelled turn without the tail and a clean second reply. |
| tool | One file read, the correct marker in the paired result, two provider requests, intact workspace and a streamed answer. |
| resume | Kill the chat after the first completed reply, reopen its exact session, require the complete prior assistant message in the next request and reject replay. |
| long | 100 sequential prompts in one session, one exact streamed answer per request. Capture checkpoints on turns 1, 10, 50 and 100. |
| startup | Reach idle without prompting, from an unconfigured profile. An agent requiring login may fail. |

The first four run by default. Lumen and Codex use the Responses fixture.
Claude, Pi and OpenCode use Anthropic Messages. The output fragments are
identical across both fixtures. Antigravity, Copilot, Gemini, Kimi and Muse
can use startup or the live lane when available. The whole offline namespace
has only loopback networking. In the Codex tool case only, the outer Bubblewrap
namespace supplies isolation for the scripted `cat note.txt` command. The
temporary Codex config disables its nested sandbox for that command.

The fixture emits 100 input and 20 output tokens per completed generation.
Each reported prompt total must match its generation count, including both
generations of the file task. An incorrect prompt total fails the task even
when the sum across prompts is correct. Missing counts stay unknown.
Cancellation has no fixed usage target. Request bytes include serialized
tools, metadata and history, so use them to investigate prompt growth.
They do not measure billable tokens.

## Use the same scripted Responses provider

Pass `--openai-fixture` to send Lumen, Pi, Codex and OpenCode to the same
OpenAI-compatible `/v1/responses` implementation. Each attempt starts a fresh
loopback server inside its sandbox. Claude sends `/v1/messages` and receives
the same scripted Responses events through an in-process Messages adapter.
The adapter adds no second HTTP request. The report labels this path
`messages-adapter` and keeps its baseline separate. Model names select the
client protocol and behavior. No model is loaded or billed.

```sh
python3 -B scripts/eval_harness.py --helper "$helper" --openai-fixture \
  --agent lumen --agent pi --agent codex --agent claude --agent opencode \
  --task long --runs 5 --timeout 120 --json shared.json > shared.md
```

Omit `--task long --runs 5` and use new output names to check streaming,
cancellation, file reads and resume once each. Resume shuts down the previous
chat and waits for other process groups in its session before reopening it.
If the previous agents remain active after three seconds, the attempt fails.
The benchmark measures harness overhead. Each client still builds its own
system prompt, tool definitions and history.

## Include Vercel Labs fx

The offline-only `--agent fx` uses Sheprd's custom ACP command path to
launch `fx acp`. Use the [Vercel Labs v0.0.21 release](https://github.com/vercel-labs/fx/releases/tag/v0.0.21)
for Linux x86-64. Check the native executable before running it. Its SHA-256
is `eb30e1246d8dd1b3a14441ae27c9c5584b9ff33d54a5ecfea904532090c35e9f`.
Other programs also use the name `fx`, so automatic agent selection skips it.
The sandbox configures a local Responses provider without credentials,
turns off upgrades and selects ask mode. No desktop agent registration is needed.

```sh
python3 -B scripts/eval_harness.py --helper "$helper" --openai-fixture \
  --agent lumen --agent pi --agent codex --agent claude --agent opencode --agent fx \
  --task long --runs 5 --timeout 120 --json six.json > six.md
python3 -B scripts/eval_harness.py --helper "$helper" --agent fx
```

## Resumable 100-turn studies

Use `--study DIR` for large, offline comparisons. The ordinary command and
live mode keep their 100-run limit. Studies take up to 10,000 rounds and
always use the shared Responses fixture with Claude's Messages adapter.
Select each agent explicitly. A missing binary stops setup. For fx use the
exact build above. Plan for about 1.2 GiB of temporary executable snapshots
and several hours for 1,000 six-agent rounds.

```sh
cargo build --locked --release -p sheprd-acp --features lumen
export TMPDIR="$HOME/.cache"
mkdir -p "$TMPDIR"
python3 -B scripts/eval_harness.py --helper target/release/sheprd-acp \
  --study ./study --agent lumen --agent pi --agent codex --agent claude \
  --agent opencode --agent fx --runs 1000 --seed 377 --batch-rounds 50 \
  --disk --timeout 120
```

Run the command once for each batch, retaining the study directory. For
20 distinct guest boots, restart the disposable VM between the 20
batches. The evaluator itself never reboots a machine. Omit
`--batch-rounds` to run continuously. The seed shuffles the agents and
rotation order for each block of six rounds. Each agent visits every
position once per full block. Run one chat at a time on the same machine.
A fresh launch uses a new process, HOME and workspace. OS caches can be warm.

The driver stores completed attempts, including failures, in
`trials.sqlite` with WAL and NORMAL synchronization. An interruption
resumes from the next unrecorded attempt. Power loss may discard recent
transactions. One writer holds the directory lock. Each batch snapshots the
executables and measurement scripts and mounts the hashed copies read-only
for every trial. Changes to executable or measurement source hashes,
hardware configuration recorded in the
manifest, Python, kernel, seed, selected agents, storage, timeout or total
rounds require a fresh directory. An already completed journal can be
reported again without running the agents.

The final batch produces `summary.md`, `summary.json`, `runs.csv`,
`trials.jsonl.gz` with all per-turn observations and an interactive
`index.html`. Open it directly in a browser. The charts need no network.
Select an agent to zoom, or inspect a round by touch, pointer or keyboard.
In the memory table, switch between idle readings by round and median
checkpoints by turn. Each sparkline has its own scale. The main chart
uses a common scale until you select an agent.

To take a snapshot of
a running study without reserving the writer lock, use a new output directory.

```sh
(cd scripts && python3 -B -m harness_eval.statistics_report ../study ../snapshot)
```

Use `--first-rounds 100` on the snapshot command to report only the
first 100 rounds in order. The export preserves the scheduled count,
includes all failures in that prefix and leaves the journal unchanged.
It stays partial until every requested round is present.

To check a downloaded study, put the exported files together and run
the command below from the matching evaluator checkout. It checks the
schedule and turn totals and recomputes the CSV, HTML (if present) and summaries without
the SQLite journal, agent binaries or network access. A consistent archive
can include failed attempts. Verify the file hashes separately for provenance.

Verification accepts up to 10,000 rounds with each supported agent selected
at most once. It checks individual turn timings, request sizes and fixture
totals. The compressed trial file is limited to 256 MiB, with at most 1 GiB
decompressed and 64 KiB per trial. Each summary is limited to 1 MiB, the
CSV to 64 MiB and the optional HTML report to 16 MiB.

```sh
(cd scripts && python3 -B -m harness_eval.statistics_report --verify ../study)
```

Intermediate batches exit zero on successful collection. The final report
and snapshot command return nonzero for partial studies, any failed attempt
or an agent without usable trials. Inspect failure counts before comparing
times. Swapped trials and unknown swap status remain in the raw data but
do not contribute to performance estimates. Missing counters stay blank.

- The sampling unit is one 100-turn chat. The primary measure adds ACP startup
  to all prompt-to-idle intervals. `wall_ms` includes setup, sampling and teardown.
- First-turn latency and time to visible text start at prompt submission.
  Warm figures are medians of turns 2–100 within a chat. Growth subtracts
  the turn 1 PSS from turn 100 PSS. Post-settle idle PSS is separate.
- Each metric reports its sample count, median, nearest-rank p95 and p99.
  The 95% percentile intervals for median total time and paired differences
  resample whole boot groups 2,000 times. The first agent is the reference.
  Pairs require the same round and boot. A single boot gives no interval.
  Few boots, host contention and rare tails limit precision.
- Use `--disk` with TMPDIR on a real guest disk for I/O. The counters measure
  Linux process-tree storage accounting. File caches, writeback and the
  hypervisor affect physical I/O. Keep disk and tmpfs comparisons separate.
- Request bytes include serialized histories and tool definitions. Token
  counters come from scripted usage. They test accounting only. Publish
  source revisions, hashes, machine specs, storage mode and raw results
  together. Evaluate quality and actual token consumption separately.

## Compare Lumen with Pi

Use the release helper for both agents and alternate the same 100-turn task.
Pi is the time target. Compare the medians for both **Total ms** (including
startup) and **Elapsed ms** (turns alone). Check that both agents passed every
run, then compare process-tree CPU and idle PSS. The two wire protocols use
different request sizes. This measures harness overhead with scripted replies.

```sh
cargo build --locked --release -p sheprd-acp --bin sheprd-acp --features lumen
TMPDIR="$HOME/.cache" python3 -B scripts/eval_harness.py \
  --helper target/release/sheprd-acp --agent lumen --agent pi --task long --runs 7
```

## Run graded tasks with a model

Live mode shares the host network and can incur charges. Use a dedicated
low-budget provider account, trusted programs and a clean, purpose-built
template. Set a provider-side spending limit. The timeout limits wall time.
Internal tool loops, retries and auxiliary requests can cost extra. Each
selected agent and its tools can read the entire template and the selected
credential file. Run agents with separate credentials in separate invocations.
Never use a personal home, ongoing session directory or production secrets.
The environment file accepts only the credential keys listed in live.py.

Configure the same endpoint, model, reasoning, context, permission policy and
cache conditions in the templates before running. Supply the configured model
and reasoning labels. The driver checks them against ACP selections where
available and fails on a mismatch. Unverified labels are flagged. Compare
locked model combinations separately.

```sh
python3 -B scripts/eval_harness.py --helper "$helper" --live --agent codex \
  --live-home "$EVAL_HOME" --live-env "$EVAL_ENV" --model "$MODEL" \
  --reasoning "$EFFORT" --task exact --task trace --task correction --json graded.json
```

`--live-home` is required. Use a fresh dedicated directory containing only
ordinary configuration files (16 MiB and 1024 entries maximum). The optional
`--live-env` is an external file containing literal KEY=VALUE lines. The runner
copies the template before each attempt. It never saves transcripts or
credentials to the report. Use public labels for model and reasoning.

| Graded task | What the verifier checks |
| --- | --- |
| exact | Return the requested marker with no extra prose or tools. |
| trace | Predict Python output involving shared and replaced lists. |
| correction | Retain a stable tie order across two turns while changing a value and reversing the requested sort. |
| fix | Repair interval overlap in one expression. Test all endpoint orderings including touching, empty, nested and reversed spans. |
| refactor | Rename a function across three modules. Preserve shadowed names, a wire field, comments, whitespace and the unrelated fourth module. |

For text-only tasks the verifier checks all visible assistant text in each
turn. For file tasks it allows progress messages and grades the last reply
and the exact workspace. Each prompt permits at most 16 MiB of reply text,
4,096 assistant entries and 4,096 distinct tool calls.
It rejects unexpected files and links and interprets a restricted syntax tree
for the interval task without executing submitted code. The fixtures are
public and intended for cooperative evaluation.

Unexpected interactive approvals fail a task. For Lumen file tasks,
`--allow-task-files` opts into up to 16 one-time read_file or edit_file
approvals naming the original fixture files. Ranged reads may include a
one-based line offset and a limit of up to 2,000 lines. Other agent
permissions depend on their template. The driver never answers live shell
or network approvals.

## Read results

- Compare the same machine, build profile, task, storage, model and reasoning.
  Repetitions alternate agent order. The JSON stores binary fingerprints and
  per-turn timings. Use a new filename for each run. Baseline deltas are
  current minus previous. Use enough repetitions before interpreting p95.
- Startup ends at first idle. First text starts at prompt dispatch. Delivery
  starts when the fixture has parsed the generation request. Elapsed sums
  prompt-to-idle durations, excluding setup and restart. Total adds startup and
  any resume to elapsed within each successful run. It excludes fixture setup,
  forced exits, grading and sampling pauses between turns. Cancellation ends at
  idle. Output tokens/s includes all work in those turns.
- The scorecard divides total measured work, including failed attempts, by
  successful tasks. Tool calls and reply bytes include work observed before a
  failure or disconnect. Token totals require usage for every attempted prompt.
  Incomplete totals show as unavailable. Fresh input includes
  cache creation. Cached reads are separate. For external adapters the
  reported total must disambiguate whether input already includes cache reads
  before the scorecard can estimate cost. Reasoning is part of output.
  `--rates INPUT CACHED OUTPUT` takes estimated USD per million tokens in that
  order. Separate cache-write pricing, unreported auxiliary usage and provider
  fees are outside this estimate.
- Linux PSS apportions shared pages across process trees. Each binary gets a
  fresh inode to limit interference. Sampled peak can miss short spikes and
  detached processes. First text requests a background memory sample so
  socket reads can continue. Idle is measured after a 150 ms settling interval.
  Rerun under less pressure if swap is flagged. CPU includes startup. Storage
  uses Linux I/O counters. Default tmpfs runs often write zero disk bytes.
  Use `--disk` with TMPDIR on disk for disposable offline storage measurements.
  These counters do not measure battery drain.

## Verify the suite

```sh
python3 -B -m unittest discover -s scripts/harness_eval -t scripts -v
(cd scripts && python3 -B -m harness_eval.smoke "$helper")
```

CI runs the credential-free unit and protocol checks. The second command
runs every graded task through a real Lumen helper with scripted replies
and tools in an offline namespace. It checks wiring and grading, without
making a model-quality claim.
