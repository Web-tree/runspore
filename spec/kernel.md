# Kernel semantics 0.1 and 0.2

The kernel is one pure function:

```text
transition(identity, graph, snapshot?, event, limits) -> decision | failure
```

It performs no I/O, reads no clock, and uses no randomness, floating point, threads,
or unordered collections. The same request yields the same bytes on every host. Wire
types are in `crates/runspore-types` (`model`, `reducer`); this file specifies behavior.

## Versions

The kernel speaks semantics `0.1` and `0.2` and accepts workflow documents in format
`runspore.workflow/0.1`, `runspore.workflow/0.2` and `runspore.workflow/0.3`. A request names its semantics in
`identity.semanticsVersion` (check 1), and the state records the semantics it was
created under (check 5). The two are independent: a request of either semantics may
carry a document of either format.

A newer kernel continues every run an older 0.2 kernel left. It decodes and continues
a snapshot of every state format and every semantics a 0.2 kernel ever wrote: a new
state format or semantics is added beside the old ones, never swapped in, and its old
rules stay as they were. A host passes each run the semantics its state records (host
§2, tick). Replaying an old run's events from `run.started` under that semantics gives
the same snapshots, byte for byte, as when they were first applied, so what a host
reads from the replay (the arrow into the current step) does not change across an
upgrade.

Version 0.2 is being added beside 0.1 one rule at a time. A rule that applies to one
version only says so, and is keyed by the document's `format`; every other rule
applies to both. Outside those rules, a `runspore.workflow/0.2` document is validated
and run exactly as the same document marked `runspore.workflow/0.1`: the same
failures, and decisions identical byte for byte. `describe` reports semantics `0.1`
and format `runspore.workflow/0.1`, the versions a host uses when it does not choose.
The rules marked 0.2 so far:

| Rule | Where | Applies to |
| --- | --- | --- |
| `from` as a path's first step; `default` beside `$get` | §4, W10 | documents in format `runspore.workflow/0.2`, under either semantics |
| A step that cannot recover is stuck and waits for a person instead of failing the run | §3, §7.3, §7.4 | documents in format `runspore.workflow/0.2`, under either semantics |
| Nodes may carry `outputSchemas`, which no transition reads | §2, W01, W13 | documents in format `runspore.workflow/0.2`, under either semantics |
| The document may carry `inputSchema`, which no transition reads | §2, W01 | documents in format `runspore.workflow/0.2`, under either semantics |
| Loop limits: `loopLimits`, the reserved outcome `exhausted`, `streaks`, *Route* | §2 (W07–W09, W12), §3, §7.4 | documents in format `runspore.workflow/0.2`, under either semantics |
| Every node is reachable from `start`, and an end from every node | §2 (W14, W15) | documents in format `runspore.workflow/0.2`, under either semantics |
| Activity nodes may carry `params`; the operators `$if`, `$uuid`, `$json`, `$join` | §2 (W01, W10), §4, §7.4 | documents in format `runspore.workflow/0.2`, under either semantics |
| Named endings: `outcomes` and `outputSchemas` at top level, `outcome` on a `complete` node, the state's `outcome`, the check of a run's output | §2 (W01, W16), §3, §7.4 | documents in format `runspore.workflow/0.2`, under either semantics |
| Workflow actions: actions of kind `workflow` and their derived contract, the root's `workflows` | §2 (W01, W07, W17) | documents in format `runspore.workflow/0.2`, under either semantics |

Version 0.3 is SWL's `core` and `parallel` profiles. A 0.3 document follows 0.2's rules
except where a rule names 0.3:

| Rule | Where | Applies to |
| --- | --- | --- |
| A route may lead to several nodes (a split); a node where branches meet (a gather) may carry `need`, `optional` and `losers`; the node kind `drop`; the reserved outcome `unmet`; rules P2–P15 | §2 (W01, W07–W09, W12–W15, Splits and gathers), §7.4 | documents in format `runspore.workflow/0.3` |
| The state holds one position per open branch, in format `runspore.state/0.2` | §3 | documents in format `runspore.workflow/0.3` |
| A step that cannot recover ends the run; no step is stuck. Attempts used up by unknown results park the step for a person | §3, §7.3, §7.4 | documents in format `runspore.workflow/0.3` |
| The event `run.cancelled`, the command `activity.cancel`, the statuses `stopping` and `cancelled` | §3, §5, §6, §7.3, §7.4 | documents in format `runspore.workflow/0.3` |
| A signal no position waits for is buffered with the diagnostic `signal.buffered`; no signal takes `failed` or `unmet` | §7.3 | documents in format `runspore.workflow/0.3` |
| `arrivals` as a path's first step, at a gather | §4, W10 | documents in format `runspore.workflow/0.3` |

## 1. Canonical data

All payloads, snapshots, and workflow documents handed to the kernel are canonical
JSON (`runspore_types::canonical`): RFC 8785 key order by UTF-16 code units, no
whitespace, integers within ±(2^53 − 1), no other numbers, no duplicate keys, depth at
most 32. Counters and timestamps are decimal strings up to 2^63 − 1. The kernel rejects
input that is valid JSON but not in canonical form. Everything the kernel emits is
canonical.

Digests and identities are in `runspore_types::digest`. The kernel never invents an ID.

| Identity | Derivation |
| --- | --- |
| Activation | `<nodeId>/<visit>`; visit counts entries into that node from 1 |
| Invocation | `ids::invocation(tenant, runId, activationId)`; stable across attempts |
| Effect key | equals the invocation ID |
| Command | `ids::command(tenant, runId, activationId, ordinal)`; ordinal is the attempt the command authorizes |
| Snapshot digest | `digest::state(snapshot bytes)` |

## 2. Workflow document

Type: `model::Workflow`. One document holds nodes and action bindings. Its canonical
bytes are the package; `digest::package` of them is the package digest.

```json
{
  "format": "runspore.workflow/0.2",
  "name": "review-loop",
  "start": "build",
  "limits": {"maxVisitsPerNode": 16, "maxActivations": 256},
  "actions": {
    "build": {"kind": "command", "argv": ["make"], "effect": "idempotent",
              "outcomes": ["ok", "red"], "retry": {"maxAttempts": 3, "backoffMs": "500"}}
  },
  "nodes": {
    "build":   {"kind": "activity", "action": "build",
                "input": {"repo": {"$get": ["input", "repo"]}},
                "outcomes": {"ok": "approve", "red": "build", "failed": "broken",
                             "exhausted": "broken"},
                "loopLimits": {"red": 3}},
    "approve": {"kind": "await-signal", "signal": "approval",
                "outcomes": {"approved": "done", "rejected": "build"}},
    "done":    {"kind": "complete", "output": {"$get": ["nodes", "build", "output"]}},
    "broken":  {"kind": "fail", "error": {"code": "build.broken", "message": "never passed"}}
  }
}
```

