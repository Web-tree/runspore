# `dot.gather-can-miss`: Meeting step that can be left without what it needs

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate dot.gather-can-miss` reports:

```text
── Meeting step that can be left without what it needs ── dot.gather-can-miss/workflow.dot:6  dot.gather-can-miss
Step "done" can be left without the arrivals it needs, because a branch it waits for can end at a "drop" step.

  6 │   done   [label="Report"];
    │   ^^^^

To fix: draw an arrow for the outcome "unmet" to the step that handles it, for example   done -> finish [on="unmet"];
```

The fix changes:

```text
dot.gather-can-miss/workflow.dot:
 15 │+  done -> finish [on="unmet"];
```

The example folder is [`catalogue/examples/dot.gather-can-miss`](../../crates/runspore-build/catalogue/examples/dot.gather-can-miss).
