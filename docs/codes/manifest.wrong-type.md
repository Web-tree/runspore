# `manifest.wrong-type`: Wrong type

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate manifest.wrong-type` reports:

```text
── Wrong type ────────────────── manifest.wrong-type/spore.toml:5  manifest.wrong-type
1 must be a string.

  5 │ version = 1
    │           ^

To fix: write a string here.
```

The fix changes:

```text
manifest.wrong-type/spore.toml:
  5 │-version = 1
  5 │+version = "1.4.0"
```

The example folder is [`catalogue/examples/manifest.wrong-type`](../../crates/runspore-build/catalogue/examples/manifest.wrong-type).