From an action the kernel reads `outcomes` (default `["ok"]`), `effect` (required), and
`retry` (default one attempt). It ignores every other action field. A package built
from a workflow folder states three attempts for a repeatable action that sets none
([dot.md](dot.md) §4). A workflow action (0.2, below) is the exception: the kernel
derives its contract and reads only its `effect`.

### Validation

Validation runs on every transition, before anything else that depends on the graph.
Rules are checked in this order, except W17, which is checked right after W06 because
W07 to W13 read the contracts it derives; nodes and actions are visited in ascending
byte order of their IDs; the first violation is reported.

| Rule | Requirement |
| --- | --- |
| W01 | `format` is `runspore.workflow/0.1`, `runspore.workflow/0.2` or `runspore.workflow/0.3` |
| W02 | `name` matches `[A-Za-z0-9_.-]{1,128}` |
| W03 | 1 to 256 nodes; node IDs match `[A-Za-z0-9_-]{1,64}` |
| W04 | Action IDs match `[A-Za-z0-9_-]{1,64}` |
| W05 | `start` names a node |
| W06 | `maxVisitsPerNode` in 1..=1000; `maxActivations` in 1..=10000 |
| W07 | Each action parses as `ActionPolicy`; outcomes are non-empty, unique, match `[a-z0-9][a-z0-9-]{0,63}`, and none is `failed` (0.2: nor `exhausted`; 0.3: nor `unmet`); `maxAttempts` in 1..=100 |
| W08 | Activity node: its action exists; `outcomes` has a key for every action outcome; the only other keys allowed are `failed`, (0.2) `exhausted` when the node has `loopLimits`, and (0.3) `unmet`; every target names a node. A route to several nodes needs 0.3 (W01) |
| W09 | Await-signal node: `signal` matches `[A-Za-z0-9_.-]{1,64}`; `outcomes` is non-empty; keys match the outcome pattern; (0.2) the key `exhausted` only when the node has `loopLimits`; every target names a node |
| W10 | Mappings are well formed (section 4) |
| W11 | Fail node: `error.code` matches `[a-z0-9][a-z0-9.-]{0,63}`; `error.nodeId` is null |
| W12 | `loopLimits` (0.2 only; no node of a 0.1 document has it) appears only on activity and await-signal nodes and is non-empty. Each key is a key of the node's `outcomes` other than `exhausted`; each value is an integer with value + 1 ≤ `maxVisitsPerNode` (so at most 999). A node with `loopLimits` routes `exhausted` |
| W13 | 0.2: `outputSchemas` (below) is non-empty; each key is an outcome the node produces, one of its action's `outcomes` for an activity node or a key of its `outcomes` for an await-signal node, and never `failed` or `exhausted`; each value is a JSON object. Await-signal nodes that wait for the same `signal` declare equal schemas, or none, for every outcome they both route |
| W14 | (0.2) Every node is reachable from `start` by following `outcomes`, every target of a route |
| W15 | (0.2) From every node, following `outcomes` reaches a `complete` or `fail` node, or (0.3) a `drop` node |
| W16 | (0.2) Endings: `outcomes` is non-empty, unique, matches the outcome pattern and holds none of `failed`, `exhausted` and `unmet` (which SWL reserves); each `complete` node's `outcome` (`ok` when absent) is one of `outcomes` (`["ok"]` when absent); each outcome a written `outcomes` lists is some `complete` node's; `outputSchemas` is non-empty, each key one of `outcomes` and each value a JSON object |
| W17 | (0.2) Workflow actions and the closure, across the root and every entry of its `workflows`, in this order: each workflow action's `workflow` names an entry or the root's `name`; a workflow action has no member but `kind`, `workflow` and `effect`; a workflow action whose effect is not `unsafe` reaches no `unsafe` action through its child, transitively; no document reaches itself through workflow actions, the root included; no activity node with `params` has a workflow action; each `workflows` key is its entry's `name`, no entry has `workflows`, and every entry is reached from the root through workflow actions. Then each entry is validated as a document of its own by W01–W16 (and P2–P15 for a 0.3 entry), its workflow actions taking their contracts from the root's `workflows`; a violation there names the entry |
| P2–P15 | (0.3) The rules of *Splits and gathers*, below |

A violation is `invalid-input` / `workflow.invalid`; its details start with the rule, then
the code SWL gives the same violation (`spec/fixtures.md` §5 there), then what is wrong:
`W08 route.target: node "a": outcome "ok" targets "b", which names no node`. In a
`runspore.workflow/0.1` or `0.2` document, a route to several nodes, a `drop` node or a
`need`, `optional` or `losers` member violates W01. An
action with effect `reconcilable` is `incompatible-version` /
`workflow.unsupported-effect`, checked as part of W07. In a `runspore.workflow/0.1`
document, a node that carries `outputSchemas` or `params`, a `complete` node that
carries `outcome`, or a document that carries `inputSchema`, `outcomes`,
`outputSchemas` or `workflows`, violates W01.

**Params (0.2).** An `activity` node of a `runspore.workflow/0.2` document may carry
`params`: a mapping (§4) saying how the node sets up its action, kept apart from
`input`, the data the action gets. One action can then serve many nodes, each with its
own settings: a `coder` action, a coding tool run as a command, used by an `implement`
node and a `review` node, each
with its own tools, schema and instructions. W10 checks `params` as it checks `input`.
`params` is evaluated with `input`, in the same activation (§7.4), and travels with it
on the `activity.schedule` command; the host hands it to the action on every attempt
([host.md](host.md) §2). A node without `params` has `{}`, and its command carries no
`params` field, so a document without them gives the same decisions, byte for byte, as
before `params` existed. No other node kind carries it: it does not decode there.

```json
"implement": {"kind": "activity", "action": "coder",
              "params": {"tools": ["Read", "Edit", "Bash"], "instructions": "Make the change."},
              "input": {"task": {"$get": ["input", "task"]}},
              "outcomes": {"ok": "review"}}
```

`loopLimits` is an object from outcome to integer: `"loopLimits": {"red": 3}` lets the
node route `red` at most 3 times in a row; the next `red` takes the node's `exhausted`
route instead (*Route*, §7.4). In a 0.2 document `exhausted` is a reserved outcome,
like `failed`: no action declares it and no signal takes it. A 0.1 document keeps
0.1's rules, so an await-signal node of a 0.1 document may route an outcome named
`exhausted` as any other.

