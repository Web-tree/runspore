# `shared-action.no-workflow`: No workflow in the folder

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate shared-action.no-workflow` reports:

```text
── No workflow in the folder ── shared-action.no-workflow/action.json:4  shared-action.no-workflow
action.json says the action runs a workflow, and there is no workflow.dot beside it.

  4 │   "binding": {"kind": "workflow"}
    │                       ^^^^^^^^^^

To fix: put workflow.dot and settings.json in this folder.
```

The fix changes:

```text
shared-action.no-workflow/settings.json:
  1 │+{"format": "runspore.workflow/0.2"}
shared-action.no-workflow/workflow.dot:
  1 │+digraph review {
  2 │+  dialect="runspore/0.2"; start=done;
  3 │+  done [kind=complete];
  4 │+}
```

The example folder is [`catalogue/examples/shared-action.no-workflow`](../../crates/runspore-build/catalogue/examples/shared-action.no-workflow).
