# `dot.outcome-not-complete`: Outcome on a step that is not a complete step

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate dot.outcome-not-complete` reports:

```text
── Outcome on a step that is not a complete step ── dot.outcome-not-complete/workflow.dot:5  dot.outcome-not-complete
Step "wait" has outcome="approved", but its kind is "await-signal"; only a complete step ends the run with an outcome.

  5 │   wait      [kind="await-signal", outcome="approved"];
    │                                           ^^^^^^^^^^

To fix: remove the attribute; the arrows out of a step, with on=, give its outcomes.
```

The fix changes:

```text
dot.outcome-not-complete/workflow.dot:
  5 │-  wait      [kind="await-signal", outcome="approved"];
  5 │+  wait      [kind="await-signal"];
```

The example folder is [`catalogue/examples/dot.outcome-not-complete`](../../crates/runspore-build/catalogue/examples/dot.outcome-not-complete).
