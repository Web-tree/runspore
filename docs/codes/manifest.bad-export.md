# `manifest.bad-export`: Export name not allowed

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate manifest.bad-export` reports:

```text
── Export name not allowed ── manifest.bad-export/spore.toml:8  manifest.bad-export
"Thumb_nails" cannot be the name of an export.

  8 │ workflows = ["Thumb_nails"]
    │              ^^^^^^^^^^^^^

To fix: use lower-case letters, digits and inner hyphens, at most 64 of them, and rename the folder to match.
```

The fix changes:

```text
manifest.bad-export/spore.toml:
  8 │-workflows = ["Thumb_nails"]
  8 │+workflows = ["thumbnails"]
manifest.bad-export/workflows/thumbnails/settings.json:
  1 │+{"format": "runspore.workflow/0.2"}
manifest.bad-export/workflows/thumbnails/workflow.dot:
  1 │+digraph thumbnails {
  2 │+  dialect="runspore/0.2"; start=done;
  3 │+  done [kind=complete];
  4 │+}
```

The example folder is [`catalogue/examples/manifest.bad-export`](../../crates/runspore-build/catalogue/examples/manifest.bad-export).
