# `manifest.unknown-registry`: Unknown registry

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate manifest.unknown-registry` reports:

```text
── Unknown registry ────────────────── manifest.unknown-registry/spore.toml:4  manifest.unknown-registry
"team" is not in [registries].

  4 │ "@acme/text" = { version = "1.2", registry = "team" }
    │                                              ^^^^^^

To fix: add it there with its address, or correct the name.
Why: spore never looks for a spore in a registry you did not name.
```

The fix changes:

```text
manifest.unknown-registry/spore.toml:
  5 │+
  6 │+[registries]
  7 │+team = "https://github.com/acme/spores.git"
```

The example folder is [`catalogue/examples/manifest.unknown-registry`](../../crates/runspore-build/catalogue/examples/manifest.unknown-registry).
