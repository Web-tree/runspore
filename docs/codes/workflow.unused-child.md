# `workflow.unused-child`: Child workflow that nothing runs

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate workflow.unused-child` reports:

```text
── Child workflow that nothing runs ── workflow.unused-child/workflows/notify/workflow.dot:1  workflow.unused-child
Child workflow "notify" is in workflows/ of workflow "release", but no workflow action of "release" or of its children runs it.

  1 │ digraph "notify" {

To fix: remove its folder "notify" from workflows/, or run it from a step with an action of kind "workflow".
Why: the artifact seals every child, so one that never runs would only change its digest.
```

The fix changes:

```text
workflow.unused-child/settings.json:
  5 │-    "review": { "kind": "workflow", "workflow": "review", "effect": "idempotent" }
  6 │-  },
  7 │-  "nodes": {
  8 │-    "build": { "action": "build" },
  9 │-    "review": { "action": "review" },
 10 │-    "abandon": { "error": { "code": "release.withdrawn", "message": "The review was withdrawn." } }
  5 │+    "review": { "kind": "workflow", "workflow": "review", "effect": "idempotent" },
  6 │+    "notify": { "kind": "workflow", "workflow": "notify", "effect": "idempotent" }
  7 │+  },
  8 │+  "nodes": {
  9 │+    "build": { "action": "build" },
 10 │+    "review": { "action": "review" },
 11 │+    "abandon": { "error": { "code": "release.withdrawn", "message": "The review was withdrawn." } },
 12 │+    "notify": { "action": "notify" }
workflow.unused-child/workflow.dot:
  7 │-  publish [kind="complete"];
  8 │-  abandon [kind="fail"];
  9 │-
 10 │-  build -> review;
 11 │-  review -> publish [on="approved"];
  7 │+  notify  [label="Tell the team"];
  8 │+  publish [kind="complete"];
  9 │+  abandon [kind="fail"];
 10 │+
 11 │+  build -> review;
 12 │+  review -> notify [on="approved"];
 13 │+  notify -> publish;
```

The example folder is [`catalogue/examples/workflow.unused-child`](../../crates/runspore-build/catalogue/examples/workflow.unused-child).
