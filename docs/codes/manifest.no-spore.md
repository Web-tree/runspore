# `manifest.no-spore`: Exports without a spore

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate manifest.no-spore` reports:

```text
── Exports without a spore ── manifest.no-spore/spore.toml:3  manifest.no-spore
spore.toml exports something, and does not say what spore it is part of.

  3 │ [exports]
    │  ^^^^^^^

To fix: add a [spore] table with a name.
```

The fix changes:

```text
manifest.no-spore/spore.toml:
  3 │+[spore]
  4 │+name = "@acme/images"
  5 │+version = "1.4.0"
  6 │+
```

The example folder is [`catalogue/examples/manifest.no-spore`](../../crates/runspore-build/catalogue/examples/manifest.no-spore).
