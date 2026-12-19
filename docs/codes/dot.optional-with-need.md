# `dot.optional-with-need`: optional beside a need below all

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate dot.optional-with-need` reports:

```text
── optional beside a need below all ── dot.optional-with-need/workflow.dot:6  dot.optional-with-need
Step "done" has need="any" and an optional branch, and optional only goes with waiting for every branch.

  6 │   done  [kind="complete", need="any"];
    │                                ^^^^^

To fix: remove need, or remove optional=true from the arrows into "done".
```

The fix changes:

```text
dot.optional-with-need/workflow.dot:
  6 │-  done  [kind="complete", need="any"];
  6 │+  done  [kind="complete"];
```

The example folder is [`catalogue/examples/dot.optional-with-need`](../../crates/runspore-build/catalogue/examples/dot.optional-with-need).
