# `manifest.typo-key`: Unknown key

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate manifest.typo-key` reports:

```text
── Unknown key ────────────────── manifest.typo-key/spore.toml:6  manifest.typo-key
There is no key "licence" in this table.

  6 │ licence = "MIT"
    │ ^^^^^^^

To fix: rename it to "license".
```

The fix changes:

```text
manifest.typo-key/spore.toml:
  6 │-licence = "MIT"
  6 │+license = "MIT"
```

The example folder is [`catalogue/examples/manifest.typo-key`](../../crates/runspore-build/catalogue/examples/manifest.typo-key).
