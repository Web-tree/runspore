# SWL conformance fixtures

`fixtures/` is a copy of the [SWL](https://github.com/Web-tree/spore-workflow-language) repository's `fixtures/` folder at commit `370218806c7ad300b661b9d0372d8af86b9f7c3c` (2026-12-18, which adds the fixtures of the `subworkflows` profile), without its README. The format is SWL `spec/fixtures.md`. The files are not edited here: a fixture Runspore fails is either a non-conformance or a question for the standard, and the question goes to the SWL repository.

`crates/runspore-kernel/tests/swl.rs` runs the `definition` and `trace` fixtures against the native kernel. `crates/runspore-build/tests/swl_dot.rs` runs the `dot` fixtures against the build, which reads SWL-DOT as dialect `runspore/0.3`, and hands every package the build gives to the kernel, so a package the kernel would refuse fails the fixture too. Both claim the profiles `core`, `parallel` and `subworkflows`.

| Profile | `definition` | `trace` | `dot` |
| --- | --- | --- | --- |
| `core` | 10 of 11 | 19 of 19 | 7 of 7 |
| `parallel` | 28 of 28 | 27 of 27 | 10 of 10 |
| `subworkflows` | 24 of 24 | 7 of 7 | 4 of 4 |

The `definition` fixtures of `subworkflows` are also rewritten into Runspore folders, where each must give the build's own code for the rule it breaks: S1 to S6 in `crates/runspore-build/tests/endings.rs`, W1 to W6 and the valid ones in `crates/runspore-build/tests/workflow_actions.rs`. S1 needs a profile declaration, which Runspore does not have, so its child builds.

## What the runner translates

A fixture speaks SWL, the kernel speaks `runspore.workflow/0.3`. The runner is the adapter, and this is all it does:

| SWL | Runspore |
| --- | --- |
| A definition with `language`, `requires`, `routes` | A package with `format: runspore.workflow/0.3` and `outcomes`; the format says which profiles run, so `requires` is checked by the runner (`requires.unsupported`, P1) and dropped |
| A definition's shape: unknown members, an unknown kind, a missing `routes`, `signal` or `error` | Checked by the runner, because the kernel refuses to decode such a document and names no code for it |
| `subworkflows.s1` and `subworkflows.s6` | Checked by the runner: a package cannot leave out the profile, and the kernel refuses to decode an `outcome` on a node that is not `complete` |
| A workflow action `{workflow, effect}` | The same action with `"kind": "workflow"` |
| Each entry of `workflows` | A package made the same way, under the same key; a code the kernel reports for it is read after the `workflows "<key>": ` it puts first |
| A run ID with `/`, as `r1/review/1` | The same with `.`: SWL gives run IDs no format, and Runspore's hold no `/` |
| Every other validation code | Read from the kernel's `workflow.invalid` failure, whose details start with the rule and the SWL code: `W08 route.incomplete: …`, `P9 parallel.p9: …` |
| An event naming an invocation by `{node, visit}` | The invocation ID the kernel derived for `<node>/<visit>`, remembered from the invoke command that created it |
| A `result` or `resolve` with `error: "<text>"` | An `ErrorInfo` whose `message` is the text (code `action.failed` or `resolved.failed`) |
| `start` without `input` | `input: {}` |
| `cancel` | `run.cancelled` |
| Portable `invoke` for an attempt after the first | Written from the `activity.retry` command and what the first `activity.schedule` carried, since a retry repeats the same action and input |
| `cancel` command | `activity.cancel` |
| Diagnostic `signal.unmatched` | `signal.buffered` (no position waits for the signal, so the kernel keeps it) or `signal.outcome-unrouted` (the waiter does not route that outcome) |
| Diagnostic `event.duplicate-start` | The kernel's request failure `state.unexpected-start`, which leaves the state as it was |
| `nodes.<id>.output.error` as the string the event gave | The kernel records the `ErrorInfo`; the runner compares the string with its `message` |

Everything the fixtures assert about routing, positions, commands, records, results and errors comes from the kernel's decisions unchanged.

A `dot` fixture gives a `workflow.dot` and a `settings.json`. The build needs a dialect line and a package format, and binds each action to a kind, so the runner translates:

| SWL | Runspore |
| --- | --- |
| A graph with no `dialect` | `dialect = "runspore/0.3";` inserted after the opening brace |
| A settings file with `requires` and no `format` | `"format": "runspore.workflow/0.3"`, and `requires` dropped (the format says which profiles run) |
| An action with `effect`, `outcomes` and `inputSchema` | The same action with `"kind": "external"` (a step an actor does, which binds nothing else) and no `inputSchema`, which Runspore's settings do not carry; the package's action is compared without the `kind` and the default `retry` the build adds, and with the fixture's `inputSchema` put back |
| A workflow action | The same action with `"kind": "workflow"` |
| An entry of `workflows` | A workflow folder `workflows/<name>/` in the fixture's folder, translated the same way |
| A node with `routes` | The package's `outcomes`, read back as `routes` |
| `"rejected": true` | The build reports at least one problem |

Everything else in the two files is passed as written, so a settings file the standard rejects (a `kind` or `need` under `nodes`) is rejected here for the same reason.

## Fixtures the kernel does not pass as written

| Fixture | Why | Status |
| --- | --- | --- |
| `definition/core-route-target-and-incomplete.json` | Expects `route.target` and `route.incomplete` reported together. The kernel reports the first violation only (`spec/kernel.md` §2), by design | To raise with SWL: should a fixture require several codes at once? |

## Questions for the standard found while running them

- `dot/parallel-partial-optional-rejected.json` is rejected, but not only for the rule it is about: its action `step` declares no `skip` or `other` outcome, and its `complete` node `e` has an `action` in the settings. A reader that stops at the first problem never reaches the partial `optional`. Runspore reports the intended problem (`dot.optional-disagrees`) once those two are fixed. The fixture could declare the outcomes and drop `e`'s action, so that it tests one rule.
- The fixture format types a result's `error` as a string, while a `fail` node's and a run's `error` are `{code, message}`. Runspore records an `ErrorInfo` everywhere. SWL could define the result error as an object too, and the failed route's output as `{"error": {code, message}}`.
- Runspore buffers a signal no position waits for and consumes it when a waiter for its name is entered (`spec/kernel.md` §7.3). SWL core reports it `signal.unmatched` and leaves buffering to a profile it has not written. No fixture depends on a buffered signal being dropped, so both readings pass today.
