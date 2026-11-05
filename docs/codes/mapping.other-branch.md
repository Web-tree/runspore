# `mapping.other-branch`: Reading a step of another branch

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate mapping.other-branch` reports:

```text
── Reading a step of another branch ── mapping.other-branch/settings.json:19  mapping.other-branch
Step "test" reads step "lint", which runs in another branch at the same time and may not have run yet.

 19 │     "test": {
    │     ^^^^^^

To fix: read it after the branches meet, from the step where they meet or a later one.
```

The fix changes:

```text
mapping.other-branch/settings.json:
 20 │-      "action": "step",
 21 │-      "input": {
 22 │-        "$get": [
 23 │-          "nodes",
 24 │-          "lint",
 25 │-          "output"
 26 │-        ]
 27 │-      }
 20 │+      "action": "step"
```

The example folder is [`catalogue/examples/mapping.other-branch`](../../crates/runspore-build/catalogue/examples/mapping.other-branch).
