# `dot.missing-child-arrow`: Missing arrow for an ending of a child workflow

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate dot.missing-child-arrow` reports:

```text
── Missing arrow for an ending of a child workflow ── dot.missing-child-arrow/workflow.dot:6  dot.missing-child-arrow
Step "review" runs workflow "review", which can end with "withdrawn", but no arrow leaves the step for "withdrawn".

  6 │   review  [label="Review it"];
    │   ^^^^^^

To fix: draw the arrow, for example   review -> publish [on="withdrawn"];
Why: a step that runs a workflow ends as that workflow ends, so the run needs a way on from each of its endings.
```

The fix changes:

```text
dot.missing-child-arrow/workflow.dot:
 11 │+  review -> publish [on="withdrawn"];
```

The example folder is [`catalogue/examples/dot.missing-child-arrow`](../../crates/runspore-build/catalogue/examples/dot.missing-child-arrow).
