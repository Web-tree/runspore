# `use.name-clash`: Two workflows with one name

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate use.name-clash` reports:

```text
── Two workflows with one name ── use.name-clash/settings.json:4  use.name-clash
"measure" brings a workflow named "measure.709e80c88487a241", and workflows/ has a folder of that name.

  4 │     "step": {"use": "measure"},
    │                     ^^^^^^^^^

To fix: rename the folder in workflows/, and its graph.
```

The fix changes:

```text
use.name-clash/workflows/measure.709e80c88487a241: removed
use.name-clash/settings.json:
  5 │-    "own": {"kind": "workflow", "workflow": "measure.709e80c88487a241", "effect": "pure"}
  5 │+    "own": {"kind": "workflow", "workflow": "own", "effect": "pure"}
use.name-clash/workflows/own/settings.json:
  1 │+{
  2 │+  "format": "runspore.workflow/0.2",
  3 │+  "actions": {"step": {"kind": "command", "argv": ["make", "measure"], "effect": "pure"}},
  4 │+  "nodes": {"step": {"action": "step"}}
  5 │+}
use.name-clash/workflows/own/workflow.dot:
  1 │+digraph "own" {
  2 │+  dialect="runspore/0.2"; start=step;
  3 │+  step -> done;
  4 │+  done [kind=complete];
  5 │+}
```

The example folder is [`catalogue/examples/use.name-clash`](../../crates/runspore-build/catalogue/examples/use.name-clash).
