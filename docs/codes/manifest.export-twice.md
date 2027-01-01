# `manifest.export-twice`: Exported twice

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate manifest.export-twice` reports:

```text
── Exported twice ────────────────── manifest.export-twice/spore.toml:8  manifest.export-twice
"thumbnails" is in this list twice.

  8 │ workflows = ["thumbnails", "thumbnails"]
    │                            ^^^^^^^^^^^^

To fix: remove one of them.
```

The fix changes:

```text
manifest.export-twice/spore.toml:
  8 │-workflows = ["thumbnails", "thumbnails"]
  8 │+workflows = ["thumbnails"]
```

The example folder is [`catalogue/examples/manifest.export-twice`](../../crates/runspore-build/catalogue/examples/manifest.export-twice).
