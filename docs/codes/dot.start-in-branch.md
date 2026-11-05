# `dot.start-in-branch`: First step inside a split

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate dot.start-in-branch` reports:

```text
── First step inside a split ── dot.start-in-branch/workflow.dot:3  dot.start-in-branch
workflow.dot starts the run at step "lint", which is inside the branches of a split or where they meet, and a run starts before any split.

  3 │   start   = "lint";
    │             ^^^^^^

To fix: start at a step before the split.
```

The fix changes:

```text
dot.start-in-branch/workflow.dot:
  3 │-  start   = "lint";
  3 │+  start   = "build";
```

The example folder is [`catalogue/examples/dot.start-in-branch`](../../crates/runspore-build/catalogue/examples/dot.start-in-branch).