W14 and W15 look only at routes. A stuck step (§7.4) is not a route, and `loopLimits`
exempts no loop: a node's `exhausted` target must reach an end like every other node,
so `a -exhausted-> b -> a` with no other way out fails W15. In W14 the first node in
byte order that `start` does not reach is reported; in W15 the first that reaches no
end.

**Output schemas (0.2).** An `activity` or `await-signal` node of a
`runspore.workflow/0.2` document may carry `outputSchemas`: an object from outcome to
the schema that outcome's output must fit ([schema.md](schema.md)). The kernel checks
only the field's shape (W13) and never reads it in a transition: a result or a signal
whose data does not fit is decided exactly as one that fits. Hosts check the data
before it is recorded ([host.md](host.md) §2, §3) and check the schemas themselves
against the subset (`workflow.invalid-schema`). `{"$outputSchemas": {}}` left in a
mapping is a `$` key, so W10 already refuses it. `exhausted` takes no schema: the
output it records is the real result's, which fits that outcome's schema.

**Endings (0.2).** A `runspore.workflow/0.2` document may declare how a run of it can
end, as an action declares how a step can: `outcomes` at top level, a list of outcome
names (default `["ok"]`), and `outcome` on each `complete` node, the one the run ends
with there (default `ok`). `outputSchemas` at top level maps an outcome of `outcomes`
to the schema the run's output must fit when it ends with it ([schema.md](schema.md)).
These are the definition members of the SWL `subworkflows` profile (its §2, rules S2
to S6), so that a caller can route on how a workflow ended. W16 checks them; an
`outcome` on another kind of node does not decode. A run records its ending outcome
in the state (§3), and unlike a node's `outputSchemas`, the kernel reads the
workflow's: *Complete* checks the run's output against its ending's schema (§7.4),
because the kernel, not a host, computes that output. A document without these
fields gives the same decisions, byte for byte, as before they existed.

```json
"outcomes": ["approved", "withdrawn"],
"outputSchemas": {"approved": {"type": "object", "required": ["reviewer"]}},
"nodes": {
  "approved":  {"kind": "complete", "outcome": "approved",
                "output": {"reviewer": {"$get": ["from", "output", "reviewer"]}}},
  "withdrawn": {"kind": "complete", "outcome": "withdrawn"}
}
```

**Workflow actions (0.2).** An action of a `runspore.workflow/0.2` document whose
`kind` is `workflow` is a **workflow action**: `{"kind": "workflow", "workflow":
"<name>", "effect": "<effect>"}`. Its implementation is a child workflow, the entry
`<name>` of the root document's `workflows`: an object from name to a complete
workflow document, each entry the child's package as a build makes it. Only the root
carries `workflows`; it holds every child of the **closure**, the children the root's
workflow actions name and the children theirs name, at any depth, each once. A
child's workflow actions name entries of the same map. The closure is part of the
document, so the package digest covers every child, and a run pins every child when
it starts. These are the workflow actions of the SWL `subworkflows` profile (its §3
and §4, rules W1 to W6); W17 checks them.

A workflow action's contract is derived, not parsed (W07 does not read it):

| Field | Value |
| --- | --- |
| `outcomes` | The child's `outcomes`; `["ok"]` when it has none |
| `effect` | As written on the action, limited by W17: `unsafe` when the child's closure holds an `unsafe` action |
| `retry` | One attempt |

Every rule that reads an action's contract reads this one: W08 requires the node to
route each ending of the child, W13 keys its `outputSchemas` by them, and a result
reports one of them. A transition never looks inside `workflows`.

To a transition, a workflow action is an action whose result comes later, like an
external step's. A host runs each invocation as a child run and reports the child's
ending as the invocation's result ([host.md](host.md) §2, Child runs): `completed` is a
`success` with the child's ending outcome and output, `failed` and `cancelled` are a
`failure` that is not retryable, and a child whose state the host cannot read is
`unknown`. Every rule of §7 then applies unchanged. With its one attempt, an
`unknown` result of a repeatable workflow action uses up its attempts
(`activity.attempts-exhausted`: its `failed` route, else stuck in 0.2), and an `unsafe`
one waits for a person; either way a person's `invocation.resolved` is recorded in the
parent run alone. A 0.3 *stop* cancels a workflow action's invocation as any other:
the host cancels the child, and an awaited cancel keeps the parent `stopping` until
the child's result arrives.

```json
"actions": {"review": {"kind": "workflow", "workflow": "review", "effect": "idempotent"}},
"workflows": {"review": {"format": "runspore.workflow/0.2", "name": "review", "…": "…"}}
```

**Input schema (0.2).** A `runspore.workflow/0.2` document may carry `inputSchema` at
top level: a JSON object, the schema a run's input must fit ([schema.md](schema.md)
§4). It is part of the document, so the package digest covers it: two workflows that
differ only in their input schema are two packages. The kernel never reads it: a run
whose input does not fit is started exactly as one whose input fits. Hosts check the
input before the run is created ([host.md](host.md) §2) and check the schema itself
(`workflow.invalid-schema`). A value that is not a JSON object does not decode as a
workflow (`workflow.invalid`).

**On intervention (0.2).** A `runspore.workflow/0.2` document may carry
`onIntervention` at top level: `{"action": "<action ID>", "params": <mapping>}`, with
`params` optional and no other key. It names the action a host runs each time a run
enters `needs-intervention` or ends `failed` ([host.md](host.md) §2, Telling a
person). Like `inputSchema` it is part of the document and the package digest covers
it, and the kernel never reads it: decisions are the same with it and without it. A
value of another shape does not decode (`workflow.invalid`); in a 0.1 document it
violates W01. Hosts check that the action exists and that `params` is a mapping.

**Splits and gathers (0.3).** These are SWL's `parallel` profile (`spec/parallel.md`
there), and that text is the reference for every term; this section says how the
kernel holds them.

A route value may be an array of two or more node IDs in ascending byte order with no
duplicates: a **split**. Its targets start together, each as its own **branch**. The
node where the branches meet, the **gather**, is found from the shape of the graph, and
only it may carry `need` (`"all"`, the default, `"any"`, or an integer from 1 to the
number of branches), `optional` (an array of branch names, branches whose arrival may
be missing) and `losers` (`"stop"`, the default, or `"wait"`). A node of kind `drop`
has no other member; a route to it ends a branch with no arrival, and it is never
entered. A gather that can miss its need routes the reserved outcome `unmet`.

```json
"build": {"kind": "activity", "action": "build", "outcomes": {"ok": ["lint", "test"]}},
"lint":  {"kind": "activity", "action": "lint", "outcomes": {"ok": "report"}},
"test":  {"kind": "activity", "action": "test", "outcomes": {"ok": "report", "skip": "none"}},
"none":  {"kind": "drop"},
"report": {"kind": "activity", "action": "report", "optional": ["test"],
           "input": {"$get": ["arrivals"]}, "outcomes": {"ok": "done"}}
```

