# Where to split the desktop

**Keep both experiments isolated.** The [follow-up timings and coverage
study](desktop-build-80.md) tested chat timestamps and check recognition.
The five-second target across desktop changes remains unproven. This design
supersedes the rollout order in the [original build plan](desktop-build-plan.md).

## What the history supports

At `1898a67ef4`, the Linux desktop host compiles 2,239 Rust files. A developer
changed eight production lines to keep the time under consecutive prompts.
Cargo took 33.57 s and the local Bazel trial took 34.16 s. Both spent about
30 s compiling the host. Moving the color or padding of a widget could not
have isolated that fix.

I compared 21 groups of files by the proportion of changes they could
isolate per thousand lines. To favor work that persists across time and
across branches, I used the **lowest** proportion across the four samples
below. These are possible opportunities based on paths. Every one still
needs a design that keeps the host and shared inputs unchanged.

| Candidate | Lines | Older edits | Recent edits | Older main | Recent main |
| --- | ---: | ---: | ---: | ---: | ---: |
| Host changes in sample | | 899 | 224 | 481 | 112 |
| Timeline and rows | 7,490 | 6 | 6 | 3 | 2 |
| Pull requests and Board | 16,943 | 13 | 5 | 3 | 1 |
| Rich content and media | 12,833 | 7 | 6 | 2 | 2 |
| Sidebar | 29,416 | 14 | 2 | 3 | 1 |
| Window | 32,116 | 17 | 3 | 4 | 2 |
| Suggestions and shortcuts | 4,127 | 15 | 0 | 4 | 0 |
| Control client, CLI and MCP | 24,191 | 1 | 12 | 0 | 0 |
| Earlier pilot files, for comparison | 1,720 | 0 | 0 | 0 | 0 |

The first five are the only groups with opportunities in all four samples.
The timeline ranks first on the stated criterion without a size cap. Its
weakest sample has 3 of 481 changes, or 0.083 percentage points per thousand
lines. The runner-up scores 0.037. Ranking solely by earlier edit count
would favor other work. For example, with a 20,000-line allowance and up
to three groups, the best older combination was suggestions, composer and
machine. It covered 36 older edits and only one recent edit. A single busy
branch can dominate a short sample.

**Limits on coverage.** Of 112 recent mainline changes to host Rust files,
72 also touched another compiled Rust source outside the host, five more
changed build inputs, 14 more touched locale data, and one more changed
another input. Only 20 passed this screen before checking the feature
boundary. Even moving all 87,951 lines of chat together would cover just
six of the 112. A five-second target for every merge calls for a separate
effort to reduce host size and dependency fan-out.

## Target graph

