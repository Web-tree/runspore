# `manifest.no-source`: Dependency from nowhere

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate manifest.no-source` reports:

```text
── Dependency from nowhere ── manifest.no-source/spore.toml:4  manifest.no-source
"@acme/text" gives neither a version nor a path.

  4 │ "@acme/text" = { }
    │ ^^^^^^^^^^^^

To fix: add   version = "1.2"   for a published spore, or   path = "…"   for one in this repository.
```

The fix changes:

```text
manifest.no-source/spore.toml:
  4 │-"@acme/text" = { }
  4 │+"@acme/text" = { version = "1.2" }
```

The example folder is [`catalogue/examples/manifest.no-source`](../../crates/runspore-build/catalogue/examples/manifest.no-source).
