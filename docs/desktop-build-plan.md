# Five-second desktop rebuilds

Design and isolated prototype against `1898a67ef4`. Production packages are unchanged.

**Hold production migration.** The original renderer pilot missed five seconds
on every recent merge that rebuilt the desktop. A [second prototype and
coverage study](desktop-build-80.md) found a fast path for two kinds of real
fixes. Repository-wide coverage remains unproven.

The [history-based crate design](desktop-crate-boundaries.md) supersedes
the rollout order below. The earlier renderer design remains here to
explain the measurements and the dependency direction.

## Experiment downloads

Extract each ZIP into its own directory outside the checkout. The scripts
share filenames. Read the included `README.md` for prerequisites, the
source revision and replay commands. The Markdown files inside the ZIPs
record the state of the design when each experiment ran.

| Study | Replay and evidence |
| --- | --- |
| [Cargo and Bazel](desktop-build/Sheprd-Bazel.zip) | Local action definitions, replay scripts and cache results |
| [Historical replay](desktop-build/Sheprd-history.zip) | Ten merges, three fixes and paired timings |
| [Renderer pilot](desktop-build/Sheprd-pilot.zip) | Extraction patch, runner and edit timings |
| [Crate boundaries](desktop-build/Sheprd-boundary-study.zip) | File groups, change history and ranking scripts |
| [80% coverage](desktop-build/Sheprd-80-study.zip) | Timestamp and check prototype, samples and optimization models |

## Could Bazel replace the split?

**Keep Cargo for the local edit loop.** Replay the eight-line production
fix in `1ac550d41e` on the original desktop with default features and warm
incremental state. Both systems produced byte-identical starting binaries
and byte-identical edited binaries. The first edit changed the executable.

| Warm build | Cargo | Bazel |
| --- | ---: | ---: |
| No change | 0.37 s | 0.065 s |
| First edit | 33.57 s | 34.16 s |
| Undo | 33.41 s | 1.56 s |
| Redo | 33.27 s | 1.47 s |

Bazel 8.5.0 ran two custom local actions for the real Rust host and executable.
The trial reused Cargo-built dependencies and build-script outputs, captured
Cargo's rustc arguments, redirected outputs and used separate incremental
directories. It timed one invocation per case through linking. Host
compilation took 30.15 s under Bazel and 30.53 s under Cargo. Each undo and
redo hit the Bazel disk cache twice. The cache occupied about 4.2 GiB for
the two states. The trial held paths and build identity fixed. It did not
measure other worktrees, remote execution or a full ruleset migration.

