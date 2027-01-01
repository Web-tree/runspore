# Workflow folders and the DOT dialects `runspore/0.2` and `runspore/0.3`

An author writes a workflow as a **workflow folder**: the graph in `workflow.dot`, the
structured, non-topology part of the package in `settings.json`, and the files the
settings name. A **build** turns the folder into the package of
[kernel.md](kernel.md) §2 and the files it declares, sealed together in one workflow
artifact ([artifact.md](artifact.md)). `spore build` writes the artifact to disk;
`spore validate`, `start` and `run` build a folder in memory ([cli.md](cli.md)). The
folder is never read again by a run, which executes its stored package.

The build is the library `runspore-build`, shared by the CLI and the host. It reads
nothing outside the folder and needs no Graphviz installation.

## 1. The folder

| Path | Required | Holds |
| --- | --- | --- |
| `workflow.dot` | yes | Topology, node kinds, routing, the workflow name and the start node (§2) |
| `settings.json` | yes | Limits, actions, and the non-routing fields of each node (§4) |
| `workflows/<name>/` | no | **0.2.** A child workflow that a workflow action runs (§4, Workflow actions): a workflow folder of its own, named as its graph |
| Any other path | no | Instruction, asset and schema files, read only when `settings.json` names them |

The file names are fixed. The entry point is the folder or its `workflow.dot`; any
other `.dot` file is refused. A file the settings do not name is ignored, so a stray
file never joins a workflow.

`workflows/` holds every child of the **closure**: the workflows the root's workflow
actions run, and those theirs run, at any depth. All of them sit side by side in the
root folder's `workflows/`, and a workflow action anywhere in the closure names one by
its folder. A child folder has no `workflows/` of its own
(`workflow.nested-workflows`). Each child is checked as a folder of its own, and its
problems are reported at its own files, under the root's path:
`release/workflows/review/settings.json:4`.

```text
release/
  workflow.dot
  settings.json
  workflows/
    review/
      workflow.dot
      settings.json
    notify/
      workflow.dot
      settings.json
```

## 2. Grammar

The dialect is a strict subset of the Graphviz DOT language. Accepted:

- one `digraph <id> { … }`, the id a bare or quoted ID;
- node statements `a [attr=value, …];` and edge statements `a -> b [attr=value];`;
- chained edges `a -> b -> c [on="x"];`, where the attribute list applies to every
  edge of the chain;
- **0.3:** a group of node IDs on either side of an arrow, `a -> {b c}` and
  `{b c} -> d`, also inside a chain, `a -> {b c} -> d`. As in Graphviz, `a -> {b c}`
  is `a -> b` and `a -> c`, and `{b c} -> d` is `b -> d` and `c -> d`; a group on the
  right of an arrow is a **split** (§3, Splits), and a group on the left is two
  ordinary edges. A group holds node IDs only, each once, separated by spaces or
  commas, and has two or more of them (`dot.group-too-small`);
- graph attributes as `name = value;` or `graph [name=value];`;
- `node [...]` and `edge [...]` defaults, holding render attributes only;
- IDs as Graphviz spells them: bare (`[A-Za-z_][A-Za-z0-9_]*`), numerals, and quoted
  strings with `\"` escapes, `\` line continuations and `+` concatenation;
- comments `// …`, `/* … */`, and lines starting with `#`;
- `;` and `,` separators where Graphviz allows them.

Rejected, each with its line: `strict`, undirected graphs (`graph`, `--`),
subgraphs (`subgraph`, or a bare `{` that is not a group beside an arrow), ports
(`a:p`), HTML strings (`<…>`), an attribute without a value, and anything after the
closing `}`. Inside a group, an attribute list, a statement, a nested group or a
`subgraph` keyword is rejected the same way. A group after an arrow in dialect 0.2 is
`dot.group-dialect`, whose fix moves the folder to 0.3.

Keywords (`digraph`, `graph`, `node`, `edge`, `subgraph`, `strict`) are matched
without regard to case, as in Graphviz.

## 3. Attributes

### Attributes with meaning

| Attribute | On | Required | Value |
| --- | --- | --- | --- |
| `dialect` | graph | yes | `runspore/0.2` or `runspore/0.3` |
| `start` | graph | yes | The ID of a node in the graph |
| `kind` | node | no, default `activity` | `activity`, `await-signal`, `complete` or `fail`; **0.3:** also `drop` |
| `outcome` | `complete` node | no, default `ok` | The outcome the run ends with there: one of the workflow's `outcomes` (§4) |
| `need` | node | no, default `all` | **0.3**, on a gather only: `all`, `any`, or a number from 1 to the number of branches |
| `losers` | node | no, default `stop` | **0.3**, on a gather only: `stop` or `wait` |
| `on` | edge | no, default `ok` | One outcome: `[a-z0-9][a-z0-9-]{0,63}`, `failed` or `exhausted`; **0.3:** also `unmet` |
| `optional` | edge | no, default `false` | **0.3**, on an arrow from a branch into its gather: `true` or `false` |

