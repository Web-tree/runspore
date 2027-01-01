# Validation codes

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

Every problem and warning `spore validate` can report, with its help page. `spore explain <code>` prints the same page. The [validation guide](../validation.md) walks through one workflow, broken and fixed.

| Code | Severity | Title |
| --- | --- | --- |
| [`action.bad-name`](action.bad-name.md) | problem | Action name with other characters |
| [`action.bad-outcome`](action.bad-outcome.md) | problem | Not an outcome name |
| [`action.component-unsupported`](action.component-unsupported.md) | problem | Component program |
| [`action.effect-weaker-than-child`](action.effect-weaker-than-child.md) | problem | Workflow action that is not unsafe, running an unsafe action |
| [`action.lease-too-long`](action.lease-too-long.md) | problem | Lease not shorter than the deadline |
| [`action.no-effect`](action.no-effect.md) | problem | Missing "effect" |
| [`action.no-kind`](action.no-kind.md) | problem | Missing "kind" |
| [`action.no-outcomes`](action.no-outcomes.md) | problem | Empty "outcomes" |
| [`action.no-result-channel`](action.no-result-channel.md) | problem | No result channel this spore offers |
| [`action.repeated-outcome`](action.repeated-outcome.md) | problem | Outcome listed twice |
| [`action.reserved-outcome`](action.reserved-outcome.md) | problem | Outcome spore keeps for itself |
| [`action.step-field`](action.step-field.md) | problem | Step key on an action |
| [`action.unknown-effect`](action.unknown-effect.md) | problem | Unknown effect |
| [`action.unknown-function`](action.unknown-function.md) | problem | Unknown native function |
| [`action.unknown-kind`](action.unknown-kind.md) | problem | Unknown kind of action |
| [`action.unknown-workflow`](action.unknown-workflow.md) | problem | Workflow action naming no child workflow |
| [`action.unsupported-effect`](action.unsupported-effect.md) | problem | Effect this spore cannot run |
| [`action.workflow-member`](action.workflow-member.md) | problem | Key a workflow action takes from its child |
| [`action.workflow-without-kind`](action.workflow-without-kind.md) | problem | Child workflow on an action of another kind |
| [`command.argv-spaces`](command.argv-spaces.md) | warning | Program name with spaces |
| [`command.bad-exit-code`](command.bad-exit-code.md) | problem | Not an exit code |
| [`command.cwd-not-pointer`](command.cwd-not-pointer.md) | problem | Working folder from input not a JSON Pointer |
| [`command.exit-outcome`](command.exit-outcome.md) | problem | Exit code for an outcome the action does not list |
| [`command.no-argv`](command.no-argv.md) | problem | Missing "argv" |
| [`command.program-not-found`](command.program-not-found.md) | warning | Program not found |
| [`command.result-exit-zero`](command.result-exit-zero.md) | problem | Outcome for exit code 0 in result mode |
| [`command.result-not-json`](command.result-not-json.md) | problem | "result" without JSON output |
| [`component.grant-unsupported`](component.grant-unsupported.md) | problem | Grant spore does not offer |
| [`component.import-unsupported`](component.import-unsupported.md) | problem | Runner imports what spore does not offer |
| [`component.invalid`](component.invalid.md) | problem | Not a step runner |
| [`component.no-module`](component.no-module.md) | problem | Missing "module" |
| [`dot.after-graph`](dot.after-graph.md) | problem | Text after the graph |
| [`dot.all-optional`](dot.all-optional.md) | problem | Every branch optional |
| [`dot.arrow-crosses-branch`](dot.arrow-crosses-branch.md) | problem | Arrow that crosses a branch |
| [`dot.arrow-from-end`](dot.arrow-from-end.md) | problem | Arrow from an end |
| [`dot.arrow-into-gather`](dot.arrow-into-gather.md) | problem | Arrow into a meeting step from outside its branches |
| [`dot.attribute-conflict`](dot.attribute-conflict.md) | problem | Two values for one attribute |
| [`dot.attribute-typo`](dot.attribute-typo.md) | problem | Unknown attribute |
| [`dot.bad-attribute-value`](dot.bad-attribute-value.md) | problem | Attribute with a value it does not take |
| [`dot.bad-name`](dot.bad-name.md) | problem | Workflow name with other characters |
| [`dot.bad-outcome`](dot.bad-outcome.md) | problem | Not an outcome name |
| [`dot.bad-step-name`](dot.bad-step-name.md) | problem | Step name with other characters |
| [`dot.branches-never-meet`](dot.branches-never-meet.md) | problem | Branches that never meet |
| [`dot.complete-in-branch`](dot.complete-in-branch.md) | problem | Step that completes the run inside a branch |
| [`dot.drop-outside-branch`](dot.drop-outside-branch.md) | problem | Drop step outside a branch |
| [`dot.drop-start`](dot.drop-start.md) | problem | Run that starts at a drop step |
| [`dot.end-can-miss`](dot.end-can-miss.md) | problem | End step that can be left without what it needs |
| [`dot.exhausted-arrow`](dot.exhausted-arrow.md) | problem | Arrow for "exhausted" without a loop limit |
| [`dot.gather-can-miss`](dot.gather-can-miss.md) | problem | Meeting step that can be left without what it needs |
| [`dot.group-dialect`](dot.group-dialect.md) | problem | Group of steps in an older dialect |
| [`dot.group-too-small`](dot.group-too-small.md) | problem | Group with fewer than two steps |
| [`dot.kind-conflict`](dot.kind-conflict.md) | problem | Two kinds for one step |
| [`dot.losers-stop-unsafe`](dot.losers-stop-unsafe.md) | problem | Stopping a branch that must not be interrupted |
| [`dot.misplaced-attribute`](dot.misplaced-attribute.md) | problem | Attribute in the wrong place |
| [`dot.missing-arrow`](dot.missing-arrow.md) | problem | Missing arrow |
| [`dot.missing-child-arrow`](dot.missing-child-arrow.md) | problem | Missing arrow for an ending of a child workflow |
| [`dot.missing-outcome-arrow`](dot.missing-outcome-arrow.md) | problem | Missing arrow |
| [`dot.need-too-high`](dot.need-too-high.md) | problem | need above the branches that arrive |
| [`dot.no-arrows`](dot.no-arrows.md) | problem | Signal step with no arrows |
| [`dot.no-dialect`](dot.no-dialect.md) | problem | No dialect line |
| [`dot.no-exhausted-arrow`](dot.no-exhausted-arrow.md) | problem | No arrow for "exhausted" |
| [`dot.no-name`](dot.no-name.md) | problem | No workflow name |
| [`dot.no-start`](dot.no-start.md) | problem | No first step |
| [`dot.no-steps`](dot.no-steps.md) | problem | No steps |
| [`dot.no-value`](dot.no-value.md) | problem | Attribute with no value |
| [`dot.no-way-out`](dot.no-way-out.md) | problem | No way to an end |
| [`dot.not-a-gather`](dot.not-a-gather.md) | problem | Attribute for a step where branches meet |
| [`dot.number-id`](dot.number-id.md) | problem | Unquoted number |
| [`dot.old-dialect`](dot.old-dialect.md) | problem | Old dialect |
| [`dot.optional-disagrees`](dot.optional-disagrees.md) | problem | Arrows from one branch that disagree on optional |
| [`dot.optional-with-need`](dot.optional-with-need.md) | problem | optional beside a need below all |
| [`dot.outcome-not-complete`](dot.outcome-not-complete.md) | problem | Outcome on a step that is not a complete step |
| [`dot.repeated-arrow`](dot.repeated-arrow.md) | problem | Two arrows for one outcome |
| [`dot.repeated-attribute`](dot.repeated-attribute.md) | problem | Attribute given twice |
| [`dot.shared-signal`](dot.shared-signal.md) | problem | Two branches waiting for one signal |
| [`dot.start-in-branch`](dot.start-in-branch.md) | problem | First step inside a split |
| [`dot.syntax`](dot.syntax.md) | problem | DOT syntax |
| [`dot.too-many-steps`](dot.too-many-steps.md) | problem | Too many steps |
| [`dot.two-splits-one-gather`](dot.two-splits-one-gather.md) | problem | Step where two splits meet |
| [`dot.unclosed`](dot.unclosed.md) | problem | Never closed |
| [`dot.undeclared-outcome`](dot.undeclared-outcome.md) | problem | Arrow for an outcome the action does not have |
| [`dot.unknown-attribute`](dot.unknown-attribute.md) | problem | Unknown attribute |
| [`dot.unknown-child-outcome`](dot.unknown-child-outcome.md) | problem | Arrow for an outcome the child workflow does not end with |
| [`dot.unknown-dialect`](dot.unknown-dialect.md) | problem | Unknown dialect |
| [`dot.unknown-kind`](dot.unknown-kind.md) | problem | Unknown kind |
| [`dot.unknown-start`](dot.unknown-start.md) | problem | Unknown first step |
| [`dot.unmet-arrow`](dot.unmet-arrow.md) | problem | Arrow for unmet that can never be taken |
| [`dot.unreachable`](dot.unreachable.md) | problem | Step that cannot be reached |
| [`dot.unsupported`](dot.unsupported.md) | problem | DOT that spore does not read |
| [`file.absolute`](file.absolute.md) | problem | Absolute path |
| [`file.backslash`](file.backslash.md) | problem | Backslash in a path |
| [`file.fixed-name`](file.fixed-name.md) | problem | Reference to workflow.dot or settings.json |
| [`file.in-child-folder`](file.in-child-folder.md) | problem | File of the root inside a child workflow's folder |
| [`file.linked-folder`](file.linked-folder.md) | problem | File in the folder of shared actions |
| [`file.missing`](file.missing.md) | problem | File not found |
| [`file.not-a-file`](file.not-a-file.md) | problem | Not a file |
| [`file.outside`](file.outside.md) | problem | File outside the folder |
| [`input.marker-no-schemas`](input.marker-no-schemas.md) | problem | Marker on a step with no schemas |
| [`input.marker-shape`](input.marker-shape.md) | problem | Marker written with something else |
| [`input.marker-too-deep`](input.marker-too-deep.md) | problem | Marker copy nested too deep |
| [`manifest.bad-dependency`](manifest.bad-dependency.md) | problem | Dependency name not allowed |
| [`manifest.bad-export`](manifest.bad-export.md) | problem | Export name not allowed |
| [`manifest.bad-name`](manifest.bad-name.md) | problem | Name not allowed |
| [`manifest.bad-registry`](manifest.bad-registry.md) | problem | Not a registry address |
| [`manifest.bad-requirement`](manifest.bad-requirement.md) | problem | Not a version requirement |
| [`manifest.bad-version`](manifest.bad-version.md) | problem | Not a version |
| [`manifest.dependency-twice`](manifest.dependency-twice.md) | problem | Dependency given twice |
| [`manifest.export-name`](manifest.export-name.md) | problem | Folder and graph have different names |
| [`manifest.export-twice`](manifest.export-twice.md) | problem | Exported twice |
| [`manifest.no-format`](manifest.no-format.md) | problem | No format |
| [`manifest.no-name`](manifest.no-name.md) | problem | No name |
| [`manifest.no-publisher`](manifest.no-publisher.md) | problem | Dependency without a publisher |
| [`manifest.no-source`](manifest.no-source.md) | problem | Dependency from nowhere |
| [`manifest.no-spore`](manifest.no-spore.md) | problem | Exports without a spore |
| [`manifest.no-such-export`](manifest.no-such-export.md) | problem | Nothing to export |
| [`manifest.no-such-spore`](manifest.no-such-spore.md) | problem | No spore at this path |
| [`manifest.not-toml`](manifest.not-toml.md) | problem | Not TOML |
| [`manifest.two-roots`](manifest.two-roots.md) | problem | Two places for a spore |
| [`manifest.typo-key`](manifest.typo-key.md) | problem | Unknown key |
| [`manifest.unknown-format`](manifest.unknown-format.md) | problem | Unknown format |
| [`manifest.unknown-key`](manifest.unknown-key.md) | problem | Unknown key |
| [`manifest.unknown-registry`](manifest.unknown-registry.md) | problem | Unknown registry |
| [`manifest.worker-in-project`](manifest.worker-in-project.md) | problem | Worker settings in the wrong file |
| [`manifest.wrong-type`](manifest.wrong-type.md) | problem | Wrong type |
| [`mapping.arrivals-not-gather`](mapping.arrivals-not-gather.md) | problem | arrivals read where no branches meet |
| [`mapping.get-extra-key`](mapping.get-extra-key.md) | problem | "$get" with another key |
| [`mapping.literal-extra-key`](mapping.literal-extra-key.md) | problem | "$literal" with another key |
| [`mapping.missing-path`](mapping.missing-path.md) | problem | "$get" path in "argv" that the step does not give |
| [`mapping.operator-extra-key`](mapping.operator-extra-key.md) | problem | Operator with another key |
| [`mapping.operator-shape`](mapping.operator-shape.md) | problem | Operator with the wrong operands |
| [`mapping.other-branch`](mapping.other-branch.md) | problem | Reading a step of another branch |
| [`mapping.path-not-list`](mapping.path-not-list.md) | problem | "$get" path that is not a list |
| [`mapping.path-root`](mapping.path-root.md) | problem | "$get" path with an unknown start |
| [`mapping.path-step`](mapping.path-step.md) | problem | "$get" path with a wrong step |
| [`mapping.unknown-operator`](mapping.unknown-operator.md) | problem | Unknown "$" key |
| [`node.action-field`](node.action-field.md) | problem | Action key on a step |
| [`node.bad-error-code`](node.bad-error-code.md) | problem | Not an error code |
| [`node.bad-signal`](node.bad-signal.md) | problem | Signal name with other characters |
| [`node.field-not-allowed`](node.field-not-allowed.md) | problem | Key that the step's kind does not take |
| [`node.from-dot`](node.from-dot.md) | problem | Key that comes from workflow.dot |
| [`node.limit-on-exhausted`](node.limit-on-exhausted.md) | problem | Loop limit on "exhausted" |
| [`node.limit-too-high`](node.limit-too-high.md) | problem | Loop limit too high |
| [`node.limit-unknown-outcome`](node.limit-unknown-outcome.md) | problem | Loop limit for an outcome with no arrow |
| [`node.missing-field`](node.missing-field.md) | problem | Step without what its kind needs |
| [`node.params-for-workflow`](node.params-for-workflow.md) | problem | Params for a step that runs a workflow |
| [`node.schema-reserved-outcome`](node.schema-reserved-outcome.md) | problem | Schema for an outcome with no output |
| [`node.schema-unknown-outcome`](node.schema-unknown-outcome.md) | problem | Schema for an outcome the step does not have |
| [`node.signal-schemas-differ`](node.signal-schemas-differ.md) | problem | One signal, two schemas |
| [`node.unknown-action`](node.unknown-action.md) | problem | Unknown action |
| [`on-intervention.external-action`](on-intervention.external-action.md) | problem | onIntervention runs an external action |
| [`on-intervention.unknown-action`](on-intervention.unknown-action.md) | problem | Unknown onIntervention action |
| [`on-intervention.workflow-action`](on-intervention.workflow-action.md) | problem | onIntervention runs a workflow action |
| [`schema.file-not-json`](schema.file-not-json.md) | problem | Schema file that is not JSON |
| [`schema.input-file-not-json`](schema.input-file-not-json.md) | problem | Input schema file that is not JSON |
| [`schema.input-not-object`](schema.input-not-object.md) | problem | Input schema that is not an object |
| [`schema.input-outside-subset`](schema.input-outside-subset.md) | problem | Input schema outside what spore checks |
| [`schema.outside-subset`](schema.outside-subset.md) | problem | Schema outside what spore checks |
| [`settings.empty`](settings.empty.md) | problem | Empty |
| [`settings.format-mismatch`](settings.format-mismatch.md) | problem | Format of another version |
| [`settings.from-dot`](settings.from-dot.md) | problem | Key that comes from workflow.dot |
| [`settings.misplaced-action-key`](settings.misplaced-action-key.md) | problem | Key in the wrong place |
| [`settings.misplaced-key`](settings.misplaced-key.md) | problem | Key in the wrong place |
| [`settings.misplaced-step-key`](settings.misplaced-step-key.md) | problem | Key in the wrong place |
| [`settings.missing-field`](settings.missing-field.md) | problem | Missing key |
| [`settings.no-format`](settings.no-format.md) | problem | No format |
| [`settings.not-allowed`](settings.not-allowed.md) | problem | Value not allowed |
| [`settings.not-decimal`](settings.not-decimal.md) | problem | Milliseconds not written as digits |
| [`settings.not-integer`](settings.not-integer.md) | problem | Not a whole number |
| [`settings.not-json`](settings.not-json.md) | problem | Not JSON |
| [`settings.not-object`](settings.not-object.md) | problem | Settings that are not an object |
| [`settings.number-too-large`](settings.number-too-large.md) | problem | Number too large |
| [`settings.repeated-key`](settings.repeated-key.md) | problem | Key given twice |
| [`settings.step-typo`](settings.step-typo.md) | problem | Unknown step |
| [`settings.too-deep`](settings.too-deep.md) | problem | Nested too deep |
| [`settings.too-large`](settings.too-large.md) | problem | Number too large |
| [`settings.too-small`](settings.too-small.md) | problem | Number too small |
| [`settings.typo-key`](settings.typo-key.md) | problem | Unknown key |
| [`settings.unknown-key`](settings.unknown-key.md) | problem | Unknown key |
| [`settings.unknown-step`](settings.unknown-step.md) | problem | Unknown step |
| [`settings.wrong-format`](settings.wrong-format.md) | problem | Wrong format |
| [`settings.wrong-type`](settings.wrong-type.md) | problem | Wrong type |
| [`shared-action.from-workflow`](shared-action.from-workflow.md) | problem | Key that comes from the workflow |
| [`shared-action.misplaced`](shared-action.misplaced.md) | problem | Key in the wrong part |
| [`shared-action.native`](shared-action.native.md) | problem | Native function in a shared action |
| [`shared-action.no-format`](shared-action.no-format.md) | problem | No format |
| [`shared-action.no-workflow`](shared-action.no-workflow.md) | problem | No workflow in the folder |
| [`shared-action.schema-not-json`](shared-action.schema-not-json.md) | problem | Schema file that is not JSON |
| [`shared-action.schema-outside-subset`](shared-action.schema-outside-subset.md) | problem | Schema outside what spore checks |
| [`shared-action.unknown-effect`](shared-action.unknown-effect.md) | problem | Unknown effect |
| [`shared-action.unknown-format`](shared-action.unknown-format.md) | problem | Unknown format |
| [`shared-action.unknown-outcome`](shared-action.unknown-outcome.md) | problem | Schema for an outcome there is not |
| [`shared-action.weaker-effect`](shared-action.weaker-effect.md) | problem | Effect weaker than the workflow's |
| [`spore.broken-message`](spore.broken-message.md) | problem | spore made a broken message |
| [`spore.missed-check`](spore.missed-check.md) | problem | spore missed a check |
| [`spore.unworded-shape`](spore.unworded-shape.md) | problem | spore has no words for a shape problem |
| [`use.broken-action`](use.broken-action.md) | problem | Shared action with problems |
| [`use.cycle`](use.cycle.md) | problem | Shared actions in a circle |
| [`use.file-clash`](use.file-clash.md) | problem | Two files at one place |
| [`use.missing-spore`](use.missing-spore.md) | problem | Spore that is not here |
| [`use.name-clash`](use.name-clash.md) | problem | Two workflows with one name |
| [`use.no-spore-root`](use.no-spore-root.md) | problem | Workflow outside a spore |
| [`use.not-a-name`](use.not-a-name.md) | problem | Shared action without a name |
| [`use.not-exported`](use.not-exported.md) | problem | Action that is not exported |
| [`use.other-key`](use.other-key.md) | problem | Key beside "use" |
| [`use.schema-too-deep`](use.schema-too-deep.md) | problem | Schema too deep for this step |
| [`use.schema-wider`](use.schema-wider.md) | problem | Schema wider than the action's |
| [`use.too-deep`](use.too-deep.md) | problem | Shared action too deep for its place |
| [`use.unknown-action`](use.unknown-action.md) | problem | Unknown shared action |
| [`use.unknown-dependency`](use.unknown-dependency.md) | problem | Unknown dependency |
| [`use.workflow-member`](use.workflow-member.md) | problem | Key that a workflow does not take |
| [`workflow.bad-outcome`](workflow.bad-outcome.md) | problem | Workflow outcome that is not an outcome name |
| [`workflow.child-name-mismatch`](workflow.child-name-mismatch.md) | problem | Child workflow named other than its folder |
| [`workflow.cycle`](workflow.cycle.md) | problem | Workflow that runs itself |
| [`workflow.nested-workflows`](workflow.nested-workflows.md) | problem | Child workflow with children of its own |
| [`workflow.no-outcomes`](workflow.no-outcomes.md) | problem | Workflow with an empty "outcomes" |
| [`workflow.repeated-outcome`](workflow.repeated-outcome.md) | problem | Workflow outcome listed twice |
| [`workflow.reserved-outcome`](workflow.reserved-outcome.md) | problem | Workflow outcome spore keeps for itself |
| [`workflow.schema-file-not-json`](workflow.schema-file-not-json.md) | problem | Workflow schema file that is not JSON |
| [`workflow.schema-outside-subset`](workflow.schema-outside-subset.md) | problem | Workflow schema outside what spore checks |
| [`workflow.schema-unknown-outcome`](workflow.schema-unknown-outcome.md) | problem | Schema for an outcome the workflow does not end with |
| [`workflow.undeclared-outcome`](workflow.undeclared-outcome.md) | problem | Complete step ending with an outcome the workflow does not list |
| [`workflow.unended-outcome`](workflow.unended-outcome.md) | problem | Workflow outcome no complete step ends with |
| [`workflow.unused-child`](workflow.unused-child.md) | problem | Child workflow that nothing runs |
