# `manifest.not-toml`: Not TOML

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate manifest.not-toml` reports:

```text
── Not TOML ────────────────── manifest.not-toml/spore.toml:3  manifest.not-toml
spore.toml stops being TOML here: unclosed table, expected `]`.

  3 │ [spore
    │       ^

To fix: correct the TOML at this spot; a missing quote or bracket is the usual cause.
```

The fix changes:

```text
manifest.not-toml/spore.toml:
  3 │-[spore
  3 │+[spore]
```

The example folder is [`catalogue/examples/manifest.not-toml`](../../crates/runspore-build/catalogue/examples/manifest.not-toml).