`dialect` is checked before any other rule: a missing or unknown dialect is the only
problem the build reports, since nothing after it can be read. This version reads
`runspore/0.2` and `runspore/0.3`; the dialect decides the grammar, the attributes and
the package `format` (§4). A fix that writes a dialect line writes the one the
settings' `format` names, else the newest. A folder marked `runspore/0.1` is refused
with the fix (change the dialect line, and `format` in `settings.json`). A `need`,
`losers` or `optional` with a value it does not take is `dot.bad-attribute-value`;
one given twice with different values is `dot.attribute-conflict`.

`label` is render-only and never carries meaning. An edge routes one outcome; to
route two outcomes to one node, draw two edges. `on="failed"` routes a failure of the
step; it is never declared in an action's `outcomes`. `on="exhausted"` is where the run
goes when one of the node's loop limits (`loopLimits`, §4) is used up; it is never
declared either, and only a node with `loopLimits` may draw it.

A node may appear in several statements. It is created by its first mention, in a
node or an edge statement, and gets `kind` from whichever statement sets it; two
different `kind` values for one node are an error.

`outcome` names how a run ends at a `complete` node, so a caller can route on it, the
way it routes on an action's outcomes ([SWL subworkflows](https://github.com/Web-tree/spore-workflow-language/blob/main/spec/subworkflows.md)
§7). Like `kind` and `on` it is authoritative in DOT: `settings.json` does not give it
(`node.from-dot`). On a node of any other kind it is `dot.outcome-not-complete` (S6),
and two different values for one node are `dot.repeated-attribute`.

```dot
wait      [kind="await-signal"];
approved  [kind="complete", outcome="approved"];
withdrawn [kind="complete", outcome="withdrawn"];
```

### Splits (0.3)

A group on the right of an arrow, `build -> {lint test}`, is a **split**: one outcome
that starts every step of the group at the same time, as a **branch** each. Two
separate arrows from one node with the same outcome stay `dot.repeated-arrow`, so a
forgotten `on="failed"` cannot become a split by accident. The step where the
branches meet again, the **gather**, is not marked: the build finds it from the shape
of the graph, as the one shared step every path from a branch into the rest of the
graph goes through first (kernel.md §2, Splits and gathers, and SWL parallel §3). A
gather waits for every branch unless `need` says how many arrivals it takes, and
`losers` says what happens to the branches it no longer needs: `stop` cancels them,
`wait` lets them finish and takes their results too. A step of kind `drop` ends a
branch and delivers nothing; `optional=true` on every arrow from a branch into its
gather says the gather may start without that branch when it dropped; and a gather
that can be left without the arrivals it needs draws an arrow `on="unmet"` for that
case. Gather attributes go into the package as `need`, `losers` and `optional`, the
last as the list of the branches whose arrows carry `optional=true`.

The build checks every rule the kernel checks (P2–P15 of kernel.md §2) and words each
for the author, at the arrow or step concerned: branches that never meet
(`dot.branches-never-meet`), an arrow crossing a branch (`dot.arrow-crosses-branch`,
`dot.arrow-into-gather`), a `complete` step inside a branch
(`dot.complete-in-branch`), a `start` inside one (`dot.start-in-branch`), a gather
attribute on a step that is no gather (`dot.not-a-gather`), a `need` above the
branches (`dot.need-too-high`), the `unmet` arrow (`dot.unmet-arrow`,
`dot.gather-can-miss`, `dot.end-can-miss`), `optional` (`dot.optional-disagrees`,
`dot.optional-with-need`, `dot.all-optional`), two branches waiting for one signal
(`dot.shared-signal`), stopping a branch with an `unsafe` step
(`dot.losers-stop-unsafe`), one gather for two splits (`dot.two-splits-one-gather`), a
`drop` step outside a branch (`dot.drop-outside-branch`), and mappings that read
another branch or `arrivals` where no branches meet (`mapping.other-branch`,
`mapping.arrivals-not-gather`). These checks run only when nothing else is wrong with
the arrows, like reachability.

### Render attributes

These are accepted anywhere an attribute list is and ignored, so the file still
renders in any DOT viewer: `label`, `xlabel`, `shape`, `style`, `color`, `fillcolor`,
`fontcolor`, `fontname`, `fontsize`, `penwidth`, `peripheries`, `width`, `height`,
`fixedsize`, `arrowhead`, `arrowtail`, `dir`, `weight`, `constraint`, `tooltip`,
`rankdir`, `splines`, `nodesep`, `ranksep`, `bgcolor`. Adding a name to this list is a
compatible change.

