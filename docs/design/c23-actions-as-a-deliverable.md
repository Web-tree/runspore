# C23 — Actions as a deliverable

Design record of the ticket "Glossary: an action is a signature plus a binding" (#384) and of the decision the spore distribution map (#240) was missing, held on 2027-01-01. It fixes what an action is now that a workflow can be one (#369), and what a spore exports for steps to call. **An action is a signature, what callers check against, plus a binding, how it runs. An action that is shared is a folder holding `action.json`. A workflow's settings name it, and the build links it into the workflow's artifact, so neither the kernel nor a run ever looks an action up.**

It supersedes [C19](c19-distribution-terms.md) L1 for the word "action". The terms are in `CONTEXT.md`.

## Locked decisions

### L1. A spore exports action folders, of any binding kind (Max)

**Decision.** What a spore exports for steps to call is an **action folder**, not a WebAssembly component:

```text
actions/
└── resize/
    ├── action.json          # the signature and the binding
    ├── schemas/input.json   # schema files action.json names, optional
    └── resize.wasm          # files the binding names
```

```json
{
  "format": "runspore.action/0.1",
  "signature": {
    "effect": "pure",
    "inputSchema": "schemas/input.json",
    "outcomes": ["ok", "unsupported"],
    "outputSchemas": {
      "ok": {"type": "object", "required": ["bytes"],
             "properties": {"bytes": {"type": "integer"}}}
    }
  },
  "binding": {"kind": "component", "module": "resize.wasm"}
}
```

A command, a component and a workflow can then stand in for each other, and an author can move from a shell script to a component without breaking a caller.

Rejected:
- *Wasm actions only.* It ships sooner, but a signature added later would change a format people already publish to, and workflows that call `git`, a test suite or an agent could share none of those steps.

The cost: a shared action can run programs on the computer of whoever installs it. Installation therefore lists what a spore may do and asks once (L2).

### L2. Installing asks once for what a spore may do (Max)

**Decision.** Installing a spore lists the programs, files, sockets and actors its actions use, its dependencies' included, and waits for a yes. The yes is kept with the project, so teammates and CI are not asked again. An update that wants more asks again. The list is worked out from the bindings; an author does not write it. Its exact form is the install ticket's (#246).

Rejected:
- *Print the list and go on.* Easy to miss.
- *Refuse every binding that runs programs.* Safest, and it would leave out most real workflows.

A consent is not a sandbox: a program a person allows can do anything that person can.

### L3. A breaking change needs a new major version (Max)

**Decision.** Publishing compares each exported action's signature with the previous version's and refuses a breaking change that is not a new major version. Elm's package manager does the same. The rules are R5.

Rejected: *a warning.* A person could then not trust a small update.

## Routine choices

### R1. Settings name a shared action with `use`

```json
"actions": {
  "thumb": {"use": "@acme/images/resize"},
  "lint":  {"use": "lint", "retry": {"maxAttempts": 1}},
  "test":  {"kind": "command", "argv": ["cargo", "test"], "effect": "idempotent"}
}
```

- A name with no `/` is an action of the same spore, `actions/<name>/`.
- Otherwise the part after the last `/` is the export and the part before it is a dependency, as the author manifest names it (#242).
- Beside `use`, only `retry` and `priority` may be written. They say when a step runs, not what it does. Any other field is refused.
- An action written in full in the settings stays valid and means what it did. It is private to its workflow.

GitHub Actions' `uses:` names a shared action from a step the same way.

### R2. The build links; the kernel and the run do not change

The build replaces a `use` with the action in the package's existing form, and seals the files the action names into the artifact. The package holds no `use`, as it holds no `$ref` and no file path. So:

- the kernel's rules and the package format stay as they are;
- the package digest covers every action a workflow uses, whichever spore it came from;
- a run keeps the exact actions it started with, with no lookup when a step runs.

A statically linked program keeps its libraries this way.

### R3. What is in a signature

| Field | Meaning |
| --- | --- |
| `effect` | Required. `pure`, `read-only`, `idempotent` or `unsafe` |
| `inputSchema` | The input it accepts; any, when absent |
| `paramsSchema` | The node parameters it accepts; any, when absent |
| `outcomes` | Default `["ok"]` |
| `outputSchemas` | By outcome; an outcome with none may return anything |

Schemas are written as `spec/schema.md` §2 says: inline, or as a file of the folder. A node that runs the action may give a narrower `outputSchemas` of its own, which must be a subtype of the action's.

Signals a workflow waits on are not part of the signature. Validation and inspection list them, and they do not stop one action from replacing another: a command could otherwise never replace a workflow that asks a person.

### R4. The binding kinds

`command`, `component`, `native`, `external` and `workflow` stay the kinds, with the fields `settings.json` gives them today, less those the signature holds.

- **`workflow`**: the action folder is also a workflow folder, with `workflow.dot` and `settings.json` beside `action.json`. Its outcomes and schemas are the child's, as in #369, so its signature holds only `effect`; writing the others is refused. Its run is a child run; no new term.
- **`component`**: the component's world says what it is. A step runner (#233) starts and supervises processes; a component of the compute world (#244) takes input and returns an outcome.
- **`native`**: names a function the host program registers, so it means nothing to anyone else. A spore may use one and may not export it.
- **`external`**: may be exported. The actor label is part of what installing lists.

### R5. What breaks a caller

Comparing a new signature with the old one:

| Change | Breaking |
| --- | --- |
| The new `inputSchema` or `paramsSchema` refuses something the old one accepted, such as a new required field | yes |
| An outcome is added, since callers have no arrow for it | yes |
| An outcome is removed, since a caller's arrow for it no longer builds | yes |
| The new output schema of an outcome allows something the old one did not, such as a field no longer required | yes |
| `effect` becomes weaker, toward `unsafe` | yes |
| An exported action or workflow is removed | yes |
| The input accepts more, or the output promises more | no |
| The binding changes, or its kind | no |

When the check cannot tell whether one schema fits inside another, it counts the change as breaking and says so.

## Left to later tickets

- The author manifest that lists the exports: #242.
- The compute world: #244, settled by [C25](c25-wasm-action-contract.md).
- Where consent is kept, and its form: #246.
- Checking that what one step returns fits what the next one needs: the rest of #380. The subtype rules of R5 are its base.
