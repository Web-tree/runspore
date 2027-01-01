# `use.unknown-dependency`: Unknown dependency

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate use.unknown-dependency` reports:

```text
── Unknown dependency ────────────────── use.unknown-dependency/settings.json:3  use.unknown-dependency
"check/lint" is an action of "check", which is not a dependency of this spore.

  3 │   "actions": {"lint": {"use": "check/lint"}},
    │                               ^^^^^^^^^^^^

To fix: add it to [dependencies] of spore.toml, or correct the name before the last "/". One in [dev-dependencies] serves only what is not exported.
Why: each spore names what it needs itself, so that it works the same wherever it is used.
```

The fix changes:

```text
use.unknown-dependency/settings.json:
  3 │-  "actions": {"lint": {"use": "check/lint"}},
  3 │+  "actions": {"lint": {"use": "checks/lint"}},
```

The example folder is [`catalogue/examples/use.unknown-dependency`](../../crates/runspore-build/catalogue/examples/use.unknown-dependency).
