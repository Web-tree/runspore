# `use.missing-spore`: Spore that is not here

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate use.missing-spore` reports:

```text
── Spore that is not here ── use.missing-spore/settings.json:3  use.missing-spore
"@acme/checks/lint" is an action of another spore, and that spore is not here.

  3 │   "actions": {"lint": {"use": "@acme/checks/lint"}},
    │                               ^^^^^^^^^^^^^^^^^^^

To fix: copy the action into actions/ of this spore, and name it without a "/".
```

The fix changes:

```text
use.missing-spore/settings.json:
  3 │-  "actions": {"lint": {"use": "@acme/checks/lint"}},
  3 │+  "actions": {"lint": {"use": "lint"}},
```

The example folder is [`catalogue/examples/use.missing-spore`](../../crates/runspore-build/catalogue/examples/use.missing-spore).