Validation finds each split's gather and the region of each branch exactly as SWL
`parallel` §3 says, and then applies that section's rules P2–P15, in that order; the
first one broken is the violation, reported as `P<n> parallel.p<n>: …`. P1 does not
arise: the format declares the profile. The rules keep every branch inside its region,
give every split one gather that every branch can reach, require an `unmet` route
exactly on a gather that can miss its need, allow `optional` only with `need: "all"`,
let two regions of one split never wait on the same signal, and refuse `losers:
"stop"` where a loser could be an `unsafe` step.

## 3. State

A 0.1 or 0.2 document's snapshot is `model::State`, format `runspore.state/0.1`, with
one `position` and one `invocation`. A 0.3 document's snapshot is `model::RunState`,
format `runspore.state/0.2`, with `positions`, one per open branch, `splits` and
`pending`. The kernel works on a `RunState` for every document and writes the format
the document's snapshots use; a snapshot in the other format is `state.invalid`.
`status` is one of:

| Status | Meaning | `position` | `invocation` |
| --- | --- | --- | --- |
| `running` | An attempt of an activity is authorized | the activity node | `scheduled` |
| `waiting` | Parked at an await-signal node | that node | null |
| `needs-intervention` | An unsafe invocation has an unknown outcome, or (0.2) a step is stuck | the activity node | `unknown` or `stuck` |
| `stopping` | (0.3) The run is about to end `failed` or `cancelled` and waits for the known result of an `unsafe` invocation | the activity node | `scheduled` |
| `completed` | Terminal success | null | null |
| `failed` | Terminal failure | null | null |
| `cancelled` | (0.3) Ended by `run.cancelled`; no result | null | null |

With several positions (0.3) the status is the highest of theirs in the order
`needs-intervention`, `stopping`, `running`, `waiting`: one parked invocation makes the
run `needs-intervention` while the other branches go on. A snapshot whose status does
not follow from its positions is `state.invalid`.

**Positions (0.3).** `positions[i]` is `{nodeId, activationId, visit, invocation, split,
branch}`: the node a branch is at, as `position` and `invocation` were, plus the key of
the split instance it belongs to (`<split node>/<visit>`) and its branch name, its first
node; both absent for the one position outside every split. Positions are kept in the
order they were entered: a split's branches take the place of the position that split,
in array order, and a gather takes the place of its branches. `splits[key]` is one
taking of a split whose gather has not decided: `{nodeId, visit, outcome, gather,
targets, parent, branch, arrivals}`, where `arrivals` has one entry per finished branch,
`{outcome, output}` or `null` for one that dropped. `pending` is `{status, error}`, the
end a `stopping` run takes once every kept invocation has a known result; a stopping
run holds only open `unsafe` invocations, outside every split.

`nodes[id]` in a 0.2 snapshot holds `{visit, outcome, output}` and, on a gather,
`arrivals`; a gather that has been entered and not yet routed holds `{visit,
arrivals}`.

An invocation's `state` is `scheduled`, `unknown`, or (0.2 only) `stuck`. A stuck
invocation keeps the error that made it stuck in `error`; no other invocation has an
`error`, and the field is absent when it has none. A stuck invocation in the snapshot
of a 0.1 document is `state.invalid`.

`nodes[id]` holds the latest result of a node: `{visit, outcome, output}`. A later
visit replaces it.

`outcome` (0.2) is the outcome a `completed` run ended with, when the `complete` node
it ended at names one other than `ok`; absent, the run ended `ok`. No other state has it: a snapshot
with an `outcome` and a status other than `completed` is `state.invalid`. `visits[id]` counts admitted entries.

`streaks` (0.2) maps a node ID to `{outcome, count}`: the limited outcome the node
routed last and how many times in a row (*Route*, §7.4). An entry exists only for a
node with `loopLimits` whose last routed outcome is one it limits, with `count` in
1..=its limit; the field is absent when it has no entry. A snapshot whose streak names
a node without `loopLimits`, an outcome the node does not limit, or a count outside
1..=limit is `state.invalid`. `activations` counts admitted
entries across all nodes. `signals` is the buffer of accepted, unconsumed signals in
acceptance order. `lastSequence` is the sequence of the last event applied.
`lastAcceptedAtMs` is the maximum accepted time seen: logical time never decreases.

## 4. Mappings

A mapping is a JSON value evaluated against the run context:

```json
{"input": <run input>, "nodes": {"<id>": {"visit": 1, "outcome": "ok", "output": ...}},
 "run": {"id": "<runId>", "tenant": "<tenant>"},
 "from": {"node": "<id>", "outcome": "red", "output": ...} | null}
```

- An object whose only key is `$get` is replaced by the value at that path. The path
  is an array of one or more steps; a string step selects an object member, a
  non-negative integer step selects an array element. The first step must be `input`,
  `nodes`, or `run`; in a 0.2 document it may also be `from`, and in a 0.3 document
  `arrivals`, the arrivals of the gather being entered (P11 keeps it to gathers).
- In a 0.2 document, a `$get` object may carry one more key, `default`. When the path
  does not resolve, the object is replaced by the value of `default`, unevaluated (as
  `$literal`). When the path resolves, `default` is ignored.
- An object whose only key is `$literal` is replaced by its value, unevaluated.
- In a 0.2 document, an object whose only key is `$if`, `$uuid`, `$json` or `$join`
  is an operator, below.
- Any other object key starting with `$`, a `$literal` or operator object with more
  keys, an operator with operands of the wrong shape, or a `$get` object with a key
  other than `$get` and (0.2) `default`, is a validation error (W10), as is a
  malformed path.
- Other objects and arrays are evaluated member by member; scalars are themselves.

Only an object whose single key starts with `$` is an operator: a plain string such as
`"uuid"` always stays a string.

**Operators (0.2).** Each operand is a mapping, evaluated before the operator uses it.

- `{"$if": [cond, then, else]}`: `then` when `cond` evaluates to `true`, `else` when
  it evaluates to `false`. Only the chosen branch is evaluated, so a path missing in
  the other does not fail the run. Exactly three operands.

  ```json
  {"$if": [{"$get": ["input", "resume"]}, "--resume", "--session-id"]}
  ```

