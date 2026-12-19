# `workflow.undeclared-outcome`: Complete step ending with an outcome the workflow does not list

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate workflow.undeclared-outcome` reports:

```text
── Complete step ending with an outcome the workflow does not list ── workflow.undeclared-outcome/workflow.dot:6  workflow.undeclared-outcome
Step "approved" ends the run with the outcome "accepted", which workflow "review" does not list in "outcomes".

  6 │   approved  [kind="complete", outcome="accepted"];
    │                                       ^^^^^^^^^^

To fix: end it with one the workflow lists: "approved" | "withdrawn", or add "accepted" to "outcomes".
Why: a caller routes every outcome a workflow lists, so a run must not end with another.
```

The fix changes:

```text
workflow.undeclared-outcome/workflow.dot:
  6 │-  approved  [kind="complete", outcome="accepted"];
  6 │+  approved  [kind="complete", outcome="approved"];
```

The example folder is [`catalogue/examples/workflow.undeclared-outcome`](../../crates/runspore-build/catalogue/examples/workflow.undeclared-outcome).
