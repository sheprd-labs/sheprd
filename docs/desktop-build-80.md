# Can four in five desktop changes build in under five seconds?

**Keep Cargo and expand the experiment before migrating.** Two kinds of
fixes can avoid recompiling the desktop. The hard part is keeping that true
when a feature also changes a client, a command, a resource or a wire type.
The [earlier Bazel comparison](desktop-build-plan.md#could-bazel-replace-the-split)
spent roughly the same time rebuilding the same host.

## Define success before measuring it

Use the first warm Linux dev build after each desktop-affecting change at
default features. Start at Cargo invocation and stop at successful exit
with a linked executable. Require correct build identity and behavior.
Count failed builds, required adapter changes that miss the deadline and
stale binaries as misses. Keep cold builds, tests, checks and no-ops separate.
The cutoff is strictly below 5.000 s. Report developer commits and integrated
changes separately.

At `1898a67ef4`, 1,430 of the latest 2,000 non-merge Rust edits touched
tracked desktop inputs. This is a **path screen**, not 1,430 measured
builds. It implies a target of **1,144 hits** and at most **286 misses**.
If all 570 outside edits were free, reaching 80% of all 2,000 would still
require 1,030 desktop hits. The narrower desktop denominator avoids giving
credit for unrelated work.

| Mutually exclusive class | Edits | Example hit budget |
| --- | ---: | ---: |
| Host Rust alone | 589 | 560 |
| Data, possibly host Rust | 165 | 155 |
| Other library Rust without host Rust | 216 | 190 |
| Host and library Rust | 348 | 239 |
| Build inputs, including manifests | 112 | 0 |
| Total | 1,430 | 1,144 |

Build inputs take precedence, then library Rust, then data. The allocation
is an example with no margin. Even perfect results in the first two rows require
390 of the 564 library changes if all 112 build changes miss. The latest
500 Rust edits are tougher in this respect. Of 295 matches, 149 touch
library Rust outside the build class. Even perfect host and data results
need 106 of these 149 to reach 236.

A separate view of the latest 1,000 first-parent changes gives 704 matches
and a target of 564. Losing all 132 build-input changes leaves room for
only eight more misses. At 90% reliability among eligible builds, aim to
make at least 1,272 developer edits and 627 integrated changes eligible.
That requires at least 55 of the integrated build-input changes to qualify.
Audit effective Cargo feature and dependency changes before classifying
lockfile or manifest edits as expensive.

## Why file lists run out of room

Even granting perfect isolation to all 21 [candidate groups](desktop-crate-boundaries.md)
together, only 321 of 1,430 changes touch just their host files and no
other tracked inputs. Picking files with hindsight gives a starker test.
Select a set of paths. A change qualifies only when every host path it
changes is selected. Treat every other cost, including dependencies, as
zero. Solve once for the fewest paths and separately for the fewest lines
in selected files. Repeat for the fewest dependency packages with all
host work free.

| Minimum for 1,144 eligible edits | Other costs free | All 112 build edits slow |
| --- | ---: | ---: |
| Host files out of 2,239 | 684 | 808 |
| Host lines out of 632,390 | 256,704 | 302,719 |
| Other libraries | 7 | 9 |

These are independent optima under a whole-file model. They measure how
widely fast builds must work. They neither prescribe moving that many
lines nor guarantee a build time. A function extraction can cover part
of a file. In the stricter case one optimal dependency set includes chat
protocol, remote control, client, control protocol, GitHub, remote, traces,
T3 and automation. This set has zero slack.

Fit the smallest file set to the older 1,135 matches. The solver selects
591 files covering 908. On the next 295 matches the same set covers
**104 (35%)**. A separately optimized seven-library set retains 240 of
295 with all host work free. The first-parent file set retains 60 of 145.
Ties can select different sets. These are retrospective time splits.

Prefer stable ownership across directories. Count one area for each
top-level host module and each other changed library. Give data no extra
cost and exclude build changes. Of 1,430 edits, 676 touch at most one
area, 915 at most two, 1,087 at most three and 1,179 at most four. If
chat and control are split one level further, four areas cover 1,118
and five cover 1,177. These counts indicate the need to handle mixed
changes. Areas are neither compiler units nor necessarily parallel.

## Measured in a disposable desktop build

At the pinned revision, move check evaluation into a sibling of the host.
Keep `Proof`, its serialization, constructor and verdict in the protocol.
Move the prompt clock and speaker grouping predicate into a second sibling.
The launcher passes three functions to the host. Only the launcher depends
on these implementations. The scratch-only startup hook uses a global
`OnceLock`. A production version needs explicit inputs at all entry points,
including embedded startup and ACP consumers.

Replay the 13 successive check implementations and tests from #2883 in Git
order, then port the two timestamp changes from #2895 to the new functions.
These are adapted deltas against a fixed tree. The visibility, sender and
observed-time inputs are already supplied by the host adapter. No other
host changes are included. This measures the benefit **after** that boundary
exists. It does not time entire PRs or the cost of introducing the adapter.

| Same 15 deltas, separate passes | Under 5 s | Median | p80 | Max |
| --- | ---: | ---: | ---: | ---: |
| Fixed identity | 14 | 4.08 | 4.38 | 6.83 |
| Vary identity, strip debug at link | 14 | 3.89 | 4.07 | 5.38 |
| Vary identity, normal dev link | 14 | 3.86 | 4.55 | 5.13 |

All times are seconds. Each pass missed a different edit. Twelve of 15
passed all three times. Each pass had a no-op below one second. Cargo
rebuilt exactly the changed sibling and executable, reusing both the host
and protocol. The executable including linking took a median 3.26 s in
the last pass, the changed library 0.14 s. Stripping debug data reduced
file size from 1,196 to 727 MB without improving the hit count. Retain
debug information. The runs were sequential under varying load.

| Implementation | Earlier original | New, normal dev with stamp |
| --- | ---: | ---: |
| `72371abfad` failed check count | 58.21 s | 3.76 s |
| `9968e43d3e` steered prompt | 31.74 s | 3.65 s |
| `1ac550d41e` consecutive prompts | 33.70 s | 3.73 s |

The [original measurements](desktop-build-plan.md#smaller-fixes) used full
fixes at a different time. These comparisons show scale, not a paired
speedup. The varying identity is a launcher-only compile-time revision
string verified in the executable. The scratch archive has no Git directory
and does not exercise actual Git watches, PR lookup or platform resources.

Two synthetic controls used the normal stamped build.

* Toggle the last evaluator fix and the grouping fix together six times.
  All six passed in 3.48–3.99 s, median 3.84 s. Only the two siblings and
  launcher rebuilt. Repeated toggles test the build graph, not six new commits.
* Add a public method on the protocol's `Proof` and call it from the
  launcher. The executable returned the new value. Cargo rebuilt 30
  targets in 35.35 s, including 22.24 s in the desktop host.

The Linux Ryzen 9 9950X3D used Rust 1.100.1, the dev profile, default
desktop features and LLD. Each pass used Cargo build with `--locked`,
`--timings` and `--message-format=json`. The 80th percentile is the twelfth time
in sorted order. Binary probes, hashing and tests ran outside the timer.
All 44 extracted evaluator tests and two adapted timeline tests passed on
the final scratch code. The probes check representative outcomes. They do
not verify every revision's full behavior, the native UI, other entry points
or cross-platform parity. Production packages and app behavior are unchanged.

## Next experiment and stop conditions

1. Move [Git identity](../crates/sheprd-gpui/build_identity.rs) and its
   watches to the real launcher as in the [build plan](desktop-build-plan.md).
   Test actual commit and PR changes. Require correct build information,
   a fresh host and sub-second no-ops. A prior PR-only change cost 23.26 s.
2. Replay `13240c4ae2` from its parent. This Auto fix spans decision logic,
   chat state, rendering, control dispatch and two locales. Put the decision
   and recommendation logic behind typed inputs, with no GPUI dependency.
   Keep windows and socket ownership where they are. Let the launcher
   supply the implementation to the UI and control adapters. Isolate
   [catalog generation](../crates/sheprd-gpui/locales.rs) from the host.
   Keep validation of keys and translations. Include every changed caller
   and the link. Verify ready, stop and resume behavior. Follow with
   `20cb5b3700` for sidebar search and `05496bacdd` for a shared contract.
   Record any newly required shared edits as part of the same build.
3. Aim for 0.5 s for Cargo, 1.0 s for the longest chain of changed libraries,
   3.0 s for the launcher including linking and 0.5 s margin. The launcher
   already exceeds that allocation at the median. Profile the link and
   reduce executable work before widening the experiment. Where a stable
   contract really changes, rebuild all consumers. Never hide invalidation.
4. Freeze the design before scoring the next 200 consecutive qualifying
   developer changes. Keep each parent warm, apply the entire change once
   including build identity, and record first-attempt time, units, platform,
   load and correctness. Require at least 160 valid hits. Separately measure
   first-parent changes and report p50, p80, p95 and misses by class. A
   single passing window is an observed rate. Check additional windows for
   stability because edits on one PR are correlated. Hold broad migration
   until this passes and the [functional gates](desktop-crate-boundaries.md#rollout-gates)
   pass as well.

## Reproduction notes

Download the [80% study archive](desktop-build/Sheprd-80-study.zip) for
timing samples, probes, a scratch replay, the input list, per-change CSV
and exact optimization models. Extract it outside the checkout and follow
`README.md` for the timing and history runs. The [experiment index](desktop-build-plan.md#experiment-downloads)
links the earlier controls and renderer pilot.

For developer edits take the first 2,000 non-merge changes to Rust under crate source
directories in Git log order (December 6–29, 2026). For integrated changes
use the latest 1,000 first-parent diffs (November 28–December 29). Keep
repeated commits and do not combine the two views. Intersect paths with
current Linux dep-info. Guard root manifests, lockfile, toolchain, Cargo
configuration and manifests and build scripts for included packages.
Ignore Git identity and the launcher main file in this screen. The latter
last changed before the sample. These rules differ from the earlier
deduplicated host study. Old paths, deletions, inline tests, configuration,
platforms and generated inputs can misclassify changes.

For each distinct path set use a binary variable for coverage, constrained
to be at most each member's inclusion variable. Require the weighted sum
of covered sets to reach the target. Minimize the cost of included members.
The reported integer upper and lower bounds match. The archive gives
exact memberships as well as the train and later-period splits.