- `{"$uuid": [part, …]}`: the version 5 UUID (RFC 9562) whose name is the canonical
  JSON of the evaluated parts as an array, in the runspore namespace
  `40352b60-7ed8-5edd-aecc-2f02f11be6f5` (the version 5 UUID of the URL
  `https://runspore.com/uuid`), lowercase and hyphenated. One or more parts, each
  evaluating to a string or a number. The same parts always give the same UUID, on
  every host, so a run can name something that survives retries and restarts; AWS
  Step Functions' `States.UUID()` is random and cannot. `["run_1", "implement"]`
  gives `5c03f59b-23f0-5d9e-90a9-5ba675f87c39`.

  ```json
  {"$uuid": [{"$get": ["run", "id"]}, "implement"]}
  ```

- `{"$json": value}`: the evaluated value as canonical JSON text (§1), a string.

  ```json
  {"$json": {"$get": ["nodes", "plan", "output"]}}
  ```

- `{"$join": [list, separator]}`: the list's items, each a string, joined by the
  separator, a string. Exactly two operands.

  ```json
  {"$join": [{"$get": ["input", "tools"]}, ","]}
  ```

An operand of the wrong type fails the run like a missing path: terminal `failed` with
error `mapping.invalid-operand`, `nodeId` set, `details` `{"operator", "path",
"value"}`. `path` locates the operand from the node's field: the field (`input`,
`params` or `output`), then the keys and indexes down to the operator, the operator's
key, and the operand's index, and for a list item its index in the list. `value` is
what the operand evaluated to. The wrong types are a `cond` that is not a boolean
(`["params", "mode", "$if", 0]`), a `$uuid` part that is not a string or a number
(`["input", "id", "$uuid", 1]`), a `$join` list that is not a list (`[…, "$join",
0]`), an item of it that is not a string (`[…, "$join", 0, 3]`), and a separator that
is not a string (`[…, "$join", 1]`). A `$json` or `$uuid` whose value cannot be
written canonically, because it nests deeper than §1 allows, is `resource-limit` /
`budget.value-depth`.

Hosts evaluate mappings of their own outside the kernel, over roots of their own (a
command's `argv`, the `result` of a command's output). They use the kernel's
evaluator, `runspore_kernel::mapping` (`check` and `evaluate` over an object from
root name to value), so the operators and the error codes are the same everywhere.

`{"$resultSchema": {}}` and `{"$outputSchemas": {}}` are build-time markers
([dot.md](dot.md) §4): the build replaces them before the package exists, so one left
in a package is an unknown operator (W10).

`from` (0.2) is the arrow the run took into the node whose mapping is being evaluated:
the node whose result routed there, the outcome it routed on, and the output recorded
with it, all as `nodes[node]` holds them at that moment. A `failed` arrow shows
outcome `failed` and output `{"error": ErrorInfo}` (*fail the invocation*); a signal's
arrow shows the waiter, the signal's outcome and its data. An `exhausted` arrow shows
the outcome the node really returned, as `nodes` records it (*Route*). When the node is entered
as the start node, `from` is `null`. It exists only while the entered node's mappings
are evaluated; the state gains no field. `{"$get": ["from"]}` always resolves; a deeper
path into a `null` `from` does not.

A path that does not resolve, on a `$get` without `default`, fails the run: terminal
`failed` with error `mapping.missing-path`, `nodeId` set, `details` `{"path": [...]}`.

Each mapping value visited costs one expression operation; each path step costs one,
for the whole path even when it does not resolve. A `$get` that falls back to its
`default` costs one more. `$literal` costs one and an absent mapping costs one. An
operator costs one plus what its operands cost (the list that holds them costs
nothing); `$uuid` and `$join` cost one more per part or item, and `$json` one more per
JSON value it writes. Members of an object are evaluated in canonical key order, and
operands in index order, which fixes which error is reported when there are several.

## 5. Events

`Envelope.kind` and payload type:

| Kind | Payload | Appended by |
| --- | --- | --- |
| `run.started` | `RunStarted` | `create_run`, sequence 1, event ID `start` |
| `activity.result` | `ActivityResult` | `finish_attempt`, `expire_attempt` |
| `signal.received` | `SignalReceived` | `append_event` |
| `invocation.resolved` | `InvocationResolved` | `append_event` |
| `on-intervention.failed` | `OnInterventionFailed` (0.2) | `append_event`, by a host whose `onIntervention` action failed |
| `run.cancelled` | `RunCancelled` (0.3): `{reason}` | `append_event`, by a host asked to cancel the run. Below 0.3 the kind is unknown (`event.unknown-kind`) |

## 6. Commands

| Kind | Payload | Meaning |
| --- | --- | --- |
| `activity.schedule` | `ScheduleActivity` | Create the invocation and authorize attempt 1 |
| `activity.retry` | `RetryActivity` | Authorize attempt `n` of an existing invocation, same input and effect key |
| `activity.cancel` | `CancelActivity` (0.3): `{invocationId, activationId, nodeId, attempt, awaited}` | Stop the attempt of an invocation: a loser, or any open invocation when the run ends. A request, not proof of a stop; its command ordinal is 0. `awaited` (absent means false) marks an `unsafe` invocation a stopping run keeps (§7.4, Stop): the run still waits for its result, so the host asks the step to stop but does not fence it out |

`Command.activationId` is the activation that owns the invocation.

## 7. Transition algorithm

### 7.1 Request checks

In order; the first failing check returns its failure and nothing else happens.

1. `identity.semanticsVersion` is `0.1` or `0.2`, else `incompatible-version` /
   `version.semantics`.
2. `identity.codecVersion` is `jcs-int53/1`, else `incompatible-version` / `version.codec`.
3. `graph` decodes as a canonical `Workflow` and passes validation.
4. `inputEvent.kind` is known, else `invalid-input` / `event.unknown-kind`. The payload
   decodes canonically as that kind's type, else `invalid-input` / `event.invalid`.
5. Snapshot: absent with a kind other than `run.started` is `invalid-input` /
   `state.missing`; present with `run.started` is `invalid-input` /
   `state.unexpected-start`; undecodable is `invalid-input` / `state.invalid`; a
   `format` the kernel does not decode (`runspore.state/0.1` and `runspore.state/0.2`
   are decoded; see Versions), or a `semantics` other than
   `identity.semanticsVersion`, is `incompatible-version` / `version.state-format`.
6. Sequence: `run.started` must have sequence 1; any other event must have sequence
   `lastSequence + 1`. Else `invalid-input` / `event.out-of-order`.
7. `RunStarted.tenant` and `runId` match `[A-Za-z0-9_.-]{1,128}`, else `event.invalid`.

`Failure.details` is explanatory text and is not part of conformance; `kind` and `code` are.

Refinements of these checks:

- In check 3, a graph that does not decode at all is `workflow.invalid`. Within W07 the
  order for one action is: it parses, its effect is supported, its outcomes are valid,
  its `maxAttempts` is in range.
