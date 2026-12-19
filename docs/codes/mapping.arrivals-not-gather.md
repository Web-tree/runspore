# `mapping.arrivals-not-gather`: arrivals read where no branches meet

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate mapping.arrivals-not-gather` reports:

```text
── arrivals read where no branches meet ── mapping.arrivals-not-gather/settings.json:16  mapping.arrivals-not-gather
Step "done" reads "arrivals", and it is not a step where the branches of a split meet.

 16 │     "done": {
    │     ^^^^^^

To fix: read "nodes" instead, or draw a group of steps before it so that their branches meet here.
```

The fix changes:

```text
mapping.arrivals-not-gather/settings.json:
 19 │-          "arrivals"
 19 │+          "nodes",
 20 │+          "build",
 21 │+          "output"
```

The example folder is [`catalogue/examples/mapping.arrivals-not-gather`](../../crates/runspore-build/catalogue/examples/mapping.arrivals-not-gather).
