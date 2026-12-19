# `dot.drop-start`: Run that starts at a drop step

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate dot.drop-start` reports:

```text
── Run that starts at a drop step ── dot.drop-start/workflow.dot:3  dot.drop-start
workflow.dot starts the run at step "skip", a "drop" step, which only ends a branch and is never entered.

  3 │   start   = "skip";
    │             ^^^^^^

To fix: start at the step the run begins with.
```

The fix changes:

```text
dot.drop-start/workflow.dot:
  3 │-  start   = "skip";
  4 │-
  5 │-  skip [kind="drop"];
  3 │+  start   = "done";
  4 │+
  5 │+  done [kind="complete"];
```

The example folder is [`catalogue/examples/dot.drop-start`](../../crates/runspore-build/catalogue/examples/dot.drop-start).
