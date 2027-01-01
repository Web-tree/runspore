# `manifest.no-format`: No format

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate manifest.no-format` reports:

```text
── No format ────────────────── manifest.no-format/spore.toml:1  manifest.no-format
spore.toml does not say which manifest format it is written in.

  1 │ [spore]
    │ ^^^^^^^

To fix: add this line at the top:   format = "runspore.spore/0.1"
Why: the format says how spore reads the rest of the file.
```

The fix changes:

```text
manifest.no-format/spore.toml:
  1 │+format = "runspore.spore/0.1"
```

The example folder is [`catalogue/examples/manifest.no-format`](../../crates/runspore-build/catalogue/examples/manifest.no-format).
