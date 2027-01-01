# `manifest.bad-dependency`: Dependency name not allowed

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate manifest.bad-dependency` reports:

```text
── Dependency name not allowed ── manifest.bad-dependency/spore.toml:4  manifest.bad-dependency
"Text Tools" cannot name a dependency.

  4 │ "Text Tools" = { spore = "@acme/text", version = "1.2" }
    │ ^^^^^^^^^^^^

To fix: use the spore's own name, such as "@acme/text", or an alias of lower-case letters, digits and hyphens.
```

The fix changes:

```text
manifest.bad-dependency/spore.toml:
  4 │-"Text Tools" = { spore = "@acme/text", version = "1.2" }
  4 │+text-tools = { spore = "@acme/text", version = "1.2" }
```

The example folder is [`catalogue/examples/manifest.bad-dependency`](../../crates/runspore-build/catalogue/examples/manifest.bad-dependency).
