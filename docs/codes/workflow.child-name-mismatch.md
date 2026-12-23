# `workflow.child-name-mismatch`: Child workflow named other than its folder

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate workflow.child-name-mismatch` reports:

```text
── Child workflow named other than its folder ── workflow.child-name-mismatch/workflows/review/workflow.dot:1  workflow.child-name-mismatch
The child workflow in folder "review" of workflows/ is named "check" in workflow.dot; a child workflow has its folder's name.

  1 │ digraph "check" {
    │         ^^^^^^^

To fix: name the graph "review", the name a workflow action runs it by.
```

The fix changes:

```text
workflow.child-name-mismatch/workflows/review/workflow.dot:
  1 │-digraph "check" {
  1 │+digraph "review" {
```

The example folder is [`catalogue/examples/workflow.child-name-mismatch`](../../crates/runspore-build/catalogue/examples/workflow.child-name-mismatch).
