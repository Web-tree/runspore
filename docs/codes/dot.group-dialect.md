# `dot.group-dialect`: Group of steps in an older dialect

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate dot.group-dialect` reports:

```text
── Group of steps in an older dialect ── dot.group-dialect/workflow.dot:8  dot.group-dialect
workflow.dot draws a group of steps here, which dialect "runspore/0.2" does not have.

  8 │   build -> {lint test};
    │            ^

To fix: write dialect = "runspore/0.3" here and "format": "runspore.workflow/0.3" in settings.json; a group then starts its steps at the same time.
Why: a group beside an arrow starts several branches at once, which a workflow written for an older dialect never does, so spore does not guess.
```

The fix changes:

```text
dot.group-dialect/settings.json:
  2 │-  "format": "runspore.workflow/0.2",
  2 │+  "format": "runspore.workflow/0.3",
dot.group-dialect/workflow.dot:
  2 │-  dialect = "runspore/0.2";
  2 │+  dialect = "runspore/0.3";
```

The example folder is [`catalogue/examples/dot.group-dialect`](../../crates/runspore-build/catalogue/examples/dot.group-dialect).
