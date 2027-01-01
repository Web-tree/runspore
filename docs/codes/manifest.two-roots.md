# `manifest.two-roots`: Two places for a spore

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate manifest.two-roots` reports:

```text
── Two places for a spore ── manifest.two-roots/spore.toml:1  manifest.two-roots
This folder holds both spore.toml and a .spore folder.

  1 │ format = "runspore.spore/0.1"
    │ ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^

To fix: keep spore.toml when the repository is only a spore, and move what .spore holds beside it; else move spore.toml into .spore.
```

The fix changes:

```text
manifest.two-roots/.spore: removed
```

The example folder is [`catalogue/examples/manifest.two-roots`](../../crates/runspore-build/catalogue/examples/manifest.two-roots).
