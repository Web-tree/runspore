# `use.other-key`: Key beside "use"

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate use.other-key` reports:

```text
── Key beside "use" ────────────────── use.other-key/settings.json:3  use.other-key
"effect" is not read beside "use".

  3 │   "actions": {"lint": {"use": "lint", "effect": "pure"}},
    │                                       ^^^^^^^^

To fix: remove it; a shared action says itself what it does. Only "retry" and "priority" may stand there.
```

The fix changes:

```text
use.other-key/settings.json:
  3 │-  "actions": {"lint": {"use": "lint", "effect": "pure"}},
  3 │+  "actions": {"lint": {"use": "lint"}},
```

The example folder is [`catalogue/examples/use.other-key`](../../crates/runspore-build/catalogue/examples/use.other-key).
