# `dot.shared-signal`: Two branches waiting for one signal

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate dot.shared-signal` reports:

```text
── Two branches waiting for one signal ── dot.shared-signal/workflow.dot:7  dot.shared-signal
Steps "approve" and "confirm" wait for the same signal "approval" in two branches that run at the same time, so either could take a signal meant for the other.

  7 │   confirm [kind="await-signal"];
    │   ^^^^^^^

To fix: give each branch its own signal name.
```

The fix changes:

```text
dot.shared-signal/settings.json:
 26 │-      "signal": "approval"
 26 │+      "signal": "confirmation"
```

The example folder is [`catalogue/examples/dot.shared-signal`](../../crates/runspore-build/catalogue/examples/dot.shared-signal).
