# SWL subworkflows fixtures

Copied unchanged from
[spore-workflow-language](https://github.com/Web-tree/spore-workflow-language)
`fixtures/definition/subworkflows-*.json` at commit `e24ddf0`.

- `subworkflows-s*`: `tests/endings.rs` rewrites each fixture's child workflow,
  `workflows.review`, into a Runspore folder and checks that `spore validate` gives
  the fixture's verdict. S1 needs a profile declaration, which Runspore does not have,
  so its child builds.
- `subworkflows-w*`, `subworkflows-valid-*` and
  `subworkflows-route-incomplete-child-ending`: `tests/workflow_actions.rs` rewrites
  each fixture's whole closure into a root folder with one folder per entry of
  `workflows` under its `workflows/`, and checks the verdict: the build's code for each
  rule W1–W6, or a build. Every rule has a Runspore counterpart.
