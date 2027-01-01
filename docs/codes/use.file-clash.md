# `use.file-clash`: Two files at one place

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate use.file-clash` reports:

```text
── Two files at one place ── use.file-clash/settings.json:4  use.file-clash
The instructions "notes.md" have the path of a file of the shared action "lint".

  4 │   "nodes": {"lint": {"action": "lint", "instructions": "notes.md"}}
    │                                                        ^^^^^^^^^^

To fix: rename the instructions file; a step finds both in one folder.
```

The fix changes:

```text
use.file-clash/settings.json:
  4 │-  "nodes": {"lint": {"action": "lint", "instructions": "notes.md"}}
  4 │+  "nodes": {"lint": {"action": "lint", "instructions": "steps.md"}}
use.file-clash/steps.md:
  1 │+Lint it.
```

The example folder is [`catalogue/examples/use.file-clash`](../../crates/runspore-build/catalogue/examples/use.file-clash).
