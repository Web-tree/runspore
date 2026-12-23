# `dot.end-can-miss`: End step that can be left without what it needs

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate dot.end-can-miss` reports:

```text
── End step that can be left without what it needs ── dot.end-can-miss/workflow.dot:6  dot.end-can-miss
Step "done" ends the run where the branches meet, and can be left without the arrivals it needs, because a branch it waits for can end at a "drop" step.

  6 │   done  [kind="complete"];
    │   ^^^^

To fix: mark the arrows of that branch optional=true, or put a step before it that draws an arrow for "unmet".
```

The fix changes:

```text
dot.end-can-miss/workflow.dot:
 11 │-  test -> done;
 11 │+  test -> done [optional=true];
```

The example folder is [`catalogue/examples/dot.end-can-miss`](../../crates/runspore-build/catalogue/examples/dot.end-can-miss).