- In check 4, an envelope `sequence` or `acceptedAtMs` above 2^63 − 1 is `event.invalid`.
- In check 5, `format` and `semantics` are read from the raw snapshot before the typed
  decode, so a future format is `version.state-format`, not `state.invalid`. A snapshot
  that decodes but contradicts itself or the graph (status against position and
  invocation, a position at a node of the wrong kind, a visit count below the
  position's visit, an invocation ID that is not the derived one, more than 64
  buffered signals, a streak §3 does not allow) is `state.invalid`.

### 7.2 Bookkeeping

Before dispatch: `lastSequence = event.sequence`;
`lastAcceptedAtMs = max(lastAcceptedAtMs, event.acceptedAtMs)`. "Now" below means the
updated `lastAcceptedAtMs`.

### 7.3 Dispatch by event kind

If the state is terminal, every event is consumed with diagnostic
`event.ignored-terminal` (details `{"kind": <event kind>}`) and no other change.

**`run.started`** — create the state: status `running`, `semantics` from
`identity.semanticsVersion`, the given tenant, run ID and input, empty `nodes`,
`visits`, `signals`, zero `activations`, no result. Then *enter* the start node.

**`signal.received`** — if a position is parked at an await-signal node whose
`signal` equals the signal's name (in 0.2, that is status `waiting`; in 0.3 there is
at most one such position, by P12), the signal is taken directly at that position,
exactly as *consume* would take it from the buffer (it routes, or it is dropped with
`signal.outcome-unrouted`); the buffer is not involved, so a full buffer can never
starve a waiter. Otherwise, if the buffer holds 64 signals, drop this one with
diagnostic `signal.buffer-overflow` (details `{"eventId": ...}`); else append
`{eventId, sequence, name, outcome, data}`, in 0.3 with the diagnostic
`signal.buffered` (details `{"eventId", "name"}`).

**`activity.result`** — let `inv` be the invocation with the event's `invocationId`
(`state.invocation`, or in 0.3 the one among the positions). Unless `inv` exists, has
the same `attempt`, and is `scheduled`: diagnostic `result.stale` (details
`{"invocationId", "attempt"}`), no other change. In 0.3, while the run is `stopping`,
see *Stop*. Otherwise by `status`:

- `success`: the outcome is `result.outcome`, or `ok` when absent. If the action does
  not declare it: *fail the invocation* with `activity.undeclared-outcome` (details
  `{"outcome"}`). Otherwise clear the invocation and *route* the node with that
  outcome and `result.output`.
- `failure`: if `result.retryable` and `inv.attempt < maxAttempts`: *retry*. Otherwise
  *fail the invocation* with `result.error`, or with `activity.failed` when it is absent.
- `unknown` or `expired`: if the action's effect is repeatable (`pure`, `read-only`,
  `idempotent`): *retry* when `inv.attempt < maxAttempts`, otherwise *fail the
  invocation* with `activity.attempts-exhausted` (details `{"lastStatus"}`); in 0.3
  the attempts used up park the step instead, as below, since running out of attempts
  is no proof that the effect did not happen. If the
  effect is `unsafe`: set `inv.state = unknown`, status `needs-intervention`, emit
  diagnostic `invocation.unknown` (details `{"invocationId", "attempt", "status"}`).

**`invocation.resolved`** — unless an invocation has that ID and is `unknown` or
`stuck`: diagnostic `resolve.not-applicable` (details `{"invocationId", "reason"}`),
no other change. In 0.3, while the run is `stopping`, see *Stop*. Otherwise by
`resolution.action`:

- `complete`: if the action does not declare the outcome, diagnostic
  `resolve.not-applicable` and no other change. Otherwise as a `success` result with
  that outcome and output.
- `retry`: *retry* with no delay and regardless of `maxAttempts`. A stuck invocation
  drops its kept error. The new attempt has the same invocation ID and effect key.
- `fail`: for an `unknown` invocation, *fail the invocation* with the given error,
  but never park: with no `failed` route the run ends `failed` even under 0.2. For a
  `stuck` invocation, terminal `failed` with the kept error as the result; the given
  error stays in the event only. A person's fail is final.

The `reason` of `resolve.not-applicable` is `invocation-mismatch` (no invocation, or
another ID), `invocation-not-unknown` (the ID matches but its phase is `scheduled`),
or `outcome-undeclared`.

**`on-intervention.failed`** (0.2) — no change: the event is the run's record that
the host's `onIntervention` action failed (`{action, status, error}`), and nothing in
the state reacts to it. No diagnostic is emitted.

**`run.cancelled`** (0.3) — if the run is `stopping` (it has a `pending` end):
diagnostic `run.cancel-ignored` (details `{"reason"}`), no other change. Otherwise
diagnostic `run.cancel-requested` (details `{"reason"}`) and *stop* with the end
`cancelled`.

### 7.4 Procedures

**Enter(node)** — at one position; in 0.3 the position the route was taken at, or a
gather's new position. Repeat:

1. Count one microstep. Over `limits.microsteps`: failure `resource-limit` /
   `budget.microsteps`.
2. If `visits[node] + 1 > maxVisitsPerNode`: terminal `failed` with
   `limit.visits-exceeded`. Else if `activations + 1 > maxActivations`: terminal
   `failed` with `limit.activations-exceeded`. Both set `nodeId`; counters are not
   incremented.
3. Increment `visits[node]` and `activations`. The activation ID is `<node>/<visit>`.
4. By node kind:
   - `activity`: evaluate `input`, then (0.2) `params` when the node has them. Set
     `position`, status `running`, and `invocation = {invocationId, activationId,
     nodeId, actionId, attempt: 1, state: scheduled, inputDigest: digest::body(canonical
     input)}`. Emit `activity.schedule` with `notBeforeMs` = now and command ordinal 1;
     its payload carries `params` only when the node has them. Stop.
   - (0.3) A gather being entered first records `nodes[node] = {visit, arrivals}`, and
     its mappings see `arrivals` and a `from` of `null`. A `drop` node is never
     entered: *follow* ends the branch instead.
   - `await-signal`: set `position`, status `waiting`, clear `invocation`. *Consume*;
     if it routed, continue this loop with the target node, else stop.
   - `complete`: evaluate `output`. (0.2) When the workflow's `outputSchemas` has a
     schema for the node's `outcome` (`ok` when absent) and the output does not fit it
     ([schema.md](schema.md) §3): terminal `failed` with `output.invalid`, `nodeId`
     set to this node, and details `{outcome, errors}` as a host gives them. Else
     status `completed`, `result = {output}`, `outcome` set to the node's `outcome`
     when it has one other than `ok`, clear `position`. Stop.
   - `fail`: status `failed`, `result = {error}` with `nodeId` set to this node, clear
     `position`. Stop.

