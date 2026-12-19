# `dot.all-optional`: Every branch optional

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate dot.all-optional` reports:

```text
── Every branch optional ── dot.all-optional/workflow.dot:6  dot.all-optional
Every branch into step "done" is optional, so it could start with no arrival at all.

  6 │   done  [kind="complete"];
    │   ^^^^

To fix: leave at least one branch without optional=true.
```

The fix changes:

```text
dot.all-optional/workflow.dot:
  9 │-  lint -> done [optional=true];
  9 │+  lint -> done;
```

The example folder is [`catalogue/examples/dot.all-optional`](../../crates/runspore-build/catalogue/examples/dot.all-optional).
