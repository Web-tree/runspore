# `dot.two-splits-one-gather`: Step where two splits meet

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate dot.two-splits-one-gather` reports:

```text
── Step where two splits meet ── dot.two-splits-one-gather/workflow.dot:7  dot.two-splits-one-gather
Step "done" is where the branches of more than one split meet: the splits at steps "build" | "other".

  7 │   done  [kind="complete"];
    │   ^^^^

To fix: give each split its own step where its branches meet.
```

The fix changes:

```text
dot.two-splits-one-gather/workflow.dot:
  8 │-
  9 │-  build -> {lint test};
 10 │-  {lint test} -> done;
 11 │-  build -> other [on="warn"];
 12 │-  other -> {pack sign};
 13 │-  {pack sign} -> done;
  8 │+  sent  [kind="complete"];
  9 │+
 10 │+  build -> {lint test};
 11 │+  {lint test} -> done;
 12 │+  build -> other [on="warn"];
 13 │+  other -> {pack sign};
 14 │+  {pack sign} -> sent;
```

The example folder is [`catalogue/examples/dot.two-splits-one-gather`](../../crates/runspore-build/catalogue/examples/dot.two-splits-one-gather).
