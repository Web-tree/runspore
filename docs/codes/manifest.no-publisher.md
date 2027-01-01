# `manifest.no-publisher`: Dependency without a publisher

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate manifest.no-publisher` reports:

```text
── Dependency without a publisher ── manifest.no-publisher/spore.toml:4  manifest.no-publisher
"text" names a spore from a registry without its publisher.

  4 │ text = "1.2"
    │ ^^^^

To fix: write the whole name, such as "@acme/text", or keep the short name and add   spore = "@acme/text"
```

The fix changes:

```text
manifest.no-publisher/spore.toml:
  4 │-text = "1.2"
  4 │+"@acme/text" = "1.2"
```

The example folder is [`catalogue/examples/manifest.no-publisher`](../../crates/runspore-build/catalogue/examples/manifest.no-publisher).
