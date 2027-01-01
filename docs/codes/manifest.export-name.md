# `manifest.export-name`: Folder and graph have different names

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate manifest.export-name` reports:

```text
── Folder and graph have different names ── manifest.export-name/spore.toml:8  manifest.export-name
"thumbnails" is exported, and the graph in its workflow.dot is named "thumbs".

  8 │ workflows = ["thumbnails"]
    │              ^^^^^^^^^^^^

To fix: give the graph the name of its folder.
Why: others name the workflow by what is exported, and its runs are listed by the name of its graph.
```

The fix changes:

```text
manifest.export-name/workflows/thumbnails/workflow.dot:
  1 │-digraph thumbs {
  1 │+digraph thumbnails {
```

The example folder is [`catalogue/examples/manifest.export-name`](../../crates/runspore-build/catalogue/examples/manifest.export-name).
