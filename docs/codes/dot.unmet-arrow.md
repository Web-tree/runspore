# `dot.unmet-arrow`: Arrow for unmet that can never be taken

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate dot.unmet-arrow` reports:

```text
── Arrow for unmet that can never be taken ── dot.unmet-arrow/workflow.dot:13  dot.unmet-arrow
Step "done" has an arrow for the outcome "unmet", and it can never be left without the arrivals it needs.

 13 │   done -> redo [on="unmet"];
    │   ^^^^^^^^^^^^

To fix: remove the arrow; "unmet" is for a step where branches meet when a branch it needs can end at a "drop" step.
```

The fix changes:

```text
dot.unmet-arrow/workflow.dot:
  8 │-  redo   [kind="complete"];
  9 │-
 10 │-  build -> {lint test};
 11 │-  {lint test} -> done;
 12 │-  done -> finish;
 13 │-  done -> redo [on="unmet"];
  8 │+
  9 │+  build -> {lint test};
 10 │+  {lint test} -> done;
 11 │+  done -> finish;
```

The example folder is [`catalogue/examples/dot.unmet-arrow`](../../crates/runspore-build/catalogue/examples/dot.unmet-arrow).
