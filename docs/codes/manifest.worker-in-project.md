# `manifest.worker-in-project`: Worker settings in the wrong file

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate manifest.worker-in-project` reports:

```text
── Worker settings in the wrong file ── manifest.worker-in-project/.spore/spore.toml:3  manifest.worker-in-project
"worker" is not read from a project folder's .spore/spore.toml.

  3 │ [worker]
    │  ^^^^^^

To fix: move these settings to "worker" in .spore/settings.json.
```

The fix changes:

```text
manifest.worker-in-project/.spore/settings.json:
  1 │+{"worker": {"slots": 2}}
manifest.worker-in-project/.spore/spore.toml:
  2 │-
  3 │-[worker]
  4 │-slots = 2
```

The example folder is [`catalogue/examples/manifest.worker-in-project`](../../crates/runspore-build/catalogue/examples/manifest.worker-in-project).
