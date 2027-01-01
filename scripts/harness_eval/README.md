# ACP harness evaluations

Compare the agent processes that Sheprd and Simple start. Each attempt uses a
new headless chat, private HOME, clean environment and empty workspace. The
driver reads the same chat socket as the desktop client. First text means
visible assistant text on that socket. Rendering is outside this measurement.

## Run offline

Use Linux, Bubblewrap, Python 3.10+ from the system, trusted agent binaries
on PATH and an executable temporary filesystem. From the Sheprd checkout:

```sh
cargo build --locked -p sheprd-acp --features moltis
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
| resume | Kill the chat after the first completed reply, reopen its exact session, check for the prior answer in the next request and reject replay. |
| long | 100 sequential prompts in one session, one exact streamed answer per request. Capture checkpoints on turns 1, 10, 50 and 100. |
| startup | Reach idle without prompting, from an unconfigured profile. An agent requiring login may fail. |

The first four run by default. Moltis and Codex use the Responses fixture.
Claude, Pi and OpenCode use Anthropic Messages. The output fragments are
identical across both fixtures. Antigravity, Copilot, Gemini, Kimi and Muse
can use startup or the live lane when available. The whole offline namespace
has only loopback networking. In the Codex tool case only, the outer Bubblewrap
namespace supplies isolation for the scripted `cat note.txt` command. The
temporary Codex config disables its nested sandbox for that command.

The fixture emits 100 input and 20 output tokens per completed generation.
These values check the bridge's accounting. An incorrect reported total
fails the task. Missing counts stay unknown. Cancellation has no fixed usage
target. Request bytes include serialized tools, metadata and history, so use
them to investigate prompt growth. They do not measure billable tokens.

## Compare Moltis with Pi

Use the release helper for both agents and alternate the same 100-turn task.
Pi is the time target. Compare the medians for both **Total ms** (including
startup) and **Elapsed ms** (turns alone). Check that both agents passed every
run, then compare process-tree CPU and idle PSS. The two wire protocols use
different request sizes. This measures harness overhead with scripted replies.

```sh
cargo build --locked --release -p sheprd-acp --bin sheprd-acp --features moltis
TMPDIR="$HOME/.cache" python3 -B scripts/eval_harness.py \
  --helper target/release/sheprd-acp --agent moltis --agent pi --task long --runs 7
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

The verifier checks the final answer of each turn and the exact workspace.
It rejects unexpected files and links and interprets a restricted syntax tree
for the interval task without executing submitted code. The fixtures are
public and intended for cooperative evaluation.

Unexpected interactive approvals fail a task. For Moltis file tasks,
`--allow-task-files` opts into up to 16 one-time read_file or edit_file
approvals naming the original fixture files. Other agent permissions depend on
their template. The driver never answers live shell or network approvals.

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
  successful tasks. Incomplete totals show as unavailable. Fresh input includes
  cache creation. Cached reads are separate. Reasoning is part of output.
  `--rates INPUT CACHED OUTPUT` takes estimated USD per million tokens in that
  order. Separate cache-write pricing, unreported auxiliary usage and provider
  fees are outside this estimate.
- Linux PSS apportions shared pages across process trees. Each binary gets a
  fresh inode to limit interference. Sampled peak can miss short spikes and
  detached processes. Idle is measured after a 150 ms settling interval.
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
runs every graded task through a real Moltis helper with scripted replies
and tools in an offline namespace. It checks wiring and grading, without
making a model-quality claim.
