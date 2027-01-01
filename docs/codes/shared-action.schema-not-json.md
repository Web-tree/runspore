# `shared-action.schema-not-json`: Schema file that is not JSON

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate shared-action.schema-not-json` reports:

```text
── Schema file that is not JSON ── shared-action.schema-not-json/action.json:3  shared-action.schema-not-json
The schema file "schemas/input.json" for "inputSchema" is not JSON that spore can read.

  3 │   "signature": {"effect": "idempotent", "inputSchema": "schemas/input.json"},
    │                                                        ^^^^^^^^^^^^^^^^^^^^

To fix: make it a JSON object, with whole numbers only.
```

The fix changes:

```text
shared-action.schema-not-json/schemas/input.json:
  1 │-{"type": "object"
  1 │+{"type": "object"}
```

The example folder is [`catalogue/examples/shared-action.schema-not-json`](../../crates/runspore-build/catalogue/examples/shared-action.schema-not-json).
