# `manifest.no-name`: No name

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate manifest.no-name` reports:

```text
── No name ────────────────── manifest.no-name/spore.toml:3  manifest.no-name
spore.toml has a [spore] table that gives no name.

  3 │ [spore]
    │  ^^^^^

To fix: add a name, such as   name = "@acme/images"
```

The fix changes:

```text
manifest.no-name/spore.toml:
  4 │+name = "@acme/images"
```

The example folder is [`catalogue/examples/manifest.no-name`](../../crates/runspore-build/catalogue/examples/manifest.no-name).
