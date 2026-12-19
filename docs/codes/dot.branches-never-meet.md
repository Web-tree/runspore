# `dot.branches-never-meet`: Branches that never meet

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate dot.branches-never-meet` reports:

```text
── Branches that never meet ── dot.branches-never-meet/workflow.dot:9  dot.branches-never-meet
The branches "lint" | "test" that start here from step "build" never all meet at one step.

  9 │   build -> {lint test};
    │   ^^^^^^^^^^^^^^^^^^^^

To fix: draw every branch to one step where their results come together, before any other step they share.
Why: a step after a split reads each branch's result from the step where the branches meet; without one, the run would not know when to go on.
```

The fix changes:

```text
dot.branches-never-meet/workflow.dot:
  7 │-  other [kind="complete"];
  8 │-
  9 │-  build -> {lint test};
 10 │-  lint -> done;
 11 │-  test -> other;
  7 │+
  8 │+  build -> {lint test};
  9 │+  lint -> done;
 10 │+  test -> done;
```

The example folder is [`catalogue/examples/dot.branches-never-meet`](../../crates/runspore-build/catalogue/examples/dot.branches-never-meet).
