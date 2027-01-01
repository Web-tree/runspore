# `use.missing-spore`: Spore that is not here

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate use.missing-spore` reports:

```text
── Spore that is not here ── use.missing-spore/settings.json:3  use.missing-spore
"@acme/checks/lint" is an action of a spore that is not installed.

  3 │   "actions": {"lint": {"use": "@acme/checks/lint"}},
    │                               ^^^^^^^^^^^^^^^^^^^

To fix: run   spore install   or give the dependency the path of a folder that holds its spore.toml.
```

The fix changes:

```text
use.missing-spore/checks/actions/lint/action.json:
  1 │+{
  2 │+  "format": "runspore.action/0.1",
  3 │+  "signature": {"effect": "idempotent"},
  4 │+  "binding": {"kind": "command", "argv": ["make", "lint"]}
  5 │+}
use.missing-spore/checks/spore.toml:
  1 │+format = "runspore.spore/0.1"
  2 │+
  3 │+[spore]
  4 │+name = "@acme/checks"
  5 │+
  6 │+[exports]
  7 │+actions = ["lint"]
use.missing-spore/spore.toml:
  4 │-"@acme/checks" = "1.2"
  4 │+"@acme/checks" = { path = "checks" }
```

The example folder is [`catalogue/examples/use.missing-spore`](../../crates/runspore-build/catalogue/examples/use.missing-spore).
