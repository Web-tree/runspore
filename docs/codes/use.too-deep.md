# `use.too-deep`: Shared action too deep for its place

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate use.too-deep` reports:

```text
── Shared action too deep for its place ── use.too-deep/settings.json:3  use.too-deep
The shared action "measure", or the workflow it runs, nests too deep to be part of this one.

  3 │   "actions": {"step": {"use": "measure"}},
    │                               ^^^^^^^^^

To fix: make what nests in it flatter, most likely a schema or a mapping; inside another workflow it has fewer levels than by itself.
```

The fix changes:

```text
use.too-deep/actions/measure/ok.json:
  1 │-{"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "integer"}}}}}}}}}}}}}}}}}}}}}}}}}}}
  1 │+{"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "object", "properties": {"a": {"type": "integer"}}}}}}}
```

The example folder is [`catalogue/examples/use.too-deep`](../../crates/runspore-build/catalogue/examples/use.too-deep).
