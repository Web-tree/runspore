# `dot.need-too-high`: need above the branches that arrive

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate dot.need-too-high` reports:

```text
── need above the branches that arrive ── dot.need-too-high/workflow.dot:6  dot.need-too-high
Step "done" has need="3", and only 2 branches lead to it.

  6 │   done  [kind="complete", need="3"];
    │                                ^^^

To fix: lower it to 2 or less, or write need="all".
```

The fix changes:

```text
dot.need-too-high/workflow.dot:
  6 │-  done  [kind="complete", need="3"];
  6 │+  done  [kind="complete", need="all"];
```

The example folder is [`catalogue/examples/dot.need-too-high`](../../crates/runspore-build/catalogue/examples/dot.need-too-high).
