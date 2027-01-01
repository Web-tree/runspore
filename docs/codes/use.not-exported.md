# `use.not-exported`: Action that is not exported

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate use.not-exported` reports:

```text
── Action that is not exported ── use.not-exported/settings.json:3  use.not-exported
The spore that "checks/lint" names does not export that action.

  3 │   "actions": {"lint": {"use": "checks/lint"}},
    │                               ^^^^^^^^^^^^^

To fix: use an action it exports, or add this one to "actions" under [exports] of its spore.toml.
```

The fix changes:

```text
use.not-exported/checks/spore.toml:
  5 │+
  6 │+[exports]
  7 │+actions = ["lint"]
```

The example folder is [`catalogue/examples/use.not-exported`](../../crates/runspore-build/catalogue/examples/use.not-exported).
