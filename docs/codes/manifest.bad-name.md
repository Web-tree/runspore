# `manifest.bad-name`: Name not allowed

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate manifest.bad-name` reports:

```text
── Name not allowed ────────────────── manifest.bad-name/spore.toml:4  manifest.bad-name
"Acme/Images" is not a spore name.

  4 │ name = "Acme/Images"
    │        ^^^^^^^^^^^^^

To fix: write it as "@publisher/name", or "name" for a spore you do not publish; each part is lower-case letters, digits and inner hyphens, at most 39 of them.
```

The fix changes:

```text
manifest.bad-name/spore.toml:
  4 │-name = "Acme/Images"
  4 │+name = "@acme/images"
```

The example folder is [`catalogue/examples/manifest.bad-name`](../../crates/runspore-build/catalogue/examples/manifest.bad-name).
