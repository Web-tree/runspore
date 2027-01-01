# `file.linked-folder`: File in the folder of shared actions

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate file.linked-folder` reports:

```text
── File in the folder of shared actions ── file.linked-folder/settings.json:4  file.linked-folder
".linked/how.md" is in .linked/, where spore puts the files of shared actions.

  4 │   "nodes": {"step": {"action": "step", "instructions": ".linked/how.md"}}
    │                                                        ^^^^^^^^^^^^^^^^

To fix: move the file to another folder.
```

The fix changes:

```text
file.linked-folder/how.md:
  1 │+Measure it.
file.linked-folder/settings.json:
  4 │-  "nodes": {"step": {"action": "step", "instructions": ".linked/how.md"}}
  4 │+  "nodes": {"step": {"action": "step", "instructions": "how.md"}}
```

The example folder is [`catalogue/examples/file.linked-folder`](../../crates/runspore-build/catalogue/examples/file.linked-folder).
