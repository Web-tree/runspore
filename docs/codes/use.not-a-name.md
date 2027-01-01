# `use.not-a-name`: Shared action without a name

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate use.not-a-name` reports:

```text
── Shared action without a name ── use.not-a-name/settings.json:3  use.not-a-name
1 is not the name of a shared action.

  3 │   "actions": {"lint": {"use": 1}},
    │                               ^

To fix: write the name of a folder in actions/ of this spore, such as "use": "lint".
```

The fix changes:

```text
use.not-a-name/settings.json:
  3 │-  "actions": {"lint": {"use": 1}},
  3 │+  "actions": {"lint": {"use": "lint"}},
```

The example folder is [`catalogue/examples/use.not-a-name`](../../crates/runspore-build/catalogue/examples/use.not-a-name).
