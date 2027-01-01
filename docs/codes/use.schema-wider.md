# `use.schema-wider`: Schema wider than the action's

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate use.schema-wider` reports:

```text
── Schema wider than the action's ── use.schema-wider/settings.json:4  use.schema-wider
The step's schema for "ok" allows what the action's does not: {} fits it, and the action's refuses it: /warnings: required, but missing.

  4 │   "nodes": {"lint": {"action": "lint", "outputSchemas": {"ok": {"type": "object"}}}}
    │                                                          ^^^^

To fix: allow no more than the action does, or leave the schema out; the step then has the action's.
```

The fix changes:

```text
use.schema-wider/settings.json:
  4 │-  "nodes": {"lint": {"action": "lint", "outputSchemas": {"ok": {"type": "object"}}}}
  4 │+  "nodes": {"lint": {"action": "lint"}}
```

The example folder is [`catalogue/examples/use.schema-wider`](../../crates/runspore-build/catalogue/examples/use.schema-wider).