Each arrow is a direct production dependency. The desktop app is a
separate Cargo package with a thin library and the existing `sheprd` binary.
Keep the public app package name, feature forwarding and embedding entry
points described in the [launcher plan](desktop-build-plan.md#2-separate-the-executable-and-build-identity).

```text
desktop app  ──> desktop host ───────> timeline API ──> chat protocol
      │               └──────────────────────────────> chat protocol
      ├────────> chat timeline ─────> timeline API
      │               └──────────────────────────────> chat protocol
      └────────> chat checks ────────────────────────> chat protocol
sheprd-acp ────> chat checks
```

The app passes the two implementations into host startup. Keep the desktop
host independent of both implementation packages, including through
defaults, features, test utilities and re-exports.

Keep the first timeline contract UI-free. The host and timeline renderer
can both use GPUI directly. Add GPUI to the desktop-only contract when
the contract carries prepared elements.
The chat protocol and checks implementation stay UI-free. The app should
provide concrete functions for desktop, embedded and preview startup.
Use a per-app value supplied at initialization, with deterministic fixtures
for tests. Avoid a global registry and per-row service discovery.

## Trial 1 · sheprd-chat-timeline

The 31 files define the scope of the analysis. The first change needs
the timestamp decision and its real call sites. Moving a whole file
that contains an inherent `impl SheprdWindow` would be invalid across
crates. Keep those methods in the host and extract functions taking only
the facts they read.

### First boundary

1. In [chat/text.rs](../crates/sheprd-gpui/src/chat/text.rs) move the
   logic of `prompt_time_ms`, local clock formatting and timestamp placement.
   Leave duration strings and turn summaries alone. In
   [chat/view/latest.rs](../crates/sheprd-gpui/src/chat/view/latest.rs) move
   the decision about whether the last row already shows the time. Make
   speaker grouping and prompt timing one decision so the heading and
   footer cannot disagree.
2. Give the app a narrow function to inject. Both sides need the same
   named input and output types. Keep these in `sheprd-timeline-api`, with
   no dependency on the implementation or the host. A sketch follows.

```rust
pub struct RowContext<'a> {
    pub transcript: &'a Transcript,
    pub index: usize,
    pub previous_visible: Option<&'a Entry>,
    pub dates_prompts: bool,
    pub seen_ms: Option<u64>,
    pub latest_ms: Option<u64>,
    pub quiet: bool,
    pub update_has_time: bool,
}

pub struct RowTimes {
    pub starts_speaker: bool,
    pub heading_ms: Option<u64>,
    pub footer_ms: Option<u64>,
}

pub type ResolveTimes = for<'a> fn(RowContext<'a>) -> RowTimes;
```

Borrow protocol types directly. Keep the previous visible entry, clock
observations and latest session time in the host. It owns the visibility
predicate, folded rows and hidden tools. Only ask for latest time on the
last row. Use the existing `Seen::at` and session cache. Avoid cloning a
transcript or adding another scan of all preceding entries. Keep the
turn-boundary and live-receipt semantics from
[times.rs](../crates/sheprd-gpui/src/chat/times.rs).

Move the pure sender classification from
[layout.rs](../crates/sheprd-gpui/src/chat/view/layout.rs) to the timeline
contract once. Existing views can import the same `Sender` and classification
function from there. Keep GPUI styling and localized labels in view helpers
until layout moves. The timeline implementation decides when two identities
begin separate groups. Keep typed automatic and guest identities. Never use
a rendered name as a key.

### What each step can cover

| Scope | Newer qualifying edits | Examples |
| --- | ---: | --- |
| Prompt time and grouping | 2 targeted | `9968e43d3e`, `1ac550d41e` |
| Row construction and layout | 1 more to try | `80ba9e4966` |
| Folding and turn ruler | 3 more to try | `cea029df7d`, `a28088e4c7`, `970f2ef1a4` |

The six are distinct. The first pilot targets only the first two. Prioritize
full behavior tests before moving more code. The earlier period also
contains scrolling and pinned prompt fixes, including `38725674ab`.

### Moving from fixes to features

The full timestamp feature changed four constructions of `Row`. In
`entries.rs` and `pinned.rs` it supplied a clock value. In `earlier.rs`
and `history.rs` it supplied `None`. Move those **construction decisions**
behind the timeline boundary before measuring the whole feature. Keep
the host's data access, list, element identity, focus, hit testing, menus,
tool content, clipboard and listeners where they are.

Pass role, adjacent visible entries, row origin, prepared child elements
and borrowed style inputs. Construct the existing `Row` within the
implementation. Keep the layout trait and its variants private there.
Replace the `Look.window` reference with resolved colors, fonts, dimensions
and the small callbacks actually needed for page geometry. Keep current
localized strings in the host for this trial. Keep concrete GPUI element
builders inside the implementation so generics do not shift code generation
back to the host. Retain existing selectors and row indices.

Next consider update folding, pinned-row policy, turn ruler geometry and
glide decisions. Their history explains why timestamp formatting alone
is too narrow. Keep scroll mutation, timers, motion scheduling, checkout
access and async patch reads in the host. Advance one area at a time and
stop if the boundary needs broad access to the window. The 7,490-line
figure includes host adapters and is not a target crate size.

## Trial 2 · sheprd-chat-checks

Of the latest 500 non-merge Rust commits, 16 changed compiled files in
the chat proof area. Fourteen changed no other tracked desktop input and
13 of those came from #2883. None occurred in the older 1,500 commits.
This feature is a concentrated case of dependency fan-out. One real fix,
`72371abfad`, rebuilt 28 targets in 58.21 s. The full #2883 took 120.37 s.
These changes do not belong in the host-edit denominator above.

* Leave `Proof`, `Check`, `Outcome`, `Verdict`, serialization and
  `Proof::verdict` in [the protocol](../crates/sheprd-chat-protocol/src/proof.rs).
  Keep the private flags encapsulated with a narrow constructor for the
  result. Preserve [worker compatibility](../crates/sheprd-chat-protocol/src/worker.rs),
  including the fallback for a newer peer's unknown proof.
* Extract transcript evaluation and the command, shell, place, task and
  variable modules to a GPUI-free sibling. Use a free
  `evaluate(&Transcript) -> Proof` function. Leave the existing protocol
  independent of the sibling. Move evaluator tests with the logic. Check
  Rust API consumers before retiring `Proof::of`, which cannot simply be
  implemented as an inherent method in another crate.
* [ACP worker reports](../crates/sheprd-acp/src/session/briefs/workers.rs)
  invoke the evaluator directly. The app passes the same function to the
  host where [ChatPane::proof](../crates/sheprd-gpui/src/chat/team.rs)
  already caches by session change counter. Retain the cache, scope the
  function to the owning chat state and leave all command execution and
  permission decisions outside this pure computation.
* Treat a changed wire enum as a separate, intentionally expensive case.
  Check old and new serialized worker reports, failed runs, overwritten
  commands, stale checks, background tools and variable handling. Keep the
  desktop and ACP benchmark results separate.

## What stays put

* The Board and pull-request candidate includes 32 `impl SheprdWindow`
  blocks. Try only board row presentation once history supports another
  trial. Keep confirmation, URL checks, the shared pull-request store,
  GitHub scheduling and mutation in the host. #2900 also changed sidebar
  and locales and would still rebuild the host.
* Four of the six recent rich-content matches were GIF test or lint changes
  in a production file. The other two were link parsing. Keep the existing
  bounded parser and visual worker ownership. If parsing churn persists,
  test the event transformation in `chat/rich/bare_links.rs` before moving
  any renderer or media cache.
* A CLI client split could help separate tools. None of the 150 recent and
  older mainline changes touching that candidate passed the isolation
  screen. Keep it outside the five-second pilot.
* The host embeds generated Fluent messages and validates keys and arguments
  at compile time. Track translation-only and key/schema edits separately.
  Avoid putting a generated catalog in the shared timeline API. Any later
  resource split must preserve the compile-time checks.

## Rollout gates

| Stage | Replays | Required evidence |
| --- | --- | --- |
| Launcher | No change, binary string, build identity | Host fresh for launcher-only edits, real desktop starts |
| Timestamp logic | `9968e43d3e`, `1ac550d41e` | Correct steered prompts, consecutive prompts, guest and automatic headings |
| Timeline feature | #2895, #2779, #2456 | Correct pinned and historical rows, scroll position, ruler interaction |
| Check evaluation | `72371abfad`, `ffc044b5e3`, #2883 | Protocol and host fresh for implementation edits, identical results on both clients |
| Negative controls | #2858, #2900, shared API or wire change | Every affected consumer rebuilt, no stale behavior |

Reapply the original behavior changes to the new owners, including all
necessary edits to adapters and callers. Report any required host or API
change as a miss. For each pilot, use the [paired replay procedure](desktop-build-plan.md#how-to-verify-each-change)
with the same features and Rust version. Keep a runnable binary as the
finish line. Include the link. Require a warm median at most 5 s, p90 at
most 7 s and no-op below 1 s. Use at least ten distinct compiled edits per
area before quoting a p90. Record individual historical cases separately.
Require the host, API, protocol and unrelated siblings to stay fresh for
isolated edits. Verify the changed behavior in the resulting binary.
Compare release frame times, input latency, memory and clean-build cost.
Retain only independently useful extractions and keep each reversible.

## How the comparison works

The [crate boundary study archive](desktop-build/Sheprd-boundary-study.zip)
includes the file membership of each group, per-change evidence and the
ranking scripts. Extract it outside the checkout and follow `README.md` to
reproduce the comparison at `1898a67ef4`.

* Use full Git ancestry, keeping the latest 2,000 non-merge commits
  touching `crates/*/src/*.rs`. Split by Git log order into the older
  1,500 and newer 500. Compare with a second view of the latest 1,000
  first-parent changes, split 800 and 200. The two views overlap. Never
  add the counts. The earlier pilot already looked at some recent commits,
  so this is retrospective evidence.
* Intersect changes with current Linux build inputs. Of 932 older and 226
  recent host-touching edits, keep the oldest observation of each stable
  Git patch ID over the desktop Rust source. This leaves 899 and 224.
  For example, 13 worktree-script opportunities in the older raw sample
  reduce to two. Count first-parent differences as merged, without patch
  deduplication.
* A candidate qualifies when all changed host Rust paths fall within it,
  and no other tracked desktop input or guarded build file changed.
  Guard workspace Cargo manifests, crate build scripts, the toolchain
  and Cargo config. Ignore `main.rs` as launcher work. Count physical lines
  across the candidate's current compiled files as an extraction-cost
  proxy. The groups are hand-defined by ownership and observed co-changes.
  This score does not estimate seconds saved.
* Current paths miss deletions, old names and platform-specific code.
  Test-only changes inside a compiled file can count, and files containing
  host logic can overstate opportunities. Whole-manifest guards may
  undercount. The line counts include comments and gated code.
