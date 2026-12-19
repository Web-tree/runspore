# `action.effect-weaker-than-child`: Workflow action that is not unsafe, running an unsafe action

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate action.effect-weaker-than-child` reports:

```text
── Workflow action that is not unsafe, running an unsafe action ── action.effect-weaker-than-child/settings.json:5  action.effect-weaker-than-child
Action "review" runs workflow "review" with effect "idempotent", but action "post" of workflow "review" that it reaches is "unsafe".

  5 │     "review": { "kind": "workflow", "workflow": "review", "effect": "idempotent" }
    │                                                                     ^^^^^^^^^^^^

To fix: make the effect of action "review" "unsafe".
Why: a child cut off in the middle may stop with an unsafe step done or not, so its caller must not run it again on its own either.
```

The fix changes:

```text
action.effect-weaker-than-child/settings.json:
  5 │-    "review": { "kind": "workflow", "workflow": "review", "effect": "idempotent" }
  5 │+    "review": { "kind": "workflow", "workflow": "review", "effect": "unsafe" }
```

The example folder is [`catalogue/examples/action.effect-weaker-than-child`](../../crates/runspore-build/catalogue/examples/action.effect-weaker-than-child).
