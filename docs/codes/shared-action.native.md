# `shared-action.native`: Native function in a shared action

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate shared-action.native` reports:

```text
── Native function in a shared action ── shared-action.native/action.json:4  shared-action.native
An action of kind "native" cannot be shared.

  4 │   "binding": {"kind": "native", "function": "lint"}
    │                       ^^^^^^^^

To fix: bind it to a command, a component or a workflow.
```

The fix changes:

```text
shared-action.native/action.json:
  4 │-  "binding": {"kind": "native", "function": "lint"}
  4 │+  "binding": {"kind": "command", "argv": ["make", "lint"]}
```

The example folder is [`catalogue/examples/shared-action.native`](../../crates/runspore-build/catalogue/examples/shared-action.native).
