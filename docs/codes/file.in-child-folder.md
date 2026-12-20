# `file.in-child-folder`: File of the root inside a child workflow's folder

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate file.in-child-folder` reports:

```text
── File of the root inside a child workflow's folder ── file.in-child-folder/settings.json:5  file.in-child-folder
"workflows/review/check.sh" is inside the folder of child workflow "review", which belongs to that child.

  5 │       "assets": ["workflows/review/check.sh"] },
    │                  ^^^^^^^^^^^^^^^^^^^^^^^^^^^

To fix: move the file out of workflows/ and name it there.
Why: a child's folder holds the child's own files, and a run of the child takes its step files from there; a file of the root in it would be taken for the child's.
```

The fix changes:

```text
file.in-child-folder/workflows/review/check.sh: removed
file.in-child-folder/assets/check.sh:
  1 │+#!/bin/sh
  2 │+make check
file.in-child-folder/settings.json:
  4 │-    "build": { "kind": "command", "argv": ["./workflows/review/check.sh"], "effect": "idempotent",
  5 │-      "assets": ["workflows/review/check.sh"] },
  4 │+    "build": { "kind": "command", "argv": ["./assets/check.sh"], "effect": "idempotent",
  5 │+      "assets": ["assets/check.sh"] },
```

The example folder is [`catalogue/examples/file.in-child-folder`](../../crates/runspore-build/catalogue/examples/file.in-child-folder).
