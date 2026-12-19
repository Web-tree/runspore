# `dot.losers-stop-unsafe`: Stopping a branch that must not be interrupted

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate dot.losers-stop-unsafe` reports:

```text
── Stopping a branch that must not be interrupted ── dot.losers-stop-unsafe/workflow.dot:6  dot.losers-stop-unsafe
Step "done" stops the branches it no longer needs once it has enough arrivals, and step "test" in one of them runs "charge", an unsafe action that must not be interrupted.

  6 │   done  [kind="complete", need="any"];
    │   ^^^^

To fix: let it wait for every branch instead:   done [losers="wait"];
```

The fix changes:

```text
dot.losers-stop-unsafe/workflow.dot:
 10 │+  done [losers="wait"];
```

The example folder is [`catalogue/examples/dot.losers-stop-unsafe`](../../crates/runspore-build/catalogue/examples/dot.losers-stop-unsafe).
