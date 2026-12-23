# `dot.not-a-gather`: Attribute for a step where branches meet

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate dot.not-a-gather` reports:

```text
── Attribute for a step where branches meet ── dot.not-a-gather/workflow.dot:5  dot.not-a-gather
Step "build" has need, but it is not a step where the branches of a split meet.

  5 │   build [label="Build", need="all"];
    │                              ^^^^^

To fix: remove it, or draw a group of steps {a b} before it so that their branches meet here.
Why: need, losers and optional say how a step waits for the branches of a split; spore finds that step from the arrows, so the attribute has no meaning anywhere else.
```

The fix changes:

```text
dot.not-a-gather/workflow.dot:
  5 │-  build [label="Build", need="all"];
  5 │+  build [label="Build"];
```

The example folder is [`catalogue/examples/dot.not-a-gather`](../../crates/runspore-build/catalogue/examples/dot.not-a-gather).
