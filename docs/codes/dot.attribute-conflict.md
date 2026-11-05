# `dot.attribute-conflict`: Two values for one attribute

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate dot.attribute-conflict` reports:

```text
── Two values for one attribute ── dot.attribute-conflict/workflow.dot:10  dot.attribute-conflict
Step "done" has need="all" here, and need="any" on line 6.

 10 │   done  [need="all"];
    │               ^^^^^

To fix: keep one.
```

The fix changes:

```text
dot.attribute-conflict/workflow.dot:
 10 │-  done  [need="all"];
```

The example folder is [`catalogue/examples/dot.attribute-conflict`](../../crates/runspore-build/catalogue/examples/dot.attribute-conflict).