**Consume** (at an await-signal node) — find the earliest buffered signal whose name
equals `node.signal`. None: stay `waiting`. Otherwise remove it and count one
microstep (over the budget is the same `budget.microsteps` failure as in *enter*). Its outcome is `signal.outcome`, or `received` when absent. If the node
does not route that outcome, or (0.2) the outcome is `exhausted`: diagnostic
`signal.outcome-unrouted` (details `{"eventId", "outcome"}`) and look for the next
matching signal. Otherwise *route* the node with that outcome and `signal.data`.

**Route(node, outcome, output)** — every place that records a node's result and moves
on goes through it: a `success` result (also by `invocation.resolved` with
`complete`), *consume*, and *fail the invocation* at a node that routes `failed`.

1. Record `nodes[node] = {visit, outcome, output}`.
2. If the node has `loopLimits` (0.2):
   - If `outcome` is a key of `loopLimits`: let `n` be `streaks[node].count` when
     `streaks[node].outcome` equals `outcome`, else 0. If `n + 1 > loopLimits[outcome]`:
     delete `streaks[node]`, emit diagnostic `loop.exhausted` (details `{"outcome",
     "limit"}`), *enter* `node.outcomes.exhausted`, and stop. Otherwise set
     `streaks[node] = {outcome, count: n + 1}`.
   - Otherwise delete `streaks[node]`.
3. *Follow* `node.outcomes[outcome]`: in 0.2 that is *enter* its one target.

**Follow(route)** (0.3) — at the position that routed:

- A route to several nodes is a **split**: take it as one transition. Record a split
  instance under `<split node>/<visit>` with no arrivals, replace the position with one
  branch per target, and *enter* each target in array order, with `from` naming the
  split node. If entering any target leaves the run to fail (a limit, a mapping error,
  a `fail` node or a failure in a nested split), the state goes back to before the
  split, no command of the split is emitted, and the run ends as *stop* says.
