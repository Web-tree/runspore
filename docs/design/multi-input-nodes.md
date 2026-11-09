# Multi-input nodes: SWL standard and Runspore

Design record of the grill held from 2026-11-02 to 2026-11-04. A step can now take input from several branches that run at the same time, and it says how many of them it needs before it starts. The workflow writes this with plain DOT arrows and one setting on the step, with no separate fork or join step: `{a b} -> d; d [need="all"];`. The first version offers `all`, `any` and a number. A failed step with no `failed` arrow now fails the run at once, in every workflow written for the new version. Runspore implements it on the branch `multi-input-node`; see Implementation status. The diagram is at [multi-input-nodes-visual.html](multi-input-nodes-visual.html).

Input documents: the research handoff [`2026-11-01-swl-multiple-incoming-handoff.md`](https://github.com/Web-tree/make-local/blob/main/docs/research/2026-11-01-swl-multiple-incoming-handoff.md) in make-local, and [`parallel-branch-failure-default.md`](../research/parallel-branch-failure-default.md) in this repository. The proposal to SWL is [RFC 0001](https://github.com/Web-tree/spore-workflow-language/pull/7), for [issue #6](https://github.com/Web-tree/spore-workflow-language/issues/6).

## Implementation status (2026-11-09)

Runspore runs the `parallel` profile for documents in the format `runspore.workflow/0.3`, written in the dialect `runspore/0.3`. Older documents and their runs are unchanged: the golden traces replay byte for byte.

| Part | What works | Evidence |
|---|---|---|
| Kernel | Splits, gathers with `need`, `optional` and `losers`, `drop` steps, the outcome `unmet`, `run.cancelled` and `activity.cancel`, the statuses `stopping` and `cancelled`; state `runspore.state/0.2` | SWL kernel fixtures 83 of 84, golden traces |
| Build | `a -> {b c}`, the gather found by graph shape, 22 diagnostic codes | SWL DOT fixtures 17 of 17 |
| Store, host, CLI | `activity.cancel` in `commit_turn` (S36), `status` with `positions[]` and `pending`, cancel as a kernel event, `resolve` naming a step when several are open | store conformance 36 of 36, `crates/runspore-cli/tests/parallel.rs` |
| ml-workflow plugin | The run line names each branch and needs you when any branch does; the skills act on each branch in `positions` | `test/view.spec.ts` |

Not done yet: the live view lights one node, the first branch's, and the `author` skill does not yet write splits.

## Changes after review (2026-11-04)

A read-through of the first proposal against the whole SWL draft changed these points. The decision sections below keep the grill's wording; where they differ, this list wins.

| Change | What it replaces |
| --- | --- |
| **A gather is found from the shape of the graph, and `need` defaults to `all`.** The build already has to find where a split's branches meet to check them, so the author writes `need` only for `any` or a number. Writing `need` on a step that isn't a gather is an error. | L1's "without `need`, several arrows stay either/or". Either/or is now what the build concludes when the arrows can't be taken at the same time. |
| **A gather can be a step of any kind**, including `complete`, so `{a b} -> done` finishes a run in parallel without a dummy step. A `complete` or `fail` gather must not be able to miss its need, because it can't have an `unmet` arrow. | The open thread "which kinds can be a gather". |
| **A split is written only as a group**, `a -> {b c}`. Two separate arrows with the same result stay a duplicate-route error, so a forgotten `on="failed"` can't become a split by accident. | The routine choice saying the two forms mean the same. |
| **R9 applies only when the gather can leave losers**: `need` is `any` or a number, or a required branch can reach a `drop` step. With `need="all"` and no `drop`, nobody is left to stop, so an unsafe step in a branch is fine. | R9 as written, which rejected every such workflow. |
| **Branch order follows the route array, which is sorted by step ID.** | "Ascending key order" with an unsorted array. |
| **`end` is renamed `drop`**, so it isn't confused with `complete`, and a `drop` step outside every branch is rejected. **`inputs` is renamed `arrivals`**, and the thing itself is called an arrival, so "input" keeps its two existing meanings. | The working names `end` and `inputs`. |
| **`from` is null at a gather**, as at `start`. The gather reads `arrivals`. Later steps read `nodes.<gather>.arrivals`, and may read `nodes.<branch step>` as in any run, with a missing path if the step didn't run. | R7's second half, and the open thread about later steps. |
| **A signal matches a waiting position, whatever the run's overall status is.** | Nothing; this was missing. |
| **The failing run gets a status, `stopping`**, while an unsafe step finishes (L6). If that step's result is unknown, the run shows `needs-intervention` and ends only after the person resolves it. The same happens when a sibling branch is already parked on an unknown result when another branch fails. The RFC proposes this for `core` too, so `spore cancel` and a failure treat an unsafe step alike. | L6's silence on status and on the unknown case. |
| **The input and output format check leaves this design** and becomes SWL [#8](https://github.com/Web-tree/spore-workflow-language/issues/8): both checks, in the transition, with a declared schema dialect. Runspore follows whatever lands there. | The routine choice "a step gets an input format". |
| **The merge rule and the fixture format** are prerequisites for the spec text, filed as SWL [#9](https://github.com/Web-tree/spore-workflow-language/issues/9) and [#10](https://github.com/Web-tree/spore-workflow-language/issues/10). | Nothing; they were assumed. |

A second, independent review of the RFC on the same day added these, all now in the RFC:

| Change | What it replaces |
| --- | --- |
| **`fail` and `drop` steps belong to no branch**, so one `fail` step can be shared by steps inside and outside a split. | R3's literal reading, which rejected every workflow with a shared failure step. |
| **Met and unmet are decided by branches, not by counting.** Met: every required branch arrived and every optional branch arrived or dropped (and, for a number, the count is reached). A dropped optional branch therefore no longer blocks the gather. With `losers="wait"`, neither decision is taken until every branch has finished. | "Met when arrivals reach `need`", and the contradiction between L3 and the unmet rule. |
| **An unmet gather still records its arrivals** and sets `from` to `{gather, unmet}`, so the `unmet` arrow's target can read who arrived. | Silence. |
| **A dropped optional arrival reads as `null`**, so a step can read it without a `default`. | L2's "a read of an optional input with no `default`" rejection, which could never be satisfied because the mappings have no fallback. |
| **A `drop` step is never entered**: no visit, no `nodes` entry. A branch must have a path to its gather, so a branch that only drops is rejected. | Silence on visits; R5's "a path to drop suffices". |
| **A nested split's gather must lie inside its branch**, and a step is the gather of at most one split (new R13). `unmet` on a non-gather, or on a gather that can't miss its need, is an error. | Silence. |
| **While `stopping`, the unsafe step still receives the stop request**; a person can interrupt it, but the run waits for a known result. A retryable failure ends the run with no new attempt, `resolve retry` keeps the run stopping, and a second cancel changes nothing. This changes today's `spore cancel` trace for a running unsafe step. | L6's "only that step finishes" without the request, and the claim that core traces are unchanged. |

## Terms

All setting names in this document (`need`, `optional`, `unmet`, `losers`, `drop`, `arrivals`, `stopping`) are working names. They can change while the proposal is discussed in SWL.

- **Branch** — One of the paths running at the same time after a split. Each one behaves like an ordinary one-step-at-a-time run. *Avoid:* thread, token, strand.
- **Split** — One result sent to several steps, which then start together: `build -> {a b}`. *Avoid:* parallel step, fan-out node, fork node.
- **Gather** — The step where a split's branches meet. The build finds it from the graph. It takes one arrival per branch and waits for all of them unless `need` says otherwise. It is not a separate kind of step, and it can be a step of any kind. *Avoid:* merge (that is either/or paths with one arrival), sync, join node.
- **Arrival** — What one branch delivers to a gather: the result name and the output. It is named after the branch's first step. *Avoid:* input (that word already means a run's input and a step's input mapping), port, handle.
- **Loser** — A branch still running when a gather already has what it needs, or can no longer get it. *Avoid:* cancelled branch (it may be waited for instead).
- **Drop step** — A step of kind `drop`. It ends its branch and delivers nothing. *Avoid:* end (too close to `complete`), sink, no-op.

## Why

The goal, in the words that started this work: "make a node support multiple inputs and have an ability to decide, when the node will be activated", with something like "on first event", "on all", "on each", and maybe a filter or the node deciding for itself. The instruction was to check the research, because best practice could be worth more than that first idea.

Today neither Runspore nor the SWL draft can do this. A run is at exactly one node (Runspore decision M06 in [spec/README.md](../../spec/README.md); SWL `spec/execution.md` §1), so nothing can arrive at the same time as anything else. Several arrows into a step mean either/or. Waiting for several inputs therefore needs concurrency as well, and the open Runspore issue for that is [#186](https://github.com/Web-tree/runspore/issues/186) (Fork, join and awaiting child runs).

## The design at a glance

```dot
digraph "example" {
  dialect = "runspore/0.3";                 // placeholder version
  start = "build";

  build -> {a b c};                         // one result starts three branches

  a -> d;                                   // plain arrows into the gather
  b -> d;
  c -> d [on="ok", optional=true];          // d can start without c's arrival
  c -> skip [on="no"];                      // c finished, delivers nothing
  c -> skip [on="failed"];                  // a failed c is harmless

  b -> fix [on="red"];                      // a retry path inside branch b
  fix -> d;                                 // still branch b, still one arrival

  // d is the gather: the build sees that a, b and c meet there.
  // It waits for all of them, so no need="all" is written.
  skip [kind="drop"];
  d -> done;
  done [kind="complete"];
}
```

The three things an author writes each live in one place:

| What | Where | Example |
| --- | --- | --- |
| How many arrivals a step needs, when not all | On the step | `need="any"`, `need="2"`; `all` is the default |
| Which result counts | On the arrow, already the job of `on` | `a -> d [on="yes"]` |
| Whether one input may be missing | On the arrow | `c -> d [optional=true]` |

The worked examples the syntax was tested against, by hand:

| Workflow | How it is written |
| --- | --- |
| All branches, then a next step | `build -> {a b}; {a b} -> d;` |
| All branches, then the run is done | `build -> {a b}; {a b} -> done; done [kind="complete"];` |
| Retry inside a branch | `b -> fix [on="red"]; fix -> d;` counts as branch `b` |
| First to finish wins (three steps fetch one file from three servers) | `build -> {a b c}; {a b c} -> d; d [need="any"];` |
| Two of three answer yes | `{a b c} -> d [on="yes"]; {a b c} -> skip [on="no"]; skip [kind="drop"]; d [need="2"]; d -> rework [on="unmet"];` |
| Two approvals in any order | The same as the first row, with waiting steps as the branches |
| One arrival may be missing | `c -> d [on="ok", optional=true];` plus an arrow for `c`'s other results |
| Mixed: `a`, and either of `b` or `c` | `build -> {a x}; x -> {b c}; {b c} -> p; p [need="any"]; {a p} -> d;` |

## Locked decisions

### L1. Plain arrows, one setting on the step (Q1 → C)

**Decision.** A step says it takes several inputs with `need`. The arrows into it stay plain. Without `need`, several arrows stay either/or, exactly as today. With `need`, the build works out the inputs by tracing branches from the split, so a branch's retry path is still one input. A step reads an input as `inputs.<first step of the branch>`.

**Why it won.** It was the shortest in all the workflows worked through, and it keeps each concern in one place. The build has to trace branches anyway to catch hangs, so it can derive the inputs without any names. `{a b} -> d` also keeps its DOT meaning, which the Graphviz docs define as equal to two separate arrows; the setting on the step is what says they are not alternatives.

**Rejected.**

- *A separate fork step and join step, paired and validated (the research's recommendation, option D).* Rejected in discussion: the step itself should say that it accepts several inputs. This design keeps the benefit, because the build still checks branches, and drops the extra step. Its build rules are adapted below.
- *A rule on the target with no branch checks (research option B).* A step behind an either/or path would wait forever, unless the engine also tracked skipped paths, as Airflow and BPEL do.
- *Free fork and join with few checks (research option A).* Hangs and accidental double runs would reach production.
- *A name on each arrow: `a -> d [input="a"]`.* A name you choose survives renaming a step, but every arrow gets another attribute, and names can contradict the graph, which needs its own errors.
- *DOT ports: `a -> d:a`.* The same as the name on each arrow, with a Graphviz warning for every input and grammar changes in both Runspore and SWL.
- *A condition on the step: `d [when="a and b"]`.* The most flexible, but it repeats the graph inside a string and adds a small language to the standard. It was clearly better in only one workflow, the mixed one, which still works with a nested split and one extra step. It can be added later as another value.

### L2. Optional inputs wait, then start without (Q3 → B)

**Decision.** `optional=true` on an arrow means the gather waits for that branch to finish, and if the branch did not end on that arrow, the gather starts without its input. Giving the same inputs whatever the timing is the point of this rule.

| Situation, with `need="all"` | What happens |
| --- | --- |
| `c` finishes on its optional arrow | `d` starts with `a`, `b` and `c` |
| `c` finishes with another result that goes to an end-of-branch step | `d` starts with `a` and `b` |
| `c` is still running when the others have arrived | `d` waits |
| `c` fails, and its `failed` arrow goes to an end-of-branch step | `d` starts with `a` and `b` |
| `c` fails with no `failed` arrow | The run fails (L5) |
| A required branch ends at an end-of-branch step | The number can't be reached, so `d` does not run and the run takes its `unmet` arrow |

The build rejects:

- `optional` beside `need="any"` or a number, because the number already allows missing inputs.
- A gather whose arrows are all optional, because it could start with nothing.
- A branch with several arrows into the gather where only some are optional.
- `optional` on an arrow into a step without `need`.
- A read of an optional input with no `default`.

**Rejected.**

- *Start as soon as the required inputs are there, and use the optional one if it has already arrived.* This starts fastest, but the step's data then depends on which finished first, which is what the research warns about.
- *Leave `optional` out of the first version.* The safest choice, but it drops a case that was wanted.

### L3. Each gather chooses: stop the losers, or wait for them (Q4 → B)

**Decision.** A gather has a setting, `losers="stop"` by default or `losers="wait"`. With `stop`, the losers are stopped and the next step starts at once. A late result is stale and never recorded as an arrival. With `wait`, the gather starts only after every branch has finished, and their results are passed to it as inputs too, so the step gets the same inputs on every run.

Not asked in the grill, so open to objection: passing waited-for results as inputs was settled in Q4's discussion, and the same setting applying when the run takes the `unmet` arrow is a proposal that no question covered.

**Rejected.**

- *Always stop.* Simpler, but a stop is only a request, and some work can't be stopped safely.
- *Always wait.* The safest, but it makes a race pointless, because you still wait for the slowest branch.
- *Leave them running and ignore their results.* The easiest to build, and the behaviour that catches people out in AWS Step Functions: work keeps running that nothing tracks.

### L4. The build rejects stopping an unsafe step in a race (Q6 → A)

**Decision.** `unsafe` is the existing label for an action where running it twice could do harm, such as charging a card. If a gather's `losers` is `stop` and one of its branches contains an unsafe step that could still be running when the gather decides, the build rejects the workflow and asks for `losers="wait"`. L6 covers the case where the run fails instead.

**Rejected.**

- *Allow it, and hold the run for a person if the result is unknown.* It never hides an unknown result, but it can pull a person in for work the run no longer needs, and it adds rules and tests. The check can loosen into this later without breaking workflows.
- *Allow it, record the stop, and continue.* The run would continue without knowing whether the work took effect, which is what the label exists to prevent.

### L5. A failure with no `failed` arrow fails the run, everywhere (Q7 → A, Q8 → A)

**Decision.** In workflows written for the new version, a step that fails with no `failed` arrow ends the run as failed, at once. A failed step means its tries ran out, it reported a failure that leaves no tries, or its input or output did not fit the format. The other branches are stopped, apart from the exception in L6. This applies inside branches and to ordinary steps outside them. Workflows already written, and their runs, keep today's behaviour.

A `fail` step ends the run the same way. An author who wants a failure tolerated draws a `failed` arrow: to an end-of-branch step, to a retry path, or to a waiting step that asks a person.

**This reverses an earlier decision for new-version workflows.** Decision L3 in [C07](c07-four-kinds.md) said that a step which can't recover waits for a person's decision, and recorded the answer "only that step waits for your decision; independent steps continue, dependants wait" (Q18). It gave its reason as well: a failed run can't be picked up again, so a crash loop or a failed resume could end hours of work. That reason still stands as the cost of this decision (see Risks). C07 stays true for existing workflows, and `spore resolve` stays for the case below.

**What still waits for a person.** An `unsafe` step whose result is unknown, for example after a crash, still waits. That isn't a failure: nobody knows what happened, and the SWL draft requires the wait (`spec/execution.md` §4). It holds only its own branch.

**Why.** The person deciding said that a failed step should not wait for anything. Of the 17 systems researched, 11 end the run as failed without asking anyone, and the SWL draft already says so. See Verified facts for the split.

**Rejected.**

- *Other branches finish, dependent steps don't run, then the run fails (GitHub Actions, Airflow).* It keeps the other branches' results, but keeps spending time and money on a run that is already going to fail.
- *Only that branch waits for a person (today's rule, Camunda 8, Cylc).* It never loses work, but a run can sit waiting until someone notices.
- *Only steps inside branches fail the run, and ordinary steps still wait.* A smaller change that keeps the safety net, but the same failure would mean two different things, and Runspore would still disagree with the standard.

### L6. A failing run lets an unsafe step finish (Q9 → B)

**Decision.** When the run is about to fail while another branch is in the middle of an unsafe step, only that step finishes. Everything else stops at once, and then the run fails, with that step's result in its record. This applies to a failure with no arrow and to a `fail` step, and it overrides `losers`.

**Rejected.**

- *Stop it anyway, and record that its work may or may not have happened.* Truly immediate, and what `spore cancel` does today, but it can leave you not knowing whether a charge went through.
- *Hold the run and ask a person.* That brings back the waiting ruled out in L5.

## Routine choices

- **The first version's values are `need="all"`, `"any"` and a number (Q2 → A, B).** All and a number share one mechanism, since `any` is 1. *Each* and a *custom rule* are left out; see Deferred.
- **A result that doesn't count goes to an end-of-branch step (Q5 → A).** `a -> drop [on="no"]` with `drop [kind="end"]`. An arrow into a gather therefore always means something was delivered, and every result still has an arrow, so the build keeps catching forgotten ones. Several branches may share one such step. A result with no arrow was rejected because a misspelled result name would quietly end a branch. An arrow to the gather marked as not counting was rejected because the drawing would show an arrival that doesn't happen. Sending every result to the gather was rejected because it gives up "two yes answers".
- **A step gets an input format.** It sits next to its output formats and is checked just before the step starts, against what the step actually receives. A misfit behaves like a bad output: the step takes its `failed` arrow, and without one the run fails. It was added because the person deciding said inputs and outputs have to be validated, and because what a step receives can now differ between runs.
- **A split is one result sent to several steps.** `a -> {b c}` and `a -> b; a -> c` mean the same, as DOT defines them. The build still reports a duplicate route unless those paths meet at one gather, so a typo stays an error.
- **If the number can no longer be reached, the run takes the gather's `unmet` arrow** without running the step, like the reserved `exhausted` result. The build requires this arrow whenever a branch can end without counting.
- **An arrival is not a visit.** A gather counts one visit per activation, so many branches can't use up `maxVisitsPerNode`.
- **Going back after the gather means rerunning the whole split.** A branch can be entered only from its split. Retries inside a branch still work. Each new activation starts clean, and a result from an earlier one is stale.
- **Several steps can be open at once.** `status` lists all of them. Several in-session steps can be open together, and the actor works them in turn or hands them off. The output for runs with one position doesn't change.
- **The work order follows the SWL governance rules.** First an SWL issue and a draft proposal; then Runspore built against it as proof; then spec text and tests land together. Runspore's dialect uses the same vocabulary in a new version. Existing workflows and runs keep working, as `spec/kernel.md` requires of every new format.

## Build rules

These adapt the research's rules V1 to V9 to a design with no join step. Region(b) is everything reachable from a branch's first step without passing the gather. These rules have never been run, so expect changes during implementation.

| Rule | The build rejects |
| --- | --- |
| R1 | A split whose paths don't all meet at one gather, reported as a duplicate route; a gather with fewer than 2 branches |
| R2 | Two branches of one split that share a step, `fail` and `drop` steps excepted (they belong to no branch) |
| R3 | A step in a branch that routes outside its branch, except to the gather, `fail` or `drop`; a route into a branch from anywhere but its split; an arrow into a gather from outside its branches |
| R4 | A `complete` step inside a branch |
| R5 | A step in a branch with no path to the gather, `fail` or `drop`; a branch's first step with no path to the gather at all |
| R6 | A `need` other than `all`, `any` or 1..M, where M is the number of branches; `need`, `optional` or `losers` on a step that isn't a gather; a route list that isn't sorted or repeats a step |
| R7 | A read inside a branch of another branch's steps (reads from after the gather are allowed; see Changes after review) |
| R8 | Two branches of one split that wait on the same signal name |
| R9 | `losers="stop"` on a gather that can leave losers and has an unsafe step in a branch (L4, narrowed; see Changes after review) |
| R10 | The `optional` combinations in L2 |
| R11 | A gather that can miss its number with no `unmet` arrow; a `complete` or `fail` gather that can miss its number |
| R12 | An arrow to a `drop` step from a step that is in no branch |
| R13 | A step that is the gather of two splits; a nested split's gather outside the branch that holds the split; an `unmet` arrow on a step that isn't a gather, or on a gather that can't miss its number |

## How a run behaves

1. Without a split, a run behaves as it does today, except for L5 in new-version workflows.
2. A split is one transition. It enters branches in ascending key order, and commands follow that order, so a run replays the same way. Layout never affects order.
3. An arrow into a gather ends the branch and records an arrival: the branch, the result name, and the output.
4. After each arrival or branch end, the gather decides, once per activation. It is **met** when the arrivals reach `need` and every optional branch has finished, or when `losers="wait"` and every branch has finished. It is **unmet** when the arrivals plus the branches still open can no longer reach `need`.
5. On met, losers are stopped or waited for according to L3, and the step starts with its inputs. On unmet, the same setting applies (proposed, see L3), and the run takes the `unmet` arrow without running the step.
6. A failure with no arrow, or a `fail` step, ends the run according to L5 and L6.
7. "First" means first accepted in the run's event order, not first finished in wall-clock time. Events for a run are already serial, so test traces can compare by event order.

## Verified facts

Established by looking, not by asking.

- **DOT has the syntax.** The [grammar](https://graphviz.org/doc/info/lang.html) allows ports and a subgraph on either side of an edge, and says `A -> {B C}` is equivalent to `A -> B` and `A -> C`. Graphviz rendered both forms, using the WebAssembly build @viz-js/viz 3.11.0. An undeclared port prints "port … unrecognized" as a warning and still draws the graph. Grouping prints no warning.
- **Groups are rejected today.** Runspore's parser refuses subgraphs and ports (`crates/runspore-build/src/dot.rs`, `spec/dot.md` §2), and SWL-DOT says it must (`spec/notation.md` §2). SWL lets a frontend accept more when the meaning is unambiguous. So `{a b}` needs a grammar change in both, or authors write two arrows until then.
- **Input and output formats today.** Step output formats exist and are checked ([spec/schema.md](../../spec/schema.md), [C12](c12-output-schemas.md), [#17](https://github.com/Web-tree/runspore/issues/17), Output schemas on agent steps). Run input formats exist and are checked ([#64](https://github.com/Web-tree/runspore/issues/64), Input schema: spore start checks a run's input). Step input is not checked: C12 decision R11 and `docs/06-graph-semantics.md` defer it, and no issue was found for it.
- **SWL places the formats differently.** `spec/definition.md` puts `inputSchema` and `outputSchemas` on the action contract, while Runspore puts output formats on the node.
- **Runspore and SWL disagree on failure today.** In a 0.2 document, a step with no `failed` arrow goes stuck and waits for a person (`spec/kernel.md` §3, §7.4). In SWL, the run "becomes terminal `failed`" (`spec/execution.md` §3). L5 removes this difference for new workflows.
- **What other systems do by default.** From [the failure research](../research/parallel-branch-failure-default.md), which marks its inferred and unconfirmed entries:

  | Default | Count | Systems |
  | --- | --- | --- |
  | Run fails, everything stops at once | 3 | Step Functions, Serverless Workflow, n8n |
  | Run fails, other work finishes, dependent steps don't run | 6 | GitHub Actions, Argo, Airflow, Dagster, Logic Apps, Jenkins |
  | Run fails if the code doesn't catch the error | 2 | Temporal, Durable Functions |
  | Failed path waits for a person | 3 | Cylc, Camunda 8, ecFlow |
  | No complete answer in the source | 3 | BPMN 2.0, SCXML, XState |

- **The single position ran through the code.** `State` holds one `position` and one `invocation` (`crates/runspore-types/src/model.rs`), used in the kernel, trace, host, CLI view and build. The implementation added `RunState`, with one position per branch, beside it, so old runs still replay byte for byte (`spec/kernel.md`, Versions).
- **Stopping one step has a base to build on.** `spore cancel` already stops every running attempt of a run (`spec/host.md`), and per-branch stopping is new.
- **The mappings have no comparison operators.** They offer `$get`, `$literal`, `$if`, `$uuid`, `$json` and `$join` (`crates/runspore-kernel/src/mapping.rs`). SWL's expression profile is only a name so far. That is why a custom rule is deferred.

## Risks

- **Long work can be lost.** This is the cost of L5, which reverses C07 for new-version workflows. One unhandled failure ends the run, and a failed run can't be picked up again. C07 also rejected a drawn "what now?" waiting step as the workaround: every step grows an extra node, and going back through an arrow is a new visit, with a new effect key and a fresh conversation. Long Claude steps are the most exposed. Reference workflows and the plugin's guidance need updating to draw `failed` arrows deliberately.
- **A hung unsafe step can hold a failing run open** when it has no timeout (L6). A hung branch with no timeout can also hold a gather forever. Timers are outside the first version.
- **Little of this has run outside tests.** The behaviour is checked by SWL's fixtures and Runspore's own tests, not by real workflows yet.
- **Criss-crossing graphs can't be drawn.** `a -> d; b -> d; b -> e` is rejected, so some overlap is lost. The rules can loosen later.
- **Two branches can't share a step.** The work needs a second step, which can reuse the same action.
- **Mixed rules need an extra step**, and every activity needs an action, so the extra gather needs a trivial one.
- **SWL requires independent evidence** before a release (GOVERNANCE.md step 5). Runspore alone isn't enough for a tagged snapshot. The TypeScript draft in the SWL repository is the obvious second implementation.

## Deferred

No question was deferred during the grill. These were left out of the first version on purpose. The build rejects any value it doesn't know, so adding them later breaks nothing.

- **Each: run the next step once per arrival.** The copies multiply through every later step, and the first to reach the end would finish the run while others are still working. Reopens with a concrete workflow that placing the step inside each branch can't serve.
- **Custom rule: a condition, or a step deciding for itself.** A condition needs an expression language, and a step that decides on each arrival shares the "each" problem and can't be checked for ever saying go. Reopens with a concrete workflow, or once SWL defines its expression profile.
- **Criss-crossing graphs** (research open question 1). Reopens if real workflows keep hitting the limit.
- **Lists decided at run time** (Map, dynamic fan-out), timers, compensation, and waiting for child runs from [#186](https://github.com/Web-tree/runspore/issues/186).
- **Allowing a stop of an unsafe step with a person's answer** (L4's rejected option). Reopens if refusals prove too strict.

## Open threads

- **Final names** for `need`, `optional`, `unmet`, `losers`, `drop`, `arrivals` and `stopping`, and the version strings. They are being settled in the SWL proposal. The resolved threads (how later steps read a gather's arrivals, which kinds can be a gather, where the format check lives) are in Changes after review.
- **The status of a stopped step** (research open question 3). Today it would report a generic failure.
- **Whether to clear `nodes` entries** for a split's branches when it starts again, or scope them per activation (research open question 5).
- **Whether `parallel` needs `timers`** for a conformance claim (research open question 6), given that a branch can wait forever.
- **Whether a failed run should become resumable.** This would remove most of the cost of L5, and it isn't part of this work.
- **A required branch that ends at a `drop` step with `need="all"` and no optional mark** takes `unmet`, which is what the table in L2 says; the wording in the standard should state it directly.