Any other attribute name, an attribute with meaning in the wrong place (for example
`kind` on an edge, or anything but render attributes in `node [...]` and
`edge [...]`), and an attribute given twice in one list are errors with their line.

### Names and limits

The graph id is the workflow `name` and must match `[A-Za-z0-9_.-]{1,128}`; it is
required. Node IDs match `[A-Za-z0-9_-]{1,64}`. A graph has at most 256 nodes.

## 4. Settings

`settings.json` is JSON in the package's own shape minus topology:

| Field | Required | Meaning |
| --- | --- | --- |
| `$schema` | no | The address of the settings' JSON Schema, for editors; build-only |
| `format` | yes | `runspore.workflow/0.2` or `runspore.workflow/0.3`, the one of the dialect of `workflow.dot` (`settings.format-mismatch` otherwise) |
| `limits` | no | The package's `limits` |
| `actions` | no | The package's `actions`, each optionally with `assets` |
| `nodes` | no | Per node ID, the node's non-routing fields |
| `inputSchema` | no | The package's `inputSchema`: the shape a run's input must have ([schema.md](schema.md) §4) |
| `onIntervention` | no | The package's `onIntervention`: the action spore runs each time a run needs intervention or ends failed ([host.md](host.md) §2, Telling a person) |
| `outcomes` | no | The package's `outcomes`: how a run can end, each the `outcome` of a `complete` node. Default `["ok"]` |
| `outputSchemas` | no | The package's `outputSchemas`: by outcome of `outcomes`, the schema the run's output fits when it ends with it |

`name`, `start`, a node's `kind`, its `outcomes` and a complete node's `outcome`, and
(0.3) its `need`, `losers` and `optional` come from `workflow.dot` and are not allowed
here. Any other top-level field is an error.

The shape of `settings.json` is the JSON Schema (2020-12) generated from the build's
own Rust types, published at
`https://raw.githubusercontent.com/Web-tree/runspore/main/spec/settings.schema.json`
([settings.schema.json](settings.schema.json)). `settings.json` may name it as
`"$schema"` so that an editor completes and checks it; the build checks every file
against the same schema whether or not it does. An action takes only the fields the
schema lists (`kind`, `effect`, `outcomes`, `retry`, `assets`, `priority`, and per kind: for
`command`, `argv`, `cwd`, `env`, `timeoutMs`, `output`, `exitOutcomes` and `async`; for
`native`, `function`; for `external` (0.2), `actor` and `async`; for `component`
(0.2), `module`, `grants`, `passToken`, `timeoutMs` and `async`; for `workflow`
(0.2), `workflow`, and no field but `kind` and `effect`), so a misspelt field is a
problem rather than ignored. An action whose `effect` is `pure`, `read-only` or
`idempotent` and that sets no `retry.maxAttempts` gets `"maxAttempts": 3` in the
package, so a try lost to a crash runs again on its own, as Temporal's default retry
policy retries an activity that sets none; an `unsafe` action keeps the kernel's
default of one try (kernel.md §2), and `"maxAttempts": 1` asks for one try. As in
the kernel, the same tries also cover a retryable failure, such as a command's exit
code that `exitOutcomes` does not list (kernel.md §7.3). `async` takes `timeoutMs` and
`leaseMs`, positive decimal strings, and `probe`, `watch`, `stop` and `channels`; an action's `leaseMs`
must be smaller than its `timeoutMs` (default `"3600000"`), else
`action.lease-too-long` (host.md §2, Steps outside the worker). `probe`, `watch` and
`stop` are each `{"command": {"argv", "cwd", "env", "timeoutMs"}}`, `argv` required,
or `{"component": {…}}`, and `channels` is a non-empty list of result channels
(host.md §3, Async commands).
**0.2:** a `component` action names its step runner with `module`, a file reference
like an asset's, and what the runner may do with `grants`: `programs`, `sockets`,
`folders` and `writeFolders`, each a list of strings (host.md §3, `component`). A
`./<p>` program is a file of the folder, bundled as the action's asset; a folder
`$RUNSPORE_WORK_DIR` is the step's work folder. `passToken`, a boolean, default
`true`, says whether the programs the runner starts get the attempt's token in their
environment. The build checks the runner as the
host loads it: a file that is not a component of world `runspore:runner/runner@0.2.0`
or `runspore:runner/runner@0.1.1` (or of an earlier version of either track), or lacks
its `step` export, or mixes the tracks, is `component.invalid`;
one that imports anything but the world's `host` interface is
`component.import-unsupported`, naming the import; a grant
of a kind this `spore` does not offer is `component.grant-unsupported`; a `component`
action without `module` is `component.no-module`.
**0.2:** `priority` is an integer from -1000 to 1000, default 0: which due step a
worker or an actor takes first, a higher priority before a lower one and, among
equals, the one due longest (host.md §2, Dispatch). It changes no result, only the
order; give the steps that finish a run's work a higher priority than those that
start new work, so that finished work does not wait behind it.
**0.2:** each action is also checked against the capability set of the `spore` that
builds it (host.md §2, The handshake): a `probe`, `watch` or `stop` in the `component`
form, which no `spore` offers yet, is `action.component-unsupported`; `channels` that
name no result channel it offers (this `spore` offers `store`) are
`action.no-result-channel`.

