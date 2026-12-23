# `node.params-for-workflow`: Params for a step that runs a workflow

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate node.params-for-workflow` reports:

```text
── Params for a step that runs a workflow ── node.params-for-workflow/settings.json:10  node.params-for-workflow
Step "review" has "params", but its action "review" runs a workflow, which takes only its input.

  9 │     "review": { "action": "review",
 10 │       "params": { "reviewers": 2 } },
    │       ^^^^^^^^

To fix: remove "params"; pass what the child workflow needs in "input".
```

The fix changes:

```text
node.params-for-workflow/settings.json:
  9 │-    "review": { "action": "review",
 10 │-      "params": { "reviewers": 2 } },
  9 │+    "review": { "action": "review" },
```

The example folder is [`catalogue/examples/node.params-for-workflow`](../../crates/runspore-build/catalogue/examples/node.params-for-workflow).
