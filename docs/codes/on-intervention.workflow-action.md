# `on-intervention.workflow-action`: onIntervention runs a workflow action

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate on-intervention.workflow-action` reports:

```text
── onIntervention runs a workflow action ── on-intervention.workflow-action/settings.json:12  on-intervention.workflow-action
"onIntervention" runs action "review", which runs a child workflow.

 12 │   "onIntervention": { "action": "review" }
    │                                 ^^^^^^^^

To fix: name an action the worker runs itself, such as a command.
Why: a child workflow runs as the step of its caller, and spore runs "onIntervention" beside the run, not as one of its steps.
```

The fix changes:

```text
on-intervention.workflow-action/settings.json:
  5 │-    "review": { "kind": "workflow", "workflow": "review", "effect": "idempotent" }
  6 │-  },
  7 │-  "nodes": {
  8 │-    "build": { "action": "build" },
  9 │-    "review": { "action": "review" },
 10 │-    "abandon": { "error": { "code": "release.withdrawn", "message": "The review was withdrawn." } }
 11 │-  },
 12 │-  "onIntervention": { "action": "review" }
  5 │+    "review": { "kind": "workflow", "workflow": "review", "effect": "idempotent" },
  6 │+    "notify": { "kind": "command", "argv": ["make", "notify"], "effect": "idempotent" }
  7 │+  },
  8 │+  "nodes": {
  9 │+    "build": { "action": "build" },
 10 │+    "review": { "action": "review" },
 11 │+    "abandon": { "error": { "code": "release.withdrawn", "message": "The review was withdrawn." } }
 12 │+  },
 13 │+  "onIntervention": { "action": "notify" }
```

The example folder is [`catalogue/examples/on-intervention.workflow-action`](../../crates/runspore-build/catalogue/examples/on-intervention.workflow-action).
