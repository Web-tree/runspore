# `manifest.no-such-export`: Nothing to export

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate manifest.no-such-export` reports:

```text
── Nothing to export ────────────────── manifest.no-such-export/spore.toml:8  manifest.no-such-export
"resize" is exported, and there is no file actions/resize/action.json.

  8 │ actions = ["resize"]
    │            ^^^^^^^^

To fix: create it, or take the name out of the list.
```

The fix changes:

```text
manifest.no-such-export/spore.toml:
  6 │-
  7 │-[exports]
  8 │-actions = ["resize"]
```

The example folder is [`catalogue/examples/manifest.no-such-export`](../../crates/runspore-build/catalogue/examples/manifest.no-such-export).
