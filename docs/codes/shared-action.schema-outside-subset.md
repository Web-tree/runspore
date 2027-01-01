# `shared-action.schema-outside-subset`: Schema outside what spore checks

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate shared-action.schema-outside-subset` reports:

```text
── Schema outside what spore checks ── shared-action.schema-outside-subset/action.json:3  shared-action.schema-outside-subset
The schema for "inputSchema" is outside what spore checks, at "/pattern": `pattern` is not in the schema subset.

  3 │   "signature": {"effect": "idempotent", "inputSchema": {"type": "string", "pattern": "^a"}},
    │                                                                           ^^^^^^^^^

To fix: use only the parts of JSON Schema that spec/schema.md lists.
```

The fix changes:

```text
shared-action.schema-outside-subset/action.json:
  3 │-  "signature": {"effect": "idempotent", "inputSchema": {"type": "string", "pattern": "^a"}},
  3 │+  "signature": {"effect": "idempotent", "inputSchema": {"type": "string"}},
```

The example folder is [`catalogue/examples/shared-action.schema-outside-subset`](../../crates/runspore-build/catalogue/examples/shared-action.schema-outside-subset).
