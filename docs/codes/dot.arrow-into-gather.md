# `dot.arrow-into-gather`: Arrow into a meeting step from outside its branches

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate dot.arrow-into-gather` reports:

```text
── Arrow into a meeting step from outside its branches ── dot.arrow-into-gather/workflow.dot:10  dot.arrow-into-gather
The arrow build -> done [on="warn"]; in workflow.dot goes into step "done", where the branches of the split at step "build" meet, from outside those branches.

 10 │   build -> done [on="warn"];
    │   ^^^^^^^^^^^^^

To fix: only the branches lead there; draw this arrow to another step.
```

The fix changes:

```text
dot.arrow-into-gather/workflow.dot:
  7 │-
  8 │-  build -> {lint test};
  9 │-  {lint test} -> done;
 10 │-  build -> done [on="warn"];
  7 │+  stop  [kind="complete"];
  8 │+
  9 │+  build -> {lint test};
 10 │+  {lint test} -> done;
 11 │+  build -> stop [on="warn"];
```

The example folder is [`catalogue/examples/dot.arrow-into-gather`](../../crates/runspore-build/catalogue/examples/dot.arrow-into-gather).
