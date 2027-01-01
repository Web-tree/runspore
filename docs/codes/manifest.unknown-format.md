# `manifest.unknown-format`: Unknown format

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate manifest.unknown-format` reports:

```text
── Unknown format ────────────────── manifest.unknown-format/spore.toml:1  manifest.unknown-format
spore.toml is written in format "runspore.spore/9", which this spore does not know.

  1 │ format = "runspore.spore/9"
    │          ^^^^^^^^^^^^^^^^^^

To fix: change it to "runspore.spore/0.1", or use a newer spore.
```

The fix changes:

```text
manifest.unknown-format/spore.toml:
  1 │-format = "runspore.spore/9"
  1 │+format = "runspore.spore/0.1"
```

The example folder is [`catalogue/examples/manifest.unknown-format`](../../crates/runspore-build/catalogue/examples/manifest.unknown-format).