- A route into the position's own gather is an **arrival**: the branch's position is
  gone and the gather's instance records `{outcome, output}` for the branch, the
  outcome and output the route carried (the node's record). A route to a `drop` node
  records `null` for the branch. Then the gather **decides**: with `need: "all"`, met
  when every branch not in `optional` has arrived and every optional branch has arrived
  or dropped, unmet when a branch not in `optional` dropped; with a number N (`"any"`
  is 1), met when N arrivals are recorded, unmet when the arrivals plus the open
  branches can no longer reach N. With `losers: "wait"` nothing is decided while a
  branch is open. Undecided: nothing else happens.
- Decided: every open position inside the instance, nested splits included, is a
  loser. In position order each is removed and its open invocation gets an
  `activity.cancel` command, before any command of the gather; the instance and the
  nested ones are removed, and a new position for the gather takes the place of the
  first loser or arrival, inside the enclosing instance. Met: *enter* the gather with
  the arrivals. Unmet: record `nodes[gather] = {visit: visits[gather] or 0, outcome:
  "unmet", output: null, arrivals}` and *follow* the gather's `unmet` route from that
  position, with `from` naming the gather.
- Any other route: *enter* its target at the same position.

The recorded result stays the real one: after the limit is used up, `nodes[node]`
holds the outcome the node returned and its output, so the node behind the
`exhausted` arrow can map them. *Enter*'s limits (the safety net) and mapping errors
are unchanged and stay terminal; a node entered through `exhausted` counts its visit
like any other.

**Retry** — increment `inv.attempt`, set `inv.state = scheduled`, status `running`.
Emit `activity.retry` with the new attempt as command ordinal and
`notBeforeMs = now + retry.delayAfter(previous attempt)` (zero delay when resolving).
Emit diagnostic `activity.retry-scheduled` (details `{"attempt"}`).

**Fail the invocation(error)** — set `error.nodeId` to the node. If the node routes
`failed`: clear the invocation and *route* the node with outcome `failed` and output
`{"error": error}`. Otherwise, for a 0.1 document,
clear the invocation and end terminal `failed` with `result = {error}`; for a 0.3
document, clear the invocation and *stop* with the end `failed` and that error.

For a 0.2 document with no `failed` route the step is **stuck**: set `inv.state =
stuck` and `inv.error = error`, keep the invocation and the position, set status
`needs-intervention`, and emit diagnostic `invocation.stuck` (details
`{"invocationId", "attempt", "error"}`). This covers every way an attempt gives up: a
non-retryable failure, a retryable failure on the last attempt, the attempts of a
repeatable action exhausted by `unknown` or `expired` results
(`activity.attempts-exhausted`), and an undeclared outcome
(`activity.undeclared-outcome`). No command is emitted; a person answers with
`invocation.resolved`.

**Terminal `failed` from a limit or mapping error** — status `failed`, `result =
{error}`, clear `position` and `invocation`. Limit and mapping errors are not a step
failing: they never take a `failed` route and never make a step stuck, in any
version. In 0.3 they end the run through *stop*, like a `fail` node.

**Stop(end)** (0.3) — the run is about to end `failed` with an error or `cancelled`.
Every open invocation, scheduled or parked, gets an `activity.cancel` command, in
position order. A position whose action is `unsafe` is kept, outside every split, and
its cancel is `awaited`; every other position is gone; `splits` is cleared. With nothing kept the run ends:
`status = end`, `result = {error}` for `failed` and none for `cancelled`. Otherwise
`pending = end` and the run is `stopping` (or `needs-intervention` while a kept
invocation is parked). While it stops:

- An `activity.result` for a kept invocation: `success` records `nodes[node] = {visit,
  outcome, output}`; `failure` records `{visit, outcome: "failed", output: {"error":
  error}}` with no retry, whatever `retryable` says; `unknown` or `expired` parks it
  with `invocation.unknown`. A recorded result removes its position, and the last one
  ends the run with `pending`.
- An `invocation.resolved` for a kept, parked invocation: `complete` and `fail` record
  the result as above and remove the position; `retry` is *retry*, and the run stays
  `stopping`. An undeclared outcome is `resolve.not-applicable`, as always.
- A `run.cancelled` changes nothing (`run.cancel-ignored`).

### 7.5 Result checks

After dispatch: more than `limits.maxCommandCount` commands is `resource-limit` /
`budget.command-count`; a snapshot over `limits.maxStateBytes` is `resource-limit` /
`budget.state-bytes`; more than `limits.expressionOperations` operations is
`resource-limit` / `budget.expression-operations`. A failure discards the whole
decision: no partial state, no commands.

Three further failures exist for conditions the checks above cannot rule out; their
codes are defined by the kernel crate (`runspore_kernel::code`): `resource-limit` /
`budget.value-depth` when a value the kernel must emit would nest deeper than 32;
`resource-limit` / `budget.counter-range` when an attempt number or a retry time would
leave its counter domain; `invariant-violation` / `kernel.invariant` for a state the
request checks should have made unreachable.

Diagnostics appear in the order they were produced. `details` is canonical JSON.
`Diagnostic.nodeId` by code:

| Code | `nodeId` |
| --- | --- |
| `event.ignored-terminal`, `signal.buffer-overflow` | null |
| `signal.outcome-unrouted` | the await-signal node |
| `result.stale`, `resolve.not-applicable` | the activity node when the event names the current invocation, else null |
| `invocation.unknown`, `invocation.stuck`, `activity.retry-scheduled` | the activity node |
| `loop.exhausted` | the node that used up its loop limit |

`activity.retry-scheduled` details carry the newly authorized attempt and follow the
retry command. The `message` of an `ErrorInfo` the kernel creates is fixed text and is
part of the snapshot bytes; the kernel's source is the reference for it.

Known limit of 0.1: the expression-operation and state-size budgets are checked after
dispatch, so they bound what is committed, not the work done to find out. Work is
bounded in practice by the size of the workflow document and of the state.

## 8. Properties the tests must demonstrate

| ID | Property |
| --- | --- |
| K1 | Replaying the accepted events of a run from sequence 1 reproduces every snapshot and command byte for byte (C20) |
| K2 | A result is applied at most once; duplicates and stale attempts change nothing (I4) |
| K3 | A terminal state never changes status (I6) |
| K4 | Each visit of a node has a distinct activation and invocation ID; retries keep the invocation ID and change the command ID |
| K5 | A signal accepted before its waiter is consumed exactly once, earliest first (C08) |
| K6 | An unknown outcome on an `unsafe` action never produces a command (C04); nor does a step becoming stuck |
| K7 | Exceeding a budget commits nothing (C16) |
| K8 | Keys with supplementary-plane characters keep JCS order and digest (C15) |
| K9 | Output does not depend on the insertion order of maps in the input documents |
| K10 | A limited outcome is never routed more than its limit times in a row (0.2) |

## 9. Golden traces

`conformance/traces/*.json`, format `runspore.trace/0.1`:

```json
{
  "format": "runspore.trace/0.1",
  "name": "retry-then-success",
  "description": "one line",
  "workflow": { },
  "limits": {"microsteps": 1000},
  "steps": [
    {"event": {"eventId": "start", "sequence": "1", "acceptedAtMs": "1000",
               "kind": "run.started", "payload": { }},
     "expect": {"snapshot": { }, "snapshotDigest": "sha256:…",
                "commands": [{"commandId": "…", "activationId": "…", "kind": "…", "payload": { }}],
                "diagnostics": [{"code": "…", "nodeId": null, "details": { }}],
                "decisionDigest": "sha256:…"}},
    {"event": { }, "expect": {"failure": {"kind": "resource-limit", "code": "budget.microsteps"}}}
  ]
}
```

`workflow`, payloads, snapshots, and details are written as plain JSON; a runner
canonicalizes them before use and compares bytes. `limits` is optional and overrides
individual fields of the default budget. A step that expects a failure leaves the
snapshot unchanged for the next step. `payloadRaw` (a string) may replace `payload` to
feed bytes that are not canonical. Every host's runner must pass every trace.

Every trace's document is `runspore.workflow/0.2`, except the W01 trace, whose format
no version defines, and the three traces where a step gives up with no `failed` route,
which pin the 0.1 rule; the traces include requests of both semantics. The Rust kernel
tests also replay every trace with its `format` switched between `runspore.workflow/0.1`
and `runspore.workflow/0.2`, and require the same expectations, so a 0.1 document stays
accepted. The exceptions are the traces of a rule that names a format, which must change:
the three 0.1 traces above, where a 0.2 step is stuck, which the `14*` traces pin, and
the 0.2 traces of `from`, `$get` `default`, the stuck step, `outputSchemas`, loop limits,
W12, W14, W15, `params` and the operators, endings, the accepted workflow action, and
the 0.1 trace that refuses `params` (W01).

The loop-limit traces: the limit used up takes `exhausted` with the real result
recorded; another outcome resets the streak; taking `exhausted` resets it; a signal
with outcome `exhausted` is unrouted; and W07, W08, W09, W12, W14 and W15 each
refuse a document.

The 0.2 mapping rules have their own traces: the start node sees `from` `null`; a
loop back sees the judging step's outcome and output; a `failed` arrow shows as
`failed` with the error; a signal's arrow shows its outcome and data; a `default` is
used, unevaluated, while its path is missing and ignored once it resolves; a `$get`
object with a key besides `default` is `workflow.invalid`.

`params` and the operators have their own (`17*`): one action serves two nodes, and
the node with `params` gets them evaluated on its command, with `$if` taking its branch
(and leaving a missing path in the other alone), `$uuid`, `$json` and `$join`; a
non-boolean `cond`, a `$uuid` part that is not a string or number, and a `$join` item
that is not a string each end the run with `mapping.invalid-operand`; a `$if` with two
operands is `workflow.invalid` (W10), and so is `params` in a 0.1 document (W01).

`outputSchemas` has two: a result and a signal whose data do not fit their
schemas route as if no schema were declared, and two await-signal nodes that wait for
one signal with different schemas for an outcome both route are `workflow.invalid`
(W13).

Endings have their own (`18*`): a run ending at a `complete` node with an `outcome`
records it beside its output, the outcome having no schema; an output that does not
fit its ending's schema ends the run `failed` with `output.invalid` and no outcome;
and an outcome `outcomes` lists that no `complete` node ends with is
`workflow.invalid` (W16).

Workflow actions have theirs (`19*`): a workflow action that is not `unsafe` while its
child holds an `unsafe` action is `workflow.invalid` (W17), and a document carrying its
child in `workflows` is accepted, schedules the workflow action's step with its mapped
input, and routes one of the child's endings as the step's outcome.

The 0.3 traces (`20*`) pin a split whose gather waits for both branches and reads
their arrivals, with a signal nobody waits for buffered; a gather that needs any of
three branches, cancelling the losers before its own command and ignoring a loser's
late result; a cancel while an `unsafe` step runs, through `stopping`, a second cancel,
an unknown result, a resolve to retry and the known result that ends the run
`cancelled`; a failure in one branch that ends the run and cancels a parked sibling;
and a split with no gather (P2). The SWL fixtures in `conformance/swl` are the full
behavioural suite for 0.3; see the README there.
