# `manifest.bad-requirement`: Not a version requirement

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate manifest.bad-requirement` reports:

```text
── Not a version requirement ── manifest.bad-requirement/spore.toml:4  manifest.bad-requirement
"latest" does not say which versions to take.

  4 │ "@acme/text" = "latest"
    │                ^^^^^^^^

To fix: write one as Cargo does, such as "1.2", "=1.2.3" or ">=1, <3".
```

The fix changes:

```text
manifest.bad-requirement/spore.toml:
  4 │-"@acme/text" = "latest"
  4 │+"@acme/text" = "1.2"
```

The example folder is [`catalogue/examples/manifest.bad-requirement`](../../crates/runspore-build/catalogue/examples/manifest.bad-requirement).
