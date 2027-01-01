# `use.schema-too-deep`: Schema too deep for this step

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate use.schema-too-deep` reports:

```text
── Schema too deep for this step ── use.schema-too-deep/workflows/inner/settings.json:4  use.schema-too-deep
The schema that "step" promises for "ok" nests too deep for a step of a workflow inside another.

  4 │   "nodes": {"step": {"action": "step"}}
    │                                ^^^^^^

To fix: make the schema in the action's folder flatter; a step there has two levels less than one of a workflow by itself.
```

The fix changes:

```text
use.schema-too-deep/actions/measure/ok.json:
  1 │-{"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "integer"}}}}}}}}}}}}}}}}}}}}}}}}}}}
  1 │+{"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "integer"}}}}}}}
```

The example folder is [`catalogue/examples/use.schema-too-deep`](../../crates/runspore-build/catalogue/examples/use.schema-too-deep).