[Hermetic Build's rules_rs](https://github.com/hermeticbuild/rules_rs)
can consume Cargo.lock and uses [crate-level Rust rules](https://bazelbuild.github.io/rules_rust/rust.html).
The [Bazel action cache](https://bazel.build/remote/caching) can reuse an
existing matching compilation. A new source input changes the action key.
[Remote execution](https://bazel.build/remote/rbe) can distribute independent
actions. Even if every other step were free, this edit would require over
a sixfold improvement in the host compiler time to reach five seconds.

If fresh agent worktrees or repeated CI builds justify another trial, use
declared toolchain, native and generated inputs. Isolate build identity,
measure hit rates and include materializing the executable across distinct
paths. Keep first edits, repeated inputs and full worktree startup separate.

## Recent change replay

Starting from `8d651e4cb8`, replay all ten first-parent merges through
`1898a67ef4` on two warm Linux trees. Apply each complete merge in order.
One tree carries the same extraction patch throughout. The original and
prototype use separate Cargo targets, the default dev profile and matching
host features. Both omit Git metadata to isolate source changes. Alternate
which side builds first and time each side once including linking. Check
Cargo artifacts, binary timestamps, build information and pilot layout
probes outside the timer.

| Rebuilt desktop | Original | Pilot |
| --- | ---: | ---: |
| #2890 PR descriptions | 107.49 s | 108.95 s |
| #2858 Timeline and Moonframe | 121.47 s | 117.48 s |
| #2892 Worktree titles | 123.58 s | 124.20 s |
| #2895 Message timestamps | 45.45 s | 46.12 s |
| #2883 Check detection | 120.37 s | 132.17 s |
| #2900 Board agents | 91.62 s | 101.26 s |
| **Median** | **113.93 s** | **113.21 s** |

Four merges (#2896, #2893, #2899 and #2891) left both desktop executables
unchanged and finished below one second. Exclude them from the rebuild
median. The median of the six individual pilot-minus-original differences
was +1.06 s. Differences of a few seconds are inconclusive on this shared
machine. The clear result is that all six changes recompiled the host.
Its median pilot duration was 98.21 s. The executable took 3.36 s.
Both extracted renderers stayed fresh in every pair.

### Smaller fixes

Replay three individual fixes from #2895 and #2883 separately. The other
files stay at the pinned tip. Restore the eight affected files to their
respective parent versions, warm both variants and replay each full change.
The three file sets are disjoint. Check the final source trees against Git
with the pilot patch applied only on the prototype side.

| Commit | Original | Pilot | Pilot host |
| --- | ---: | ---: | ---: |
| `9968e43d3e` Steered prompt time | 31.74 s | 31.63 s | 28.58 s |
| `1ac550d41e` Consecutive prompts | 33.70 s | 34.33 s | 30.91 s |
| `72371abfad` Failed check count | 58.21 s | 57.56 s | 45.54 s |

The second fix added eight production lines to
[latest.rs](../crates/sheprd-gpui/src/chat/view/latest.rs) and a regression
test. The new logic sits on `SheprdWindow` and still requires a host build.
These three cases overlap the merges above. Keep them out of merge totals.

### Coverage and decision

Of the 200 most recent non-merge commits touching `crates/*/src/*.rs`,
81 changed a Rust path in the tip's Linux host dep-info file. Five touched
any of the three files used for extraction. All five changed other host
paths too. This deliberately generous check counts each whole file even
though the pilot moved only some functions. It misses old names, removed
files, non-Rust inputs and platform-specific code.

The next pilot should cover actual chat timestamp behavior. The original
feature (`80ba9e4966`) and both fixes changed compiled Rust paths confined
to chat text, timeline layout and its callers across the workspace
libraries scanned. Keep the host responsible for session access, supply
visible-entry facts, and put prompt-time selection and speaker grouping
behind one narrow interface. Replay both fixes and the full #2895 change.
Check that the host stays fresh and the displayed times are correct. Track
protocol changes separately. The #2883 merge changed only chat protocol
files and rebuilt 29 pilot targets including the host.

## Prototype results

**All 60 isolated edits produced a runnable binary in under five seconds.**
The median was 3.56 s, p90 was 4.00 s and the slowest was 4.94 s. An
unchanged prototype build took 0.55 s. The margin control used the original
desktop executable. Each row below contains ten edits. The p90 is the ninth
fastest time in each row.

| Warm dev edit | Median | p90 | Max |
| --- | ---: | ---: | ---: |
| Original viewer margin | 40.41 s | 53.75 s | 71.83 s |
| Split viewer margin | 3.42 s | 3.97 s | 4.62 s |
| Caption padding | 3.61 s | 3.98 s | 4.94 s |
| Rail button | 3.56 s | 3.90 s | 4.12 s |
| Rail card | 3.53 s | 4.00 s | 4.30 s |
| Settings card | 3.60 s | 4.20 s | 4.31 s |
| Settings header | 3.54 s | 3.90 s | 3.96 s |

Cargo reused the host, view API and untouched renderer in all 60 builds.
The three rebuilt targets took a median of 0.09 s for the changed renderer,
0.09 s for the launcher library and 2.93 s for the executable including
linking. The executable now accounts for most of the time. A single mixed
edit to the viewer margin and the host's `MAX_ZOOM` took **23.70 s**, of
which the host took 20.55 s. Keep changes to shared state and APIs in a
separate benchmark group.

The prototype used the same Linux machine as the earlier baseline below,
Rust 1.100.1, default features, sccache and the existing dev profile.
Both commands used `--locked --timings --message-format=json`. All 17 host
features matched. The control ran first under heavier competing load, so
the two medians cannot establish a precise speedup. Only the margin has a
matched original control. The pilot rotated the six cases over ten rounds.
The executable verified the changed values after timing. Both original and
prototype passed the native demo smoke check on a private X11 display.

The [renderer pilot archive](desktop-build/Sheprd-pilot.zip) contains
`pilot.patch`, `replay.sh`, the measurement scripts, `samples.csv` and
`summary.json`. Run the replay from
the clean source revision above. It builds in a scratch copy. The experiment
covers small layout and style edits. Larger features, fresh builds, release
builds, visual parity, embedding and other platforms still need validation
before rollout.

## Define success before splitting

Use the existing dev profile, default features and a warm target directory.
Time Cargo start through successful exit, including linking. Check that the
resulting executable contains the change. Startup, helper binaries, release
optimization, tests and a new worktree are separate measurements.

| Baseline on Linux x86-64 | Wall time |
| --- | ---: |
| Fresh dev target, existing sccache | 135.34 s |
| Same source under a second path, fresh target | 139.65 s |
| Unchanged dev build | 0.38 s |
| Chat image margin, dev, median of three | 22.92 s |
| Same edit, check only, median of three | 10.89 s |
| Same edit, release | 171.88 s |
| Private change in the chat protocol, dev | 28.51 s |
| Only the embedded PR number, dev | 23.26 s |
| Only a string in the executable, dev | 3.07 s |

The machine was a Ryzen 9 9950X3D with 32 logical CPUs, 89 GiB RAM and
Rust 1.100.1. The fresh dev runs shared a compiler cache and Git identity.
They measure separate build directories, not an empty cache or two branches.
The three dev edits took 22.95, 22.89 and 22.92 seconds. Other than the two
medians, each row is one observation.

Cargo reused 1,294 of 1,296 units on the third edit. The desktop library took
20.00 seconds, including 14.61 in the front end. The executable took 2.48,
including about 1.8 in the linker. A separate incremental compiler trace
measured 6.16 seconds generating Rust crate metadata, 2.01 expanding macros
and 1.34 resolving names. Type and borrow checking together took 1.41 seconds.
Trace phases can overlap. Rust crate metadata and the PR number embedded by
the build script are separate costs.

**Proposed budget per edit** including the final executable

| Work on the critical path | Budget |
| --- | ---: |
| Cargo startup and freshness checks | 0.40 s |
| One renderer implementation | 1.40 s |
| Thin app library and wiring | 0.40 s |
| Executable including final link | 2.80 s |
| Total | 5.00 s |

The 3.07-second control includes Cargo. It leaves about 1.9 seconds for
additional work. These allocations are hypotheses. Measure the new fixed cost
before moving more code. A five-second median would be a 4.6× improvement
over the measured dev edit.

## Choose the dependency direction

In a disposable Cargo workspace on this toolchain, a private renderer edit
gave the following results. The experiment measured which targets rebuilt,
not their speed.

| Layout | Large host library |
| --- | --- |
| Host and binary in one package, only binary uses renderer dependency | Rebuilt |
| Separate binary, host depends on renderer | Rebuilt |
| Separate binary depends on host and renderer independently | Fresh |

Use the third layout. Each arrow means a normal Cargo dependency. Add the
later renderers only after the first passes its gates.

```text
sheprd-gpui  (thin app library + sheprd executable)
  ├──> sheprd-desktop-host
  │       ├──> existing domain, client and protocol crates
  │       └──> sheprd-view-api
  ├──> sheprd-chat-ui ────────> sheprd-view-api
  └──> sheprd-settings-ui ────> sheprd-view-api  (later)
```

The host and renderers may use GPUI. The view API belongs to the desktop
layer. Keep GPUI out of client and protocol crates. A change to the view API
can still invalidate the entire desktop, so put only types required by both
sides there. Keep constants, widget builders, localization keys, algorithms
and tests with their owners. Resist a general-purpose shared UI crate.

The host owns `SheprdWindow`, `SettingsWindow`, `ChatPane`, connection and
session lifetimes, asynchronous jobs, media budgets, focus and action
authorization. Renderers receive the data for the current visible item and
return elements. The app passes concrete render functions into host startup.
Keep the implementation on the renderer side of a non-generic function call.
Avoid a generic window parameter that instantiates the widget tree in the
host. Keep the same GPUI entity tree unless a separate view is justified.

## Rollout in reviewable changes

### 1. Establish the measurement and a stop condition

Repeat the baseline measurements on both sides of each change. Before moving any
production files, repeat the three-layout Cargo experiment with the proposed
app library, normal dependencies and test-only dependencies. Include the
same-package case as a negative control. Keep the check small and offline.

Use Cargo's JSON artifact records to assert which targets are fresh. Check
package IDs and target kinds, since the app can emit a library, binary and
build script. Exercise production features separately from tests. A test
dependency must never become a normal dependency through feature wiring.
Run deterministic graph checks in CI. Keep wall-clock results on the same
machine as review evidence, outside shared-runner pass/fail criteria.

**Isolated prototype.** The scratch copy kept `sheprd-gpui` as the large
host. A separate `sheprd-pilot` library and executable supplied concrete
functions from `sheprd-chat-ui` and `sheprd-settings-ui` via
`sheprd-view-api`. The host called them at the actual viewer, rail and
settings rendering sites. The launcher used a single-start function table
and called the original app entry point. The scratch wiring only supports
that launcher. Before shipping, cover embedded startup and host test
fixtures, and keep optional setup out of the rendering path.

After each timed build, a probe in the resulting executable constructed
GPUI elements and checked all six values, including the five that should
have stayed unchanged. It read the fitted space for the picture and the
padding of the actual elements. It also exercised narrow bounds, missing and
multiline captions and grouped row alignment. Check native appearance and
input separately. The probe does not draw pixels or dispatch events.

### 2. Separate the executable and build identity

Do this before extracting a renderer. It gives a useful result independently
and tests the actual price of the new app layer.

* Keep the large source tree in `crates/sheprd-gpui`. Rename that package to
  `sheprd-desktop-host`. Create the small package named `sheprd-gpui` in
  `crates/sheprd-desktop`. This deliberate directory/name mismatch preserves
  `cargo build -p sheprd-gpui --bin sheprd`, the executable name, and thousands
  of paths used by fixtures, locale tools, Moonframe and platform scripts.
  Document both mappings in the [crate map](crate-map.md). Add the new
  directory to the explicit default members. Move the old
  `src/main.rs` out of the host so Cargo cannot auto-discover a second binary.
* Keep the app's `sheprd_gpui::run()`, `Error`, `Result` and `embed` surface.
  Wrap startup paths that need the app's inputs, including
  [embedded startup](../crates/sheprd-gpui/src/embed.rs). Re-export unchanged
  items. Check any path-based consumers because the manifest selected by the
  original directory now names the host. Move host unit-test invocations to
  `-p sheprd-desktop-host --lib`. Keep executable integration tests and their
  support files with the app so `CARGO_BIN_EXE_sheprd` continues to work.
  Leave attachment fixtures used by host unit tests in place.
* Divide [build.rs](../crates/sheprd-gpui/build.rs) by input ownership. Git
  watches, PR lookup and validation, Windows resources and binary stack flags
  move to the app. Locale generation, Moondata staging and mockup inclusion
  stay with the host. Move the matching build-script fixtures and update
  relative paths. Check that branch, commit and PR changes cannot rerun the
  host build script or rewrite its generated files.
* Construct a single typed build identity in the app. Pass it before CLI
  dispatch and GUI creation. Use it for build info, About, worktree icons,
  title bar, issue reports and hosted sidebar data and actions. Preserve
  worktree-specific Windows resources and host-supplied icon precedence.
  Replace all host `HERDR_BUILD_*` compile-time reads, including in smoke
  checks. Preserve archive and detached-HEAD behavior. Never shell out from
  the running UI to recover this information.
* Keep feature definitions on the host and forward the app's existing switches
  with host defaults disabled on the dependency. Verify equal effective
  defaults, no-default, all-feature and individual opt-in selections, including
  `integration-test`, `mockup`, `mas` and Moonframe modes. Check the feature
  inventory tests, workspace default members, lockfile, build scripts,
  [CI scope](../scripts/ci-scope.py), [path filters](../scripts/ci-changes.sh)
  and release packaging in the same change. Add coverage for both directories.

**Gate.** On PR-number-only and commit-only changes, require a fresh host,
correct build info and a median at or below 3.5 seconds. Run the existing
[identity tests](../crates/sheprd-gpui/tests/build_identity.rs), CLI checks,
embedding smoke coverage and Windows manifest/icon checks. If the app alone
costs five seconds, profile its dependencies and link before moving UI code.

### 3. Pilot the actual viewer, including its rendering

The benchmark changed `MARGIN` in
[chat/view/viewer.rs](../crates/sheprd-gpui/src/chat/view/viewer.rs).
Use this exact edit for comparability. Move a coherent piece of rendering so
that changing a widget body exercises the same path as changing the margin.

1. Inside the host, separate the picture layout and caption in
   `render_chat_viewer` from the decision to show a picture. Preserve
   `Viewer::frame`, gallery navigation, description sheets, texture retirement,
   keyboard handling, GIF timing and copy/download actions in the host.
   Keep [viewer assets](../crates/sheprd-gpui/src/chat/view/viewer/assets.rs)
   where the library, log window and file links can still use them.
2. Define only the first shared input and output in `sheprd-view-api`. Pass
   bounds, optional caption lines, intrinsic image size, control presence and
   resolved style values. Return fitted dimensions and a caption element.
   The host places the existing image or GIF, controls and overlay using those
   dimensions. Keep animation, focus tracking, event propagation and
   `chat-viewer-*` selectors intact. Pass borrowed text for immediate work.
   Never clone a transcript, an image buffer or the full configuration.
3. Move that implementation, its geometry tests and its visual constants
   into `sheprd-chat-ui`. The app supplies its function to the host on both
   native and embedded startup. Use the real renderer in host tests via a
   dev-dependency and explicit fixture wiring. Keep test-mode animation
   decisions in the host since a dependency does not inherit `cfg(test)`.
4. Test narrow bounds, zoom cap, single and double captions, loading to
   ready, navigation, closing during a pending read and focus return. Retain
   [headless viewer tests](../crates/sheprd-gpui/src/chat/tests/viewer.rs)
   and take native before/after screenshots with the same fixture.

**Gate.** Change both the margin and a caption builder expression in separate
trials. Only the chat renderer and thin app may rebuild. Require the host and
view API to stay fresh. If the median exceeds five seconds, separate renderer
compile time from app and link time. Inspect generic instantiations, macro
expansion and regenerated inputs before expanding scope.

### 4. Prove the pattern on frequent edits

The viewer is a repeatable probe. It was touched in only one of the last 200
non-merge commits touching Rust under `crates/*/src`. Matching those changes
against the 2,239 Rust paths in the baseline Linux library's dependency file
found 81 commits touching those paths, 32 touching chat and nine touching the
chat rail. None of those nine touched only rail paths within that library.
This filter misses renamed or deleted files. A fast widget edit alone cannot
establish the speed of a full feature change.

* **Chat rail next.** Start in
  [prs_ready.rs](../crates/sheprd-gpui/src/chat/view/rail/prs_ready.rs) with
  the visible card and button builders. Pass resolved labels, colors, icon,
  status and enabled state. Return a styled control and let the host attach
  its listener. Keep read-only checks, PR selection, time, queue state, action
  dispatch and deduplication in the host. Test the ready, running, stopped,
  disabled and narrow states. Edit button padding and then the status layout.
  Reuse the chat renderer while it meets budget. Split out a rail renderer
  only if its measured cost justifies another package.
* **Settings next.** Add `sheprd-settings-ui` for the card and hero builders
  in [settings_window/ui.rs](../crates/sheprd-gpui/src/settings_window/ui.rs).
  Keep the `WeakEntity<SheprdWindow>`, search, draft revisions, persistence
  and keyboard focus in the host. Pass resolved strings, direction, style and
  child elements. Test `CARD_PADDING_X` and a hero layout change. Check RTL,
  pseudo-locales, scrolling, clipping, unsaved edits and apply/discard.
  Require the chat renderer to stay fresh on settings edits and vice versa.
* **Expand only where edits land.** Recount recent production files and
  replay mixed changes, including renderer plus host and renderer plus
  protocol. Rank follow-ups by frequency times time saved. Consider timeline
  rows or the control client before attempting menus or the full window.
  The baseline chat files contain 159 `impl SheprdWindow` occurrences.
  Move one responsibility at a time. Keep session transitions, terminal
  ownership and protocol types in their existing layers.

## How to verify each change

Run in a disposable source copy with its own target directory, stable Git
identity and the normal compiler cache. Keep the same toolchain, features,
machine load and profile on both sides. Warm each command separately. Save
each timing report before the next invocation replaces the latest report.

```sh
cargo build --locked --timings --message-format=json \
  -p sheprd-gpui --bin sheprd
cargo check --locked --timings -p sheprd-gpui --bin sheprd
cargo build --locked --release --timings \
  -p sheprd-gpui --bin sheprd
```

* Record elapsed wall time externally. For each changed dev scenario make ten
  distinct, compiled edits after warm-up. Record every sample, median, p90
  and rebuilt targets. Repeat the same sequence before and after. Use a
  second clean target for fresh-build comparisons. Log sccache counter
  deltas and flag cache hits on the edited crate. Never flush the shared
  compiler cache to create a cold run.
* Include a no-op, binary-only string, PR number via `HERDR_BUILD_PR_NUMBER`,
  viewer, rail, settings, host, view API and private `MAX_FIELD` change in
  [chat protocol search](../crates/sheprd-chat-protocol/src/find.rs).
  Record missing pre-split equivalents explicitly. A shared API edit should
  rebuild its consumers. Verify fresh results are correct with functional
  tests, including the new build identity and changed layout.
* Proposed pass criteria per isolated UI scenario are median ≤5 s and p90
  ≤7 s. Keep no-op under one second. Investigate repeatable regressions over
  10% in fresh, host, shared-protocol, release or test builds before proceeding.
  Track peak memory and target-directory growth. Publish mixed-edit results
  separately and report how often real changes qualify for the fast path.
* Follow [verification guidance](engineering-guide.md#verification) for
  platform CI and native checks. Compare release redraws, typing, scroll
  and memory with the [performance fixtures](../crates/sheprd-gpui/PERFORMANCE.md).
  Keep visible feedback within the [UI budget](engineering-guide.md#ui-feedback).
  Do not trade faster compiles for more work per frame.

Stop after any independently useful stage if the next boundary increases
cost or demands broad access to window internals. Keep each extraction
independently reversible. Revisit Bazel for fresh worktrees and CI after
measuring cross-directory cache reuse. Compare the same edits and features
against Cargo. A cache hit on unchanged inputs cannot establish the time to
compile a new implementation.
