# `manifest.no-such-spore`: No spore at this path

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate manifest.no-such-spore` reports:

```text
── No spore at this path ── manifest.no-such-spore/spore.toml:4  manifest.no-such-spore
"spores/txt" is not a folder with a spore.toml in it.

  4 │ text = { path = "spores/txt" }
    │                 ^^^^^^^^^^^^

To fix: correct the path; it is read from the folder this file is in.
```

The fix changes:

```text
manifest.no-such-spore/spore.toml:
  4 │-text = { path = "spores/txt" }
  4 │+text = { path = "spores/text" }
```

The example folder is [`catalogue/examples/manifest.no-such-spore`](../../crates/runspore-build/catalogue/examples/manifest.no-such-spore).
