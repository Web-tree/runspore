# `manifest.dependency-twice`: Dependency given twice

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate manifest.dependency-twice` reports:

```text
── Dependency given twice ── manifest.dependency-twice/spore.toml:7  manifest.dependency-twice
"@acme/text" is in [dependencies] as well.

  7 │ "@acme/text" = "1.3"
    │ ^^^^^^^^^^^^

To fix: remove it here; the workflows you do not export can use [dependencies] too.
```

The fix changes:

```text
manifest.dependency-twice/spore.toml:
  5 │-
  6 │-[dev-dependencies]
  7 │-"@acme/text" = "1.3"
```

The example folder is [`catalogue/examples/manifest.dependency-twice`](../../crates/runspore-build/catalogue/examples/manifest.dependency-twice).
