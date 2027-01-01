# `manifest.unknown-key`: Unknown key

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate manifest.unknown-key` reports:

```text
── Unknown key ────────────────── manifest.unknown-key/spore.toml:6  manifest.unknown-key
There is no key "homepage" in this table.

  6 │ homepage = "https://example.com"
    │ ^^^^^^^^

To fix: remove it; the keys allowed here are "name" | "version" | "description" | "license" | "repository" | "keywords".
```

The fix changes:

```text
manifest.unknown-key/spore.toml:
  6 │-homepage = "https://example.com"
```

The example folder is [`catalogue/examples/manifest.unknown-key`](../../crates/runspore-build/catalogue/examples/manifest.unknown-key).
