# `workflow.bad-outcome`: Workflow outcome that is not an outcome name

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate workflow.bad-outcome` reports:

```text
── Workflow outcome that is not an outcome name ── workflow.bad-outcome/settings.json:3  workflow.bad-outcome
Outcome "Withdrawn" of workflow "review" is not an outcome name; an outcome has lowercase letters, digits and "-", and starts with a letter or digit.

  3 │   "outcomes": ["approved", "Withdrawn"],
    │                            ^^^^^^^^^^^

To fix: rename it with those characters only.
```

The fix changes:

```text
workflow.bad-outcome/settings.json:
  3 │-  "outcomes": ["approved", "Withdrawn"],
  3 │+  "outcomes": ["approved", "withdrawn"],
```

The example folder is [`catalogue/examples/workflow.bad-outcome`](../../crates/runspore-build/catalogue/examples/workflow.bad-outcome).