The fields a node may carry depend on its kind in the DOT:

| Kind | Fields |
| --- | --- |
| `activity` | `action` (required), `input`, `params`, `instructions`, `outputSchemas`, `loopLimits` |
| `await-signal` | `signal` (required), `instructions`, `outputSchemas`, `loopLimits` |
| `complete` | `output` |
| `fail` | `error` (required) |
| `drop` (0.3) | none |

An `activity`, `await-signal` or `fail` node therefore needs an entry in `nodes`; a
`complete` or `drop` node may omit it.

`instructions` (on a node) and `assets` (a list, on an action) are relative paths to
files inside the folder. Both are build-only: the build checks them, records the
files they name in the artifact's manifest, and leaves them out of the package.

`outputSchemas` is an object keyed by outcome ([schema.md](schema.md)). Each value is
a schema written inline, or a string: a file reference to a JSON file holding one.
Either may use the authoring form, `$defs` and `$ref` (schema.md §2). The build puts
every schema into the package in its package form: read from its file, every `$ref`
inlined, checked against the subset. The package never holds a path or a `$ref`;
the manifest records each schema file as a `source` entry.

**Endings.** `outcomes` declares how a run can end, the way an action's `outcomes`
declares how a step can end, and `outputSchemas` the schema of the run's output for
each, written as a step's `outputSchemas` are. A workflow without `outcomes` ends
`ok` and behaves exactly as before endings existed. The build refuses, each with its
own code (kernel.md W16 is the kernel's rule for all of them):

| Rule | Code |
| --- | --- |
| S2: `outcomes` empty, repeating a name, or using a reserved (`failed`, `exhausted`, `unmet`) or malformed name | `workflow.no-outcomes`, `workflow.repeated-outcome`, `workflow.reserved-outcome`, `workflow.bad-outcome` |
| S3: a `complete` node's `outcome` that `outcomes` does not list; without `outcomes`, any but `ok` | `workflow.undeclared-outcome` |
| S4: an outcome `outcomes` lists that no `complete` node ends with | `workflow.unended-outcome` |
| S5: an `outputSchemas` key that is not a declared outcome | `workflow.schema-unknown-outcome` |
| S6: `outcome` on a node that is not `complete` | `dot.outcome-not-complete` |

A schema of `outputSchemas` that is not JSON or is outside the subset is
`workflow.schema-file-not-json` or `workflow.schema-outside-subset`; it sits at the
third level of the package (schema.md §1). S1 of the SWL profile, its `requires` gate,
has no counterpart: Runspore has no profile declaration. S4 applies only to a written
`outcomes`, so a workflow without one may still end at `fail` nodes alone. A run's
output is checked against its ending's schema when it ends (kernel.md §7.4,
*Complete*).

```json
"outcomes": ["approved", "withdrawn"],
"outputSchemas": {
  "approved": {"type": "object", "required": ["reviewer"],
               "properties": {"reviewer": {"type": "string"}}}
}
```

