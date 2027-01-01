# `use.workflow-member`: Key that a workflow does not take

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate use.workflow-member` reports:

```text
── Key that a workflow does not take ── use.workflow-member/settings.json:3  use.workflow-member
"retry" is not for "lint", which runs a workflow.

  3 │   "actions": {"lint": {"use": "lint", "retry": {"maxAttempts": 2}}},
    │                                       ^^^^^^^

To fix: remove it; the steps inside the workflow have their own.
Why: a workflow is run once for each time the step is reached, and what may be tried again is in its steps.
```

The fix changes:

```text
use.workflow-member/settings.json:
  3 │-  "actions": {"lint": {"use": "lint", "retry": {"maxAttempts": 2}}},
  3 │+  "actions": {"lint": {"use": "lint"}},
```

The example folder is [`catalogue/examples/use.workflow-member`](../../crates/runspore-build/catalogue/examples/use.workflow-member).
