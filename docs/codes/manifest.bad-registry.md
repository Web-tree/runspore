# `manifest.bad-registry`: Not a registry address

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate manifest.bad-registry` reports:

```text
── Not a registry address ── manifest.bad-registry/spore.toml:4  manifest.bad-registry
"acme/spores" is not the address of a registry.

  4 │ team = "acme/spores"
    │        ^^^^^^^^^^^^^

To fix: write the https address of its Git repository, such as "https://github.com/acme/spores.git".
```

The fix changes:

```text
manifest.bad-registry/spore.toml:
  4 │-team = "acme/spores"
  4 │+team = "https://github.com/acme/spores.git"
```

The example folder is [`catalogue/examples/manifest.bad-registry`](../../crates/runspore-build/catalogue/examples/manifest.bad-registry).
