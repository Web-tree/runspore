# `dot.bad-attribute-value`: Attribute with a value it does not take

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate dot.bad-attribute-value` reports:

```text
── Attribute with a value it does not take ── dot.bad-attribute-value/workflow.dot:6  dot.bad-attribute-value
Attribute need="some" in workflow.dot has a value need does not take; it takes "all", "any" or a number.

  6 │   done  [kind="complete", need="some"];
    │                                ^^^^^^

To fix: write one of "all", "any" or a number.
```

The fix changes:

```text
dot.bad-attribute-value/workflow.dot:
  6 │-  done  [kind="complete", need="some"];
  6 │+  done  [kind="complete", need="all"];
```

The example folder is [`catalogue/examples/dot.bad-attribute-value`](../../crates/runspore-build/catalogue/examples/dot.bad-attribute-value).
