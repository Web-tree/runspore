# `shared-action.unknown-format`: Unknown format

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate shared-action.unknown-format` reports:

```text
── Unknown format ────────────────── shared-action.unknown-format/action.json:2  shared-action.unknown-format
action.json is written in format "runspore.action/9", which this spore does not know.

  2 │   "format": "runspore.action/9",
    │             ^^^^^^^^^^^^^^^^^^^

To fix: change it to "runspore.action/0.1", or use a newer spore.
```

The fix changes:

```text
shared-action.unknown-format/action.json:
  2 │-  "format": "runspore.action/9",
  2 │+  "format": "runspore.action/0.1",
```

The example folder is [`catalogue/examples/shared-action.unknown-format`](../../crates/runspore-build/catalogue/examples/shared-action.unknown-format).
