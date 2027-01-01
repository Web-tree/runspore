# `use.workflow-too-deep`: Workflow too deep to be used

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate use.workflow-too-deep` reports:

```text
── Workflow too deep to be used ── use.workflow-too-deep/settings.json:3  use.workflow-too-deep
"measure" runs a workflow that nests too deep to be part of another.

  3 │   "actions": {"step": {"use": "measure"}},
    │                               ^^^^^^^^^

To fix: make what nests in that workflow flatter, most likely a schema; inside another it has two levels less than by itself.
```

The fix changes:

```text
use.workflow-too-deep/actions/measure/ok.json:
  1 │-{"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "integer"}}}}}}}}}}}}}}}}}}}}}}}}}}}
  1 │+{"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "integer"}}}}}}}
```

The example folder is [`catalogue/examples/use.workflow-too-deep`](../../crates/runspore-build/catalogue/examples/use.workflow-too-deep).
