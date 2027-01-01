# `manifest.bad-version`: Not a version

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate manifest.bad-version` reports:

```text
── Not a version ────────────────── manifest.bad-version/spore.toml:5  manifest.bad-version
"1.4" is not a version.

  5 │ version = "1.4"
    │           ^^^^^

To fix: write three numbers, such as "1.4.0".
Why: a version follows SemVer, so that an update that could break someone is told from one that cannot.
```

The fix changes:

```text
manifest.bad-version/spore.toml:
  5 │-version = "1.4"
  5 │+version = "1.4.0"
```

The example folder is [`catalogue/examples/manifest.bad-version`](../../crates/runspore-build/catalogue/examples/manifest.bad-version).
