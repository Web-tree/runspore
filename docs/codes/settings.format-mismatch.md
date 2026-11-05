# `settings.format-mismatch`: Format of another version

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate settings.format-mismatch` reports:

```text
── Format of another version ── settings.format-mismatch/settings.json:2  settings.format-mismatch
Format "runspore.workflow/0.2" belongs to another version than the dialect "runspore/0.3" of workflow.dot.

  2 │   "format": "runspore.workflow/0.2",
    │             ^^^^^^^^^^^^^^^^^^^^^^^

To fix: change it to "runspore.workflow/0.3".
```

The fix changes:

```text
settings.format-mismatch/settings.json:
  2 │-  "format": "runspore.workflow/0.2",
  2 │+  "format": "runspore.workflow/0.3",
```

The example folder is [`catalogue/examples/settings.format-mismatch`](../../crates/runspore-build/catalogue/examples/settings.format-mismatch).
