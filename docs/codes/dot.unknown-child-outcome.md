# `dot.unknown-child-outcome`: Arrow for an outcome the child workflow does not end with

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate dot.unknown-child-outcome` reports:

```text
── Arrow for an outcome the child workflow does not end with ── dot.unknown-child-outcome/workflow.dot:13  dot.unknown-child-outcome
Step "review" has an arrow for the outcome "expired", but workflow "review", which it runs, does not end with it.

 13 │   review -> abandon [on="expired"];
    │   ^^^^^^^^^^^^^^^^^

To fix: use an outcome it ends with: "approved" | "withdrawn", or add "expired" to "outcomes" of workflow "review".
```

The fix changes:

```text
dot.unknown-child-outcome/workflow.dot:
 13 │-  review -> abandon [on="expired"];
```

The example folder is [`catalogue/examples/dot.unknown-child-outcome`](../../crates/runspore-build/catalogue/examples/dot.unknown-child-outcome).
