# C22 — Project layout, spore roots and the lock

Design record of the ticket "Decide the project layout, spore discovery and lock ownership" (#243) on the spore distribution map (#240), held on 2026-12-10. It fixes where spores sit in a repository, how `spore` finds them, and where the lock is. **The hidden folder stays `.spore`. The folder holding an author manifest is a spore root: `.spore/` in a project, the top folder in a repository that is only a spore. A project lists its local spores by path and has one lock. Nothing in an existing repository moves.**

The terms **project**, **spore root** and **local spore** are in `CONTEXT.md`; the names used here come from [C19](c19-distribution-terms.md).

## The two shapes

A project that uses workflows, such as a web application:

```text
repo/
├── src/…                    # the project's own code
└── .spore/                  # the project folder, and the project's spore root
    ├── spore.toml           # optional until a dependency or an export is needed
    ├── spore.lock           # written by resolution, committed
    ├── settings.json        # worker settings, optional (spec/cli.md)
    ├── workflows/
    │   └── coding-loop/     # a workflow folder
    └── spores/              # the customary place for local spores; not scanned
        └── images/          # a local spore, listed in ../../spore.toml
            ├── spore.toml
            └── workflows/…
```

A repository that is only a spore:

```text
images/
├── spore.toml
├── spore.lock
└── workflows/…
```

Run databases stay under `$SPORE_HOME/db/` (#227) in both.

## Locked decisions

### L1. The hidden folder stays `.spore` (Max)

**Decision.** The project folder is `.spore/` and the home folder stays `~/.spore` (`$SPORE_HOME`).

Everything a person types already says "spore": the command, `spore.toml`, `spore.lock`, `$SPORE_HOME`. The name search for the command (`docs/research/cli-name.md`) found no other tool that uses the name.

Rejected:
- *Rename to `.runspore`.* It matches the product name, but every existing repository, the plugin and the docs would have to move, and the person gains nothing they can see.

### L2. The folder holding the author manifest is the spore root (Max)

**Decision.** A spore's files sit beside its author manifest: `workflows/` and whatever else the manifest names. That folder is the **spore root**. In a project it is the project folder `.spore/`, so a host repository's top folder stays clean. In a repository that is only a spore it is the repository's top folder, so the spore is visible at the root, as a library's `Cargo.toml` is.

The cost is two shapes to document and to look for (R2).

Rejected:
- *Hidden folder everywhere.* One shape, but a published spore's repository would look empty on GitHub.
- *Top folder everywhere.* One shape, but `spore.toml`, `spore.lock` and `workflows/` would sit at the root of every host project, and every existing repository would have to move its files.

### L3. A project lists its local spores by path (Max)

**Decision.** A spore in the repository is part of the project only when an author manifest of the project names its folder. Nothing is found by scanning. `.spore/spores/<name>/` is the customary place, and only a custom.

A workflow that uses a local spore's Wasm action must declare that dependency anyway, because each spore owns its direct dependencies (map decision). So the path dependency is the listing, and there is no second mechanism such as a members list.

Rejected:
- *A fixed folder that is scanned.* No line to type, but a half-finished or stray folder is picked up silently.
- *Both.* Two ways to be found, and the scan keeps its fault.

The cost: a local spore nobody lists is invisible to the project. Standing inside it, it is its own project (R2).

### L4. A bare workflow name means the current spore's own workflows (Max)

**Decision.** A bare name given to a command, such as the workflow to start, is looked up only among the workflows of the **current spore**: the nearest spore root at or above the current folder. A workflow of any other spore, local or installed, is named together with its spore. The spelling of that full name is the manifest ticket's (#242). The entry menu and listings follow the same rule: bare names for the current spore, full names for the rest.

A bare name therefore never changes meaning, and never becomes ambiguous, when a dependency is added or updated. `kubectl` reads a bare name in the current namespace the same way.

Rejected:
- *Every local spore, when the name is unique.* Less typing, but adding a local spore can break a command nobody touched.
- *Everything, installed spores included.* Least typing, and an update of someone else's spore can cause the clash.

The cost: in a repository of several local spores, a command run from the top folder needs full names.

## Routine choices

### R1. One lock per project

`spore.lock` sits beside the project's author manifest (`.spore/spore.lock`, or the top folder of a spore-only repository) and is committed. It covers the whole graph, the dependencies of every listed local spore included. A local spore's folder needs no lock; one found there, because the folder is also used on its own, is ignored. Cargo and pnpm keep one lock at the workspace root and ignore a member's own in the same way. A project without an author manifest has nothing to resolve and no lock.

Whether a published spore carries lock information to those who install it is not decided here (#245, #246).

### R2. Finding the project

From the current folder, walking up:

1. The **current spore** is the nearest spore root: a folder that holds `.spore/` (its spore root is that `.spore/`) or a folder that holds `spore.toml`. A `spore.toml` directly inside a folder named `.spore` belongs to the folder above; standing in `.spore/workflows/x`, the current spore is still the project's.
2. The **project** is the outermost spore root at or above the current spore whose author manifest lists it, directly or through other local spores. When none does, the current spore is the project. Cargo finds a workspace root from a member's folder in the same way.
3. The **project root** (`spec/cli.md`) is the folder holding the project folder, or the spore root of a spore-only repository. Settings, the lock and a run's default base folder come from the project, wherever in it the command is run and whichever spore the workflow belongs to.

A project folder with no `spore.toml` is a project, as today.

### R3. One shape per folder

A folder that holds both a `spore.toml` and a `.spore/` folder is refused, with a diagnostic that names both and says which to keep. A spore-only repository keeps the workflows it uses for its own development in `workflows/` and does not export them.

### R4. Nothing migrates

A repository with `.spore/workflows/` and no author manifest is a valid project: one that exports nothing and depends on nothing. Its workflows, settings and bare names work as before. It adds `.spore/spore.toml` when it first needs a dependency or wants to publish. There is no rename, no migration command and no deprecation. `spore init` goes on writing `.spore/workflows/` and no manifest.

An existing `.spore/runspore.db` stays supported as `spec/cli.md` says.

### R5. The home folder is never a project folder

`$SPORE_HOME` (default `~/.spore`) is skipped when walking up. Today it is not: once `~/.spore/db/` exists, every folder under the home folder without a nearer project is taken to belong to a project at `~`, and `spore init` in a repository under the home folder is refused with `project.nested`. This is a defect in the shipped lookup, found while writing this record, and is fixed apart from the layout work (#377).

### R6. Paths

A path in an author manifest names a folder that holds a `spore.toml`, and is read from the folder of the manifest it is written in, as Cargo reads `path`. It may point outside the repository. How the lock records a path source, and what publishing does with one, are the registry ticket's (#245).

### R7. Names

- **Project**: what `spore` commands act on: one spore root with every local spore it lists, and one lock. "Workspace" stays avoided; it is not used for this.
- **Spore root**: the folder holding a spore's author manifest.
- **Local spore**: a spore the project lists by path, as opposed to one installed from a registry.
- **Project folder** keeps its meaning. A spore-only repository has none.

## Left to later tickets

- The manifest ticket (#242), settled by [C24](c24-distribution-formats.md):
  - the line that lists a local spore;
  - the full name of another spore's workflow on the command line (L4);
  - where worker settings sit in a spore-only repository, which has no `.spore/settings.json` (R3), and whether they move into the author manifest;
  - dependencies needed only by workflows a spore does not export (R3), so they do not join the closure of those who install it;
  - where a Wasm action's files sit under the spore root, with the contract ticket (#244). Settled by [C23](c23-actions-as-a-deliverable.md) L1: `actions/<name>/`.
- Lock entries for path sources, and publishing a spore that has path dependencies: #245.
- The spore cache's place under the home folder: #246.
- Skipping the home folder when walking up (R5): #377.
- Building this: #249 (path dependencies and the lock) and #252 (finding spore roots and the project).
