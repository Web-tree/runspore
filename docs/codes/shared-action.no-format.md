# `shared-action.no-format`: No format

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate shared-action.no-format` reports:

```text
── No format ────────────────── shared-action.no-format/action.json:1  shared-action.no-format
action.json does not say which action format it is written in.

  1 │ {
    │ ^

To fix: add   "format": "runspore.action/0.1"
```

The fix changes:

```text
shared-action.no-format/action.json:
  3 │-  "binding": {"kind": "command", "argv": ["make", "lint"]}
  3 │+  "binding": {"kind": "command", "argv": ["make", "lint"]},
  4 │+  "format": "runspore.action/0.1"
```

The example folder is [`catalogue/examples/shared-action.no-format`](../../crates/runspore-build/catalogue/examples/shared-action.no-format).
