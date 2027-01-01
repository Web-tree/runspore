# Spores: manifest, lock, registry and installation

**Status: specified on 2027-01-01.** Built so far: `spore validate` checks the author
manifest (§1, §2) and the workflows and actions it exports, every command finds the
spore and the project it is in ([cli.md](cli.md), Project folder), `spore build` makes a
spore artifact (§5), a workflow links shared actions of its own spore, of local spores
and of installed ones (§2), and `spore install` resolves, installs and locks what a
project needs, asking first (§3, §4, §7). Left: `add`, `remove`, `update` and
`cache clean` (§7), trying a workflow (§8), what a run records (#251), publishing (#253)
and the official registry (#260).

A **spore** is a versioned unit that provides workflows, actions, or both. This file
says what an author writes (§1, §2), how versions are chosen (§3), what resolution
records (§4), what is published (§5, §6) and what installing does (§7, §8). The words
are in `CONTEXT.md` under *Distribution*; the reasons are in
[C24](../docs/design/c24-distribution-formats.md).

## 1. The author manifest

`spore.toml` sits in the spore root ([C22](../docs/design/c22-project-layout.md) L2):
`.spore/` in a project, the top folder in a repository that is only a spore. One
format serves both.

```toml
format = "runspore.spore/0.1"

[spore]
name = "@acme/images"
version = "1.4.0"
description = "Image chores for release pages"
license = "MIT"
repository = "https://github.com/acme/images"
keywords = ["images", "release"]

[exports]
workflows = ["thumbnails"]
actions = ["resize", "review"]

[dependencies]
"@acme/text" = "1.2"
shots = { spore = "@lee/screenshots", version = "0.3", registry = "team" }
local = { path = "spores/local" }

[dev-dependencies]
"@acme/fixtures" = "2"

[registries]
team = "https://github.com/acme/spores.git"
```

| Field | Required | Meaning |
| --- | --- | --- |
| `format` | yes | `runspore.spore/0.1` |
| `[spore]` | when `[exports]` names anything | What this spore is. A project that only consumes spores leaves it out |
| `spore.name` | yes, in `[spore]` | `@<publisher>/<name>`, or `<name>` alone for a spore that is never published |
| `spore.version` | to publish | A SemVer 2.0.0 version |
| `description`, `license`, `repository`, `keywords` | to publish: `description` and `license` | The listing. Resolution and installation never read it |
| `[exports]` | no | `workflows` and `actions`: lists of folder names, each `workflows/<name>/` or `actions/<name>/` of the spore root |
| `[dependencies]` | no | What the exports need (§2) |
| `[dev-dependencies]` | no | What only workflows and actions that are not exported need. Never part of what someone else installs |
| `[registries]` | no | Registries by alias (§6) |
| `[worker]` | no | In a repository that is only a spore: the worker settings of [cli.md](cli.md), §Project folder (`slots`, `diskFloorMb`). In a project folder they stay in `.spore/settings.json`, and `[worker]` is refused |

The shape of `spore.toml` is the JSON Schema published at
[spore.schema.json](spore.schema.json), generated from the build's own types. Every
problem has a `manifest.*` code, with its page in `docs/codes/`.

Rules:

- **M1.** A field this version does not know is an error.
- **M2.** `<publisher>` and `<name>` match `[a-z0-9]([a-z0-9-]{0,37}[a-z0-9])?`. An
  export matches `[a-z0-9]([a-z0-9-]{0,62}[a-z0-9])?`. An exported workflow's graph ID
  is its folder name.
- **M3.** Only what `exports` lists can be named from outside. A workflow and an action
  may share a name.
- **M4.** Each spore declares its own direct dependencies. A spore never sees a
  dependency of the project it sits in, or of another spore.
- **M5.** An exported action's binding is not `native`. An exported workflow or action
  that uses a dev-dependency is an error (`use.unknown-dependency`): to an export it is
  no dependency at all.
- **M6.** A folder holding both `spore.toml` and `.spore/` is refused (C22 R3).
- **M7.** `spore.toml`, and every file an export is read from, is inside the spore root
  once symbolic links are resolved, and a project's `.spore/` is inside the project. One that is not is `manifest.outside`, and nothing of it
  is shown: a report quotes the lines it is about, and a spore may be someone else's.

`settings.json` of a workflow folder ([dot.md](dot.md) §4) is unchanged but for `use`
(§2). `.spore/settings.json` is unchanged.

### Actions

`actions/<name>/action.json` holds a shared action: a signature and a binding
([C23](../docs/design/c23-actions-as-a-deliverable.md) L1, R3, R4). Its shape is the
JSON Schema [action.schema.json](action.schema.json), made from the settings' own, so a
binding has the fields an action of its kind has in `settings.json`, and the same
problems have the same codes. Files are named relative to the action's folder.

- **X1.** `effect`, `outcomes`, `inputSchema`, `paramsSchema` and `outputSchemas` are the
  signature's and are not written in the binding.
- **X2.** With `"kind": "workflow"` the folder also holds `workflow.dot` and
  `settings.json`. The signature then holds only `effect`, and the binding only `kind`.
  The effect is `unsafe` when the workflow, or one it runs, has an `unsafe` action.
- **X3.** `"kind": "native"` is refused.

`spore validate actions/<name>` checks one action by itself.

## 2. Dependencies and references

The key of a dependency is the name this spore uses for it: the spore's own name, or an
alias with `spore` naming the real one.

| Form | Meaning |
| --- | --- |
| `"@acme/text" = "1.2"` | From the official registry |
| `{ version, registry }` | From the registry `[registries]` gives that alias |
| `{ path }` | A local spore: a folder holding `spore.toml`, read from this manifest's folder |
| `{ path, version }` | The folder while working here; the published version for everyone else |

- **R1.** A dependency comes from exactly one source. No other registry is searched,
  and a source is never replaced by another.
- **R2.** In `settings.json`, an action names another with `"use"`. `"use": "lint"` is
  this spore's `actions/lint/`. In `"use": "<dependency>/<action>"` the last `/`
  separates the dependency key from the export. Only `retry` and `priority` may stand
  beside `use` ([dot.md](dot.md) §4, Shared actions). Only an action the other spore
  exports can be named (`use.not-exported`).
- **R3.** On the command line, a bare name is a workflow of the current spore (C22 L4).
  `<dependency>/<workflow>` is an exported workflow of a dependency of the current
  spore, when no such path exists (`workflow.not-exported` when it is not exported). `@<publisher>/<name>/<workflow>` also names a spore
  that is not a dependency (§8).
- **R4.** The build replaces `use` with the action, and the package holds none
  ([C23](../docs/design/c23-actions-as-a-deliverable.md) R2). An action with a
  `workflow` binding becomes an entry of the package's `workflows`, named
  `<export>.<id>`: `<id>` is the first 16 hex digits of the SHA-256 of its spore's
  source (L1), name and version, each ended by a NUL. Two spores, two versions, or one
  name from two registries therefore never clash. For an action of the spore being built
  all three are empty, so a new version or another folder does not change its workflows.

## 3. Versions and resolution

Versions are SemVer 2.0.0. A requirement is written and read as Cargo's: `1.2` means
`^1.2`, and `=`, `~`, `<`, `>=`, `*` and comma-separated lists are allowed. For `0.x`
the minor number counts as the major one.

Two versions are on one **track** when `^` of the lower admits the higher.

- **V1.** Each requirement is met by one version. Requirements on the same spore, from
  the same source, that fall on one track are met by the same version: the highest one
  that meets them all.
- **V2.** Requirements on different tracks may be met by different versions. Both are
  installed, and each spore uses its own.
- **V3.** When no version meets the requirements on a track, resolution fails with
  `resolve.conflict`. A version that leads to one, or needs a spore its registry does not
  have, is passed over while an older one serves. The error names each requirement and who asks for it.
- **V4.** A version the lock holds is kept while it still meets every requirement. Only
  `spore update` moves one that does.
- **V5.** A withdrawn version (§6) is never chosen anew. One the lock holds stays.
- **V6.** A pre-release is chosen only when a requirement names one of the same
  version.
- **V7.** A cycle among spores is refused with `resolve.cycle`, naming it.
- **V8.** A `path` that leads to no `spore.toml` is `resolve.missing-path`, and a manifest
  with problems `resolve.broken-manifest`, each naming the manifest it was met in.

## 4. The lock

`spore.lock` sits beside the project's author manifest and is committed. Resolution
writes it; nobody edits it. One lock covers the project and every local spore (C22 R1).

```toml
# Written by spore. Do not edit.
format = "runspore.lock/0.1"

[[spore]]
name = "@acme/images"
version = "1.4.0"
source = "registry+https://github.com/Web-tree/runspore-registry"
digest = "sha256:9f2c…"
dependencies = ["@acme/text 1.2.3"]

[spore.allows]
programs = ["./bin/shrink", "git"]

[[spore]]
name = "@acme/text"
version = "1.2.3"
source = "registry+https://github.com/Web-tree/runspore-registry"
digest = "sha256:41aa…"

[[spore]]
name = "local"
source = "path+spores/local"
```

- **L1.** `source` is the registry's address, or the local spore's path from the folder
  of the lock, never an alias. An item of `dependencies` is the name, then the version
  when there is one; when it would name two entries, also the source:
  `lib (path+user/a/lib)`. A local spore that gives itself no name has its folder's.
- **L2.** Entries are sorted by name, version, then source, and lists are sorted. The
  same graph always gives the same bytes.
- **L3.** A local spore has no digest and no `allows`: it is the project's own code. A
  build reads it where it is, so the lock need not be current to use one.
- **L4.** `allows` is what a person agreed this spore may do (§7).
- **L5.** Changing the lock never changes a run that has started.
- **L6.** A published spore carries no lock. Whoever installs it resolves its
  dependencies in their own project.

## 5. The spore artifact

`spore build` of a spore root, its `spore.toml` or a project that has one writes one
**spore artifact**, by default `<name>-<version>.spore.wasm` in the current folder, the
name without its publisher. It uses the container of [artifact.md](artifact.md) §1,
with a manifest of its own:

```json
{
  "format": "runspore.spore-artifact/0.1",
  "spore": {"name": "@acme/images", "version": "1.4.0"},
  "exports": {"workflows": ["thumbnails"], "actions": ["resize", "review"]},
  "dependencies": [{"key": "@acme/text", "name": "@acme/text", "requirement": "1.2",
                    "registry": "https://github.com/Web-tree/runspore-registry"}],
  "entries": [{"path": "actions/resize/action.json", "digest": "sha256:…"}]
}
```

An entry's `path` is from the spore root and follows artifact.md §3; `digest` is a blob
digest (artifact.md §4); `executable` is `true` when the file had any execute bit.

- **A1.** It holds `spore.toml`, every file of each exported folder that the build
  reads, and every file of a shared action of the spore those use, exported or not.
  Nothing else of the repository goes in.
- **A2.** It holds no dependency's content: `dependencies` lists them, without
  dev-dependencies and with real registry addresses in place of aliases. A dependency
  with a `path` and no `version` is refused (`publish.path-dependency`).
- **A3.** The build links and checks every export as `spore validate` does. It then opens
  what it made as an installation will, in a folder that holds nothing else, and there
  makes the checks of `start` of each workflow, and of each action as the one step of a
  workflow. Only a spore that passes is written. `[spore]` needs a `name` and a `version`
  (`manifest.not-a-release`).
- **A4.** The same files give the same bytes, wherever the folder is.
- **A5.** `spore inspect` prints the manifest, each exported action's signature with its
  schemas in package form, and what the spore may do (§7). The last two are worked out
  from the files it holds. When an export uses a spore that is not here, they are null and
  `missing` lists the dependencies.
- **A6.** It is not a workflow: `start` and `run` refuse it and list its workflows
  (`workflow.spore-artifact`). `build --composed` is for one workflow
  (`build.composed-spore`).

A workflow folder still builds to a workflow artifact, which holds every shared action it
links. Once it links one of another spore (#249), its manifest lists those spores, each
with name, version, source and digest (#251). A run stores its workflow artifact, which
holds everything the run needs, so cleaning the spore cache or changing the lock never
touches it.

## 6. The registry

A registry is a Git repository with this layout. The official one is
`https://github.com/Web-tree/runspore-registry`.

```text
registry.json                       # {"format": "runspore.registry/0.1", "name": "official"}
publishers/acme.json
spores/acme/images/listing.json
spores/acme/images/1.4.0.json       # one file per version: the index entry
```

`spores/acme/images/1.4.0.json`:

```json
{
  "format": "runspore.registry-entry/0.1",
  "name": "@acme/images",
  "version": "1.4.0",
  "artifact": {
    "url": "https://github.com/acme/images/releases/download/v1.4.0/images-1.4.0.spore.wasm",
    "digest": "sha256:9f2c6d1f0a7be8c4435d2e9b1c60a8f7d3e5b2946c1f08a7e6d5c4b3a2918070",
    "bytes": 48213
  },
  "dependencies": [
    {"name": "@acme/text", "requirement": "^1.2",
     "registry": "https://github.com/Web-tree/runspore-registry"}
  ],
  "exports": {
    "workflows": ["thumbnails"],
    "actions": {"resize": {"effect": "pure", "outcomes": ["ok"]}}
  },
  "allows": {"programs": ["./bin/shrink", "git"]},
  "source": {"repository": "https://github.com/acme/images",
             "commit": "3a1bf2c58a2b3f559a31dd8c43ff1334dd77f0b7"}
}
```

The lock entry of §4 for `@acme/images` is the one resolved from it.

- **G1.** `artifact.digest` is the plain SHA-256 of the file, so `sha256sum` can check
  it. `artifact.url` is `https`, or a path relative to the registry's top folder for a
  registry that keeps its artifacts itself.
- **G2.** An entry is never changed or removed once merged, but for adding
  `"withdrawn": "<reason>"` or taking it away.
- **G3.** `exports.actions` holds each action's whole signature, with schemas in
  package form, so a registry can compare versions without downloading anything.
- **G4.** On its track, a new version must not break callers of the nearest lower
  version, and the nearest higher version must not break callers of the new one (C23
  R5). So a patch to an older line cannot add what a newer version lacks. An entry that
  fails either is refused, as is a version that already exists. Withdrawn versions are
  compared too.
- **G5.** `publishers/<publisher>.json` lists who may change `spores/<publisher>/`:
  `{"format": "runspore.registry-publisher/0.1", "name": "acme", "owners": [{"github":
  "acme", "id": 1234567}]}`. `id` is GitHub's number for the account, which a rename
  does not change.
- **G6.** A person may take the name of their own GitHub account, or of an
  organization they own, by adding that file. Any other name needs a maintainer's
  approval. A later rename on GitHub does not move it.
- **G7.** A change under `spores/<publisher>/` needs an owner of that publisher. The
  right is checked against every path a pull request changes.
- **G8.** `listing.json` holds the description, license, keywords and repository of the
  newest version. Nothing but people and the marketplace reads it.
- **G9.** A custom registry has the same layout at any address. It needs no
  `publishers/` folder when its own repository permissions decide who publishes.

**Publishing.** `spore publish` builds the spore artifact, checks G4, and writes the
artifact and the registry files to a folder, as a change set for a pull request. It
never uploads, pushes or merges.

- **P1.** A dependency with `path` and no `version` is refused (`publish.path-dependency`).
- **P2.** A breaking change without a new major version is refused
  (`publish.breaking-change`), in either direction of G4. The error lists each change
  and the version it was compared with.
- **P3.** A `<name>` without a publisher is refused (`publish.no-publisher`).

## 7. Installing

| Command | Does |
| --- | --- |
| `spore add <spore>[@<requirement>] [--registry <alias>] [--as <alias>]` | Writes the dependency to `spore.toml`, creating the file when missing, then installs. Without a requirement, `^` of the newest version |
| `spore remove <dependency>` | Takes it out and resolves again |
| `spore install [--locked]` | Installs what the lock holds, resolving only what it lacks. With `--locked`, a lock that would change is `install.lock-outdated`. `--yes` agrees to what the spores want to do |
| `spore update [<dependency>]` | Moves one dependency, or all, to the newest versions their requirements admit |
| `spore cache clean` | Empties the spore cache |

All but `cache clean` do these steps, in this order:

1. **Resolve** (§3), from a fresh copy of each registry the graph names. A lock that
   already covers the graph is used as it is, and nothing is resolved. `spore update`
   always resolves: without a name it starts as if there were no lock, and with one it
   lets go of that dependency's locked version and keeps the others, moving one only
   when the new version's requirements need it (V4).
2. **Download** every artifact the cache lacks into a staging folder. Its address and
   size come from its version's index entry, in the registry the lock names as its
   source; its digest must be the lock's. When the cache lacks nothing and nothing was
   resolved, no registry is read.
3. **Verify** each: its size and digest, that it loads, and that its name, version,
   dependencies and exports are the entry's.
4. **Ask.** Work out what each spore may do from its bindings, never from the entry.
   When it is more than the lock's `allows`, list it and ask.
5. **Store** each artifact in the cache, by rename.
6. **Write** `spore.toml` when it changed, and `spore.lock`. Both are first written in
   full, and synced, to new files beside them; then each is renamed into place, the
   manifest first.

Rules:

- **I1.** Nothing a spore holds runs during an installation. Its components are
  instantiated only to read the artifact, in the sandbox of [host.md](host.md) §1.
- **I2.** Up to step 5 nothing outside the staging folder has changed. After a failure
  or an interruption in step 5, the cache holds some verified artifacts more, which the
  next installation uses; the manifest and the lock are as they were.
- **I3.** A full disk in step 6 is found before either rename, so both files are as they
  were. Only a process killed between the two renames leaves them apart: the manifest is
  new and the lock is old. The lock is still whole, and the next `spore install`
  completes it.
- **I4.** Two installations at once are safe: the cache is addressed by digest, and the
  project's files are written under a file lock.
- **I5.** `validate`, `build`, `start` and `run` never download. An action of a spore that
  is not in the cache is `use.missing-spore`, and a workflow of one `install.missing`;
  both name `spore install`.
- **I6.** Registries are read with `git`, and artifacts downloaded with `curl`, which must
  be on the `PATH` (`install.no-git`, `install.no-curl`). Git asks nobody for a password,
  runs no hook and checks links out as files. curl reads no `.curlrc`, follows at most 5
  redirects, and only to `https`. Plain `http` is taken only from this computer.
- **I7.** One installation at a time works on a cache; others wait for it.
- **I8.** An artifact's own manifest says what it needs. An index entry that says
  otherwise is refused, since versions were chosen by it.

**What a spore may do** is the union over its exported actions and workflows and
everything of the spore they use:

| Kind | Lists |
| --- | --- |
| `programs` | Each `argv[0]` of a command, its probe, watch and stop, and each program a step runner is granted. `*` when a mapping gives it at run time |
| `sockets`, `folders`, `writeFolders` | What its step runners are granted |
| `actors` | The labels of its `external` actions |

Each spore is asked about by itself, dependencies included: a spore's list leaves out
what the actions of other spores do. Names in it are shown with control characters
escaped, since whoever published the spore chose them. All of it is known before the
first question. What was agreed to for a spore holds for every version of it from that
registry. Having agreed to any program (`*`) covers each one. A spore whose actions only
compute has an empty list, and nothing is asked. A yes is written to the lock as
`allows`. `--yes` answers yes. Without a terminal and without `--yes`, a list the lock
does not already allow is `install.needs-consent`, and nothing changes. A consent is
not a sandbox: a program a person allows can do what that person can.

**Where things are:**

```text
$SPORE_HOME/cache/spores/sha256/<hex>.wasm     # the spore cache
$SPORE_HOME/cache/unpacked/sha256/<hex>/       # its files, for a build to link
$SPORE_HOME/cache/registries/<key>/            # a clone of each registry used
$SPORE_HOME/cache/staging/<random>/            # removed when the command ends
```

After step 6, the components an installation brought are compiled into
`$SPORE_HOME/compiled/`, so that no run waits for it
([C25](../docs/design/c25-wasm-action-contract.md) R6). A failure there is a warning.

Everything under `cache/` may be deleted at any time. Nothing removes it on its own.

**Failures.** Each exits 2 unless the table says otherwise, and leaves `spore.toml`,
`spore.lock` and every run as they were, but for the one case of I3:

| What happens | Code | Cache afterwards |
| --- | --- | --- |
| A registry cannot be read, or an entry in it is wrong | `install.registry-unreachable`, `registry.invalid` | As it was |
| No such spore in the named registry | `resolve.not-found`; it never names another registry as the fix | As it was |
| No version meets the requirements, or none is found in 100,000 tries | `resolve.conflict`, `resolve.too-hard` | As it was |
| An artifact cannot be fetched | `install.fetch-failed` | As it was |
| Size or digest differs from the entry or the lock | `install.digest-mismatch` | As it was |
| The artifact does not load, or is not what the entry says | `install.invalid-spore` | As it was |
| The person says no, or nobody is there to ask | `install.refused`, `install.needs-consent` | As it was |
| The disk is full while staging | `install.disk-full` | As it was |
| The disk is full in step 5 or 6 | `install.disk-full` | Some verified artifacts more |
| Interrupted by a signal | exit 130. Once step 6 has begun to rename, it finishes first | As it was, or some verified artifacts more |
| Killed, or the power fails | none. Between the two renames of step 6, I3 | As it was, or some verified artifacts more |

A staging folder left by a killed process is removed by the next installation once its
process is gone.

## 8. Trying a workflow

`spore run @acme/images/thumbnails` and `spore start …` take a workflow of a spore that
is no dependency. They install it and its dependencies as §7 does, asking the same
question, but write no manifest and no lock. `@acme/images@1.3/thumbnails` names a
requirement, and `--registry` a registry by alias or address. In a project that depends
on the spore, the name without a requirement means the locked version.

The answer is not remembered: the next try asks again. The run is an ordinary run of
the database the command uses, and keeps its own artifact.

## 9. Not in this version

- Signatures. A digest in a registry one trusts, over HTTPS and Git, is the whole
  check.
- Artifacts behind a login. A private registry keeps its artifacts in its own
  repository (G1), which Git already authenticates.
- Working offline. It works when the cache holds what the lock names, and is not
  promised.
- Host tools. A spore lists the programs it runs and installs none of them.
- Replacing a dependency's source, as Cargo's `[patch]` does.

## 10. Examples

An actions-only spore, with a command and a workflow action:

```toml
format = "runspore.spore/0.1"

[spore]
name = "@acme/checks"
version = "0.2.0"
description = "Repository checks"
license = "MIT"

[exports]
actions = ["lint", "review"]
```

```text
spore.toml
actions/lint/action.json          # binding: command
actions/review/action.json        # binding: workflow
actions/review/workflow.dot
actions/review/settings.json
```

A project that only consumes:

```toml
format = "runspore.spore/0.1"

[dependencies]
"@acme/checks" = "0.2"
```

A spore with workflows and their own actions is §1's; a lock is §4's; an index entry is
§6's.