**Workflow actions (0.2).** An action of kind `workflow` runs a child workflow as one
step: `{"kind": "workflow", "workflow": "<name>", "effect": "<effect>"}`, where
`<name>` is a folder of `workflows/` in the root's folder (§1). This is the workflow
action of the [SWL subworkflows profile](https://github.com/Web-tree/spore-workflow-language/blob/main/spec/subworkflows.md)
(§3): its contract comes from the child, not from the action. Its outcomes are the
child's `outcomes` (`["ok"]` when the child lists none), so the step routes each
ending of the child, and the arrow checks of §5 step 4 read them
(`dot.missing-child-arrow`, `dot.unknown-child-outcome`). It is tried once: the build
adds no `retry`, and the kernel gives it one attempt. The step's `input` is the
child's input; it gets no `params`.

```json
"actions": {
  "review": {"kind": "workflow", "workflow": "review", "effect": "idempotent"}
}
```

The build refuses, each with its own code (kernel.md W17 is the kernel's rule for all
of them):

| Rule | Code |
| --- | --- |
| SWL W1: a `workflow` that names no folder of the root's `workflows/` | `action.unknown-workflow` |
| SWL W2: any field of a workflow action but `kind`, `workflow` and `effect`, such as `outcomes`, `retry` or `grants` | `action.workflow-member` |
| SWL W3: a workflow action that is not `unsafe`, while the child, or a workflow it runs, holds an `unsafe` action | `action.effect-weaker-than-child` |
| SWL W4: a workflow that runs itself, directly or through other workflows; a child naming the root included | `workflow.cycle` |
| SWL W5: `params` on a step whose action is a workflow action | `node.params-for-workflow` |
| SWL W6: a child whose graph is not named as its folder; a child with a `workflows/` folder of its own; a child no workflow action of the closure runs | `workflow.child-name-mismatch`, `workflow.nested-workflows`, `workflow.unused-child` |

`spore validate` and `spore build` check and seal the closure in full, and a run runs
each invocation of a workflow action as a child run (host.md §2, Child runs). A child
folder checked by itself, `spore validate release/workflows/review`, is checked in its
root's closure: it may run the root's other children, and its package carries those
it reaches, with their files. A problem of a child it reaches is reported too, at that
child's file (`<child>/../<other>/settings.json`), and the folder is not valid.

**Shared actions.** An action may name one that has a folder of its own instead of
saying what it does ([C23](../docs/design/c23-actions-as-a-deliverable.md) R1):

```json
"actions": {
  "lint": {"use": "lint", "retry": {"maxAttempts": 1}}
}
```

`use` is the name of a folder `actions/<name>/` of the spore the workflow is in: the
nearest folder, from the workflow's own up, that holds `spore.toml` or is a `.spore/`.
A child workflow is in the spore of its root. An action of another spore is
`"use": "<dependency>/<action>"`, with the key that this spore's `spore.toml` gives the
dependency ([spore.md](spore.md) R2).
Beside it only `retry` and `priority` may stand, and each replaces the action's; an
action with a `workflow` binding takes neither. The
build **links** it: the package holds the action as if it had been written here, with the
signature's `effect` and `outcomes`, and the artifact its files (artifact.md §2, Linked
actions). Neither the kernel nor a run ever looks it up.

- A step that runs it has the signature's `outputSchemas`, or its workflow's with a
  `workflow` binding, and the `$outputSchemas` and `$resultSchema` markers read them. It may give its own for an
  outcome, which must fit the signature's (schema.md §5).
- An action with a `workflow` binding adds its workflow to the package's `workflows`, as
  `<name>.<id>` ([spore.md](spore.md) R4), and each workflow that one runs as
  `<name>.<id>.<its name>`; one that would pass 128 characters is its first 100, a `.`
  and the first 16 hex digits of the SHA-256 of the whole and a NUL. It is not in the folder's `workflows/`, and rules W4 and W6
  are checked where it is written.
