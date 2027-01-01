# `use.no-spore-root`: Workflow outside a spore

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate use.no-spore-root` reports:

```text
── Workflow outside a spore ── use.no-spore-root/settings.json:3  use.no-spore-root
"lint" names a shared action, and this workflow is in no spore.

  3 │   "actions": {"lint": {"use": "lint"}},
    │                               ^^^^^^

To fix: put a spore.toml in the folder that holds actions/, or write the action out here.
Why: a shared action is looked up in actions/ of the spore the workflow is in.
```

The fix changes:

```text
use.no-spore-root/spore.toml:
  1 │+format = "runspore.spore/0.1"
```

The example folder is [`catalogue/examples/use.no-spore-root`](../../crates/runspore-build/catalogue/examples/use.no-spore-root).
