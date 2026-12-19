# `dot.group-too-small`: Group with fewer than two steps

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate dot.group-too-small` reports:

```text
── Group with fewer than two steps ── dot.group-too-small/workflow.dot:8  dot.group-too-small
The group here in workflow.dot has fewer than two steps, and a group starts two or more branches at once.

  8 │   build -> {lint};
    │            ^^^^^^

To fix: write the one step without braces, or add the steps that should start with it.
```

The fix changes:

```text
dot.group-too-small/workflow.dot:
  8 │-  build -> {lint};
  8 │+  build -> lint;
```

The example folder is [`catalogue/examples/dot.group-too-small`](../../crates/runspore-build/catalogue/examples/dot.group-too-small).