- The signature's `inputSchema` and `paramsSchema` are not checked against a step yet
  (#380).

| Rule | Code |
| --- | --- |
| `use` that is not a name; another key beside it; `retry` or `priority` for a workflow | `use.not-a-name`, `use.other-key`, `use.workflow-member` |
| No such action; a workflow in no spore | `use.unknown-action`, `use.no-spore-root` |
| Of another spore: one that is no dependency, is not installed, or does not export it | `use.unknown-dependency`, `use.missing-spore`, `use.not-exported` |
| An action with problems of its own; actions that run each other in a circle | `use.broken-action`, `use.cycle` |
| A step's schema that does not fit the signature's; a signature's schema too deep for the step's place in the package | `use.schema-wider`, `use.schema-too-deep` |
| A shared action, or its workflow, that nests too deep for its place in the package | `use.too-deep` |
| A linked workflow named as a folder of `workflows/` | `use.name-clash` |
| A file of the folder itself under `.linked/` | `file.linked-folder` |
| A step's instructions at the path of one of the action's assets, or where one needs a folder | `use.file-clash` |

A problem found with the linked action, such as an outcome without an arrow, is shown at
the `use`. What is wrong inside the action is shown by `spore validate` on its folder.

Two more rules cover a workflow action's neighbours:

| Rule | Code |
| --- | --- |
| `workflow` on an action whose `kind` is not `workflow` | `action.workflow-without-kind` |
| `onIntervention` naming a workflow action | `on-intervention.workflow-action` |
| A file the root names (an asset, instructions, a step runner, a schema) inside a child's folder, `workflows/<name>/` | `file.in-child-folder` |

`inputSchema` is written the same way: one schema inline, or a file reference to a
JSON file holding one, either in the authoring form. The build puts it into the
package in its package form, checked against the subset at its place (the second
level) and for an object root (schema.md §4). A run started from the artifact has its
input checked against it; a folder without one accepts any input.

An `activity` node's `params` is how it sets up its action, apart from `input`, the
data the action gets: one action defined once in `settings.json` can serve many nodes,
each with its own settings. It is a mapping like `input` (kernel.md §2, §4), checked
the same way, with the same operators (`$get`, `$literal`, `$if`, `$uuid`, `$json`,
`$join`), and goes into the package as written. In 0.3 a `$get` path may also start
with `arrivals`, what the branches delivered to a gather (kernel.md §4). On any other kind of node it is
`node.field-not-allowed`, whose fix removes it.

```json
"implement": {
  "action": "coder",
  "params": {
    "tools": ["Read", "Edit", "Bash"],
    "schema": {"$resultSchema": {}},
    "instructions": "Make the change `task` asks for, then answer with a short summary."
  },
  "input": {"task": {"$get": ["input", "task"]}}
}
```

An `activity` node's `input` and `params` may hold the marker `{"$outputSchemas": {}}`
wherever a mapping is evaluated: as the field itself, inside its plain objects and
arrays, or as an operand of `$if`, `$uuid`, `$json` or `$join`, but not inside a
`$literal` or a `$get`, whose contents are data. The build replaces each marker with
`{"$literal": <the node's outputSchemas>}`, the schemas in package form, so a program
the step runs can read its own schemas without the workflow writing them twice.

`{"$resultSchema": {}}` is a marker in the same places. The build replaces it with
`{"$literal": <schema>}`, the schema of a result-mode answer for this node
([host.md](host.md) §2): an object `{"outcome", "output"}` with both required and no
other key. `outcome` is an `enum` of the outcomes the node's action declares. `output`
is the outcome's `outputSchemas` entry when the action declares one outcome, and
otherwise the `anyOf` of every outcome's entry, with `{}` (anything) for an outcome
with no entry. The top level is an object, never an `anyOf`: model APIs that take a
schema for structured output (a `--json-schema` flag, strict structured outputs)
refuse `anyOf`, `oneOf` and `allOf` at the top level. The schema does not tie an
output to its outcome; the host checks the output against its own outcome's schema
after the answer (host.md §2). A program given this schema can only answer with a
declared outcome, and the schema is one runspore itself can check answers against. For
an action with outcomes `ok` and `red` and a schema only for `ok`:

```json
{"type": "object",
 "properties": {"outcome": {"enum": ["ok", "red"]},
                "output": {"anyOf": [<ok's schema>, {}]}},
 "required": ["outcome", "output"], "additionalProperties": false}
```

Either marker on a node with no `outputSchemas` (`input.marker-no-schemas`), with
another key or a value other than `{}` (`input.marker-shape`), or whose copy would nest
deeper than the package allows (`input.marker-too-deep`) is an error.

`loopLimits` goes into the package as it is: an object from an outcome the node
routes to how many times in a row it may route it, for example `{"red": 3}` on the
step that judges a loop. The next `red` takes the node's `exhausted` edge, which the
node must draw (kernel.md §2, W12). The number is not drawn in the DOT; a renderer
may show it on the edge from the settings.

An item of a command's `argv`, and of an async `probe`'s, `watch`'s or `stop`'s
`command.argv`, is a string or a mapping that gives one before each try (host.md §3).
Its mappings are checked as a step's are (W10), except that a `$get` path starts with
`input`, `params`, `run` or `step` (`mapping.path-root` otherwise), and the markers
are not allowed. An `argv[0]` that is a mapping is not looked up on the machine.
A `$get` path into `input` or `params` that is evaluated whenever its item is (not
under `$literal`, not in a branch of `$if`, without `default`) is also checked against
each step that runs the action: when the step's own `input` or `params` surely gives
nothing at that path, the step would fail with `mapping.missing-path` on every try, so
the build reports `mapping.missing-path` naming the step and the path. An absent
`input` gives `null` and absent `params` give `{}`; a part that a `$get` or `$if` of
the step gives is known only at run time and is not checked. A missing key of the
step's `input` gets a `needs-review` fix that maps it from the run's input.

An action may also name a program in the folder for its async `probe`, `watch` or
`stop` (`async.<name>.command.argv[0]`) as `./<path>`. That file is bundled as the
action's asset, whether or not `assets` lists it. A bare name is not a file
reference; it is looked up on the machine when the program runs.

A file reference must be a relative path to a regular file that stays inside the
folder once `..` and every symbolic link are resolved. An absolute path, a backslash,
an escape, or a missing file is an error naming the reference. The manifest records
the reference with its `.` and `..` segments resolved by name (`a/./b/../c.md` is
`a/c.md`), and the bytes of the file it resolves to.

A file may be named by several owners, for example as the instructions of two nodes:
it becomes an entry of each. No reference may name `workflow.dot` or `settings.json`.

`onIntervention` is `{"action": "<id>", "params": <mapping>}`, `params` optional,
and goes into the package as written. `action` names an action of `actions`
(`on-intervention.unknown-action`, with the closest name as a `needs-review` fix) that
the worker runs itself: an `external` action, which waits for an actor, is
`on-intervention.external-action`. `params` is a mapping checked as a step's are
(W10), with `$get` paths starting with `input`, `nodes` or `run`, the run's context
without `from` (`mapping.path-root` otherwise). The action itself is an ordinary
action: steps may run it too, and its `argv` mappings read the params under `params`.

```json
"onIntervention": {
  "action": "notify",
  "params": {"issue": {"$get": ["input", "ticket", "issue"]}}
}
```

## 5. The build

1. Read `workflow.dot`; check the dialect (§3), then the grammar (§2) and the
   attributes (§3).
2. Check the graph: the name, `start`, node IDs and their count; no edge leaves a
   `complete`, `fail` or `drop` node; no two edges from one node share an `on`, the
   edges of one group counting as one.
3. Read `settings.json`; check its shape (§4) and that `format` agrees with the
   dialect.
4. Merge: every node in `settings.json` is in the DOT, and every node the DOT needs
   settings for has them. Each `activity` node's action exists; every outcome the
   action declares has an edge, and every edge's `on` is a declared outcome,
   `failed`, or `exhausted` when the node has `loopLimits`. A workflow action declares
   the outcomes of the child it names (§4, Workflow actions).
5. Check and strip the file references, and collect the files they name: each
   `instructions` file as an `instructions` entry owned by its node, each asset,
   each `./` probe, watch and stop program, and (0.2) each `component` action's
   `module` and `./` program grant as an `asset` entry owned by its action (both
   stay in the package, where the host reads them),
   each schema file as a `source` entry. Read each `outputSchemas` file and the
   `inputSchema` file and each file of the workflow's `outputSchemas`, inline the
   `$ref`s and check every schema against the subset
   at its place in the package (schema.md §1), the input schema also for its object
   root (schema.md §4); then replace each `$outputSchemas` and `$resultSchema` marker,
   checking that the copy still fits the package's depth limit where it lands.
6. Produce the package: `format` (the dialect's), `name` and `start` from the files
   above, `limits`, `actions` (with the default `retry.maxAttempts` of §4),
   `inputSchema`, `onIntervention`, `outcomes` and `outputSchemas` from the settings,
   and each node as its DOT `kind`, its settings fields, (0.3) its `need`, `losers`
   and `optional`, for `activity` and `await-signal`, `outcomes` mapping each edge's
   `on` to its target, or to the sorted list of the targets of its group (a split),
   and for `complete`, its DOT `outcome` when it has one. A root with children adds
   `workflows`: each child's package, built by steps 1 to 6 from its folder, keyed by
   its name, so the package digest covers the whole closure. In 0.3, when the arrows
   have no problem, find each split's gather and check the split rules (§3, Splits).
   The build checks every rule of the kernel's validation (kernel.md §2, W01 to W17)
   and the host's checks of each action itself, and words
   each problem with its own code (§6). The package then passes the kernel's
   validation like any other; a refusal there is a check the build missed (§6).
7. Seal the artifact: the canonical package bytes as `main`, `workflow.dot` and
   `settings.json` as `source` entries, and the entries of step 5, each with its
   bytes, its blob digest and `executable` when the file had an execute bit
   (artifact.md §2). Each child's own entries, its `workflow.dot` and `settings.json`
   included, join as `source` entries under `workflows/<name>/`. The same folder always gives the same manifest and the same
   package.
8. With `--composed` only: nest the sealed artifact and the kernel component in the
   composed artifact (artifact.md §7). The artifact inside is the one step 7 sealed,
   byte for byte.

## 6. Diagnostics

The build reports **every problem at once**, as diagnostics, and builds the package
only when there is none. A diagnostic is values, not text:

- a **code**, such as `action.no-effect`;
- a **place**: a JSON Pointer into `settings.json`, or a line and column of
  `workflow.dot` (or of `settings.json`, for what no pointer names, such as a key given
  twice);
- named **arguments** of five kinds: `input` (the author's value at a pointer, quoted
  from the file), `key` (the key at a pointer), `place` (a pointer, shown as
  `"actions" → "upload"`), `computed` (a value the check worked out, such as the
  closest name) and `code` (text in the author's language, such as a DOT line);
- **fixes**: concrete edits (set the value at a pointer; remove, rename or replace the
  member at a pointer; or replace a range of text), each with an applicability:
  `safe` (cannot change what the workflow means beyond fixing the problem),
  `needs-review` (probably right; the author should look) or `needs-choice` (one of
  several alternatives). The first fix is the example spore shows.

The words come from the catalogue, `crates/runspore-build/catalogue/catalogue.toml`:
one entry per code with its severity (`problem` or `warning`), a title with no
placeholders, a message, a fix, an optional why and explanation, and templates with
`{name}` placeholders and no logic. `{action}`, `{step}`, `{file}` and `{workflow}` are
filled from the place, and `{owner}` with the step or action it is in, such as
`step "build"` or `action "coder"`, or `"onIntervention"` for a place in it. Wording a template cannot express is another code. Every code
has an example folder under `catalogue/examples/`, its expected text output, and the
folder after its first fix under `catalogue/fixed/<code>/`; `spore explain <code>`
shows them, and `docs/codes/<code>.md` is generated from them. The catalogue's tests
check that every placeholder is declared and used, that every message quotes something
of the author's (or, for an absence, says so), that each example gives exactly its code
and the codes its entry lists in `also`, that its first fix gives the fixed folder,
and that every `safe` fix leaves no new problem.

Rules:

- **No follow-ons.** A check that depends on a broken part is skipped, so one mistake
  gives one message: a missing arrow is not also an unreachable step, a misspelt key
  is not also a missing one, an arrow whose outcome is not a name is not checked
  against the action. Reachability (W14, W15) is checked only when `workflow.dot` and
  the arrows have no problem.
- **The dialect stops the build.** A missing or unknown dialect is the only problem
  reported (§3). A syntax error stops the reading of `workflow.dot`; `settings.json`
  is still checked on its own.
- **No kernel wording.** No message contains the kernel's or the host's words, a rule
  number such as `W07`, or a Rust type or field error. A package the build accepted
  and the kernel refused is `spore.missed-check`: spore says it missed a check and
  asks for a bug report.
- **Typos and wrong places.** A key in the wrong place names where it belongs (a key of
  an action under `nodes`, a key of a step on an action, `name` or `start` in the
  settings). A misspelt key, step, action, start, attribute, kind or effect gets the
  closest name as a `needs-review` fix.
- **Warnings** are likely run-time mistakes that do not stop the build: an `argv[0]`
  that holds spaces and names no existing file (`command.argv-spaces`; its split is
  `safe` when the line has no quotes, `$`, globs, backslashes or other shell
  characters, else `needs-review`), and a program not found on this machine's `PATH`
  (`command.program-not-found`), since the run may happen on another machine.
- A broken diagnostic (a pointer that does not resolve, a placeholder left empty, an
  edit that does not apply) is shown as `spore.broken-message`, never dropped.

The codes, by family; [docs/codes](../docs/codes/README.md) lists each one:

| Family | What it covers |
| --- | --- |
| `dot.*` | `workflow.dot`: the dialect, its syntax, names, attributes, the start, arrows, the arrows against the actions and the endings of the child a workflow action runs (including W08, W09, W12, W14, W15), and (0.3) splits and gathers (P2–P15) |
| `settings.*` | `settings.json`: JSON, values the package cannot hold, its shape against the schema, keys that are not steps |
| `action.*`, `command.*` | Actions (W04, W07), workflow actions (W17) and command actions |
| `node.*` | Steps: the fields their kind takes, their action, signal, error, loop limits and output schemas (W11, W12, W13), and `params` for a workflow action (W17) |
| `mapping.*`, `input.*` | Mappings (W10), their operators, `argv` paths a step does not give, the `$outputSchemas` and `$resultSchema` markers, and (0.3) reads across branches (P11) |
| `schema.*` | Schema files, schemas outside the subset, and an `inputSchema` whose root is not `"type": "object"` ([schema.md](schema.md)) |
| `file.*` | File references (§4) |
| `on-intervention.*` | `onIntervention`: the action it names (§4) |
| `workflow.*` | The workflow's endings: `outcomes`, its `outputSchemas`, and each complete node's `outcome` against them (§4, W16); the closure of its child workflows: cycles, and a child's name, children and use (§1, §4, W17) |
| `spore.*` | spore itself: a missed check, a broken message |

`workflow.folder` is not a diagnostic: an entry that is neither a folder nor its
`workflow.dot`, or a folder without one of its two files, is refused before any check,
with exit code 2. How `spore` shows diagnostics, and its exit codes, are in
[cli.md](cli.md).
