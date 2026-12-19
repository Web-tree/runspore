# SWL subworkflows fixtures

Copied unchanged from
[spore-workflow-language](https://github.com/Web-tree/spore-workflow-language)
`fixtures/definition/subworkflows-s*.json` at commit `e24ddf0`. `tests/endings.rs`
rewrites each fixture's child workflow, `workflows.review`, into a Runspore folder and
checks that `spore validate` gives the fixture's verdict. S1 needs a profile
declaration, which Runspore does not have, so its child builds.
