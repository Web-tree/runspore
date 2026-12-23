# `workflow.schema-outside-subset`: Workflow schema outside what spore checks

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate workflow.schema-outside-subset` reports:

```text
── Workflow schema outside what spore checks ── workflow.schema-outside-subset/settings.json:5  workflow.schema-outside-subset
The schema for the outcome "approved" of workflow "review" is outside what spore checks, at "/properties/score/type": `number` is not allowed: data holds integers only; use `integer`.

  5 │     "approved": { "type": "object", "properties": { "score": { "type": "number" } } }
    │                                                                ^^^^^^

To fix: use only the parts of JSON Schema that spec/schema.md lists.
```

The fix changes:

```text
workflow.schema-outside-subset/settings.json:
  5 │-    "approved": { "type": "object", "properties": { "score": { "type": "number" } } }
  5 │+    "approved": {
  6 │+      "type": "object",
  7 │+      "properties": { "score": { "type": "integer" } }
  8 │+    }
```

The example folder is [`catalogue/examples/workflow.schema-outside-subset`](../../crates/runspore-build/catalogue/examples/workflow.schema-outside-subset).
