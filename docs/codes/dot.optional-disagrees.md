# `dot.optional-disagrees`: Arrows from one branch that disagree on optional

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate dot.optional-disagrees` reports:

```text
── Arrows from one branch that disagree on optional ── dot.optional-disagrees/workflow.dot:11  dot.optional-disagrees
The arrows from branch "test" into step "done" do not agree: some have optional=true, and some, like test -> done [on="warn"];, do not.

 11 │   test -> done [on="warn"];
    │   ^^^^^^^^^^^^

To fix: mark all of them optional, or none; optional is about the branch, not one of its arrows.
```

The fix changes:

```text
dot.optional-disagrees/workflow.dot:
 11 │-  test -> done [on="warn"];
 11 │+  test -> done [on="warn", optional=true];
```

The example folder is [`catalogue/examples/dot.optional-disagrees`](../../crates/runspore-build/catalogue/examples/dot.optional-disagrees).
