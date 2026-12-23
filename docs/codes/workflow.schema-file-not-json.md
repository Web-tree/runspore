# `workflow.schema-file-not-json`: Workflow schema file that is not JSON

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate workflow.schema-file-not-json` reports:

```text
── Workflow schema file that is not JSON ── workflow.schema-file-not-json/settings.json:4  workflow.schema-file-not-json
The schema file "schemas/approved.json" for the outcome "approved" of workflow "review" is not JSON that spore can read.

  4 │   "outputSchemas": { "approved": "schemas/approved.json" },
    │                                  ^^^^^^^^^^^^^^^^^^^^^^^

To fix: make it a JSON object, with whole numbers only.
```

The fix changes:

```text
workflow.schema-file-not-json/schemas/approved.json:
  1 │-type: object
  1 │+{"type": "object"}
```

The example folder is [`catalogue/examples/workflow.schema-file-not-json`](../../crates/runspore-build/catalogue/examples/workflow.schema-file-not-json).
