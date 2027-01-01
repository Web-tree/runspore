# C24 — Distribution formats: manifest, lock, registry and installation

Design record of three tickets on the spore distribution map (#240), held on 2027-01-01: the author manifest and lock (#242), the registry index and resolution (#245), and install semantics and the spore cache (#246). They are decided together because each names the others' fields. **The rules are in [spec/spore.md](../../spec/spore.md); this record keeps why.** It builds on [C22](c22-project-layout.md) (where files sit) and [C23](c23-actions-as-a-deliverable.md) (what an action is).

## Locked decisions

### L1. Ask once at install, and keep the answer in the lock (Max; the place is routine)

**Decision.** Installing lists what a spore may do and asks. The answer is part of the spore's lock entry, so it is committed, reviewed in a pull request and holds in CI.

Rejected:
- *A file in the home folder.* Every teammate and CI machine would ask again.
- *Showing without asking*, and *refusing bindings that run programs*: C23 L2.

The cost: cloning a repository means trusting the consents in its lock. That is no new trust, since the repository's own workflows already run what they like.

### L2. A publisher name is your GitHub name, or asked for (Max)

**Decision.** A person takes the name of their own GitHub account, or of an organization they own, at once. Any other name needs a maintainer. Ownership is recorded by GitHub's account number, so a rename neither moves nor frees a name.

Rejected:
- *First come, first served.* Well-known names would be taken by others.
- *A maintainer approves every name.* Nobody could publish a first spore without waiting.

### L3. One command tries a workflow without adding it (Max)

**Decision.** `spore run @acme/images/thumbnails` works outside any project and writes nothing to one. It asks the same question as an install and does not remember the answer.

Rejected: *only projects can use spores.* One path to learn, and trying a thing takes several steps.

The map's rule that installation never runs a workflow still holds: installing is the first half of the command, and it has succeeded before the run starts.

### L4. A breaking change needs a new major version (Max)

C23 L3. The registry entry holds each action's signature, so the registry's own CI can check it too.

## Routine choices

### R1. Several exports, named by folder

`exports` lists folder names. The public name is the folder's, so there is no second name to keep in step. Cargo's `[[bin]]` needs paths because a crate's files may sit anywhere; here C22 and C23 fix the place.

### R2. TOML in three tables Cargo users know

`[dependencies]`, `[dev-dependencies]` and a requirement syntax that is Cargo's, read by the same `semver` crate. `[dev-dependencies]` answers C22's open item on what workflows that are not exported need.

### R3. Worker settings of a spore-only repository

They go in `[worker]` of `spore.toml`, because such a repository has no `.spore/` (C22 R3). A `settings.json` at the top of a repository could belong to any tool. In a project folder they stay where they are, and `[worker]` is refused, so there is never a second place.

### R4. One version per track

Cargo's rule: compatible requirements share one version, and incompatible ones may coexist. Coexisting costs nothing here, since the build links each action into the workflow that uses it.

### R5. A spore artifact holds no dependencies

The consumer's lock decides versions, so a fix in a dependency reaches everyone without a new release of what uses it. Bundling dependencies when publishing would hide from the lock what runs.

### R6. Linking gives pinning

A run stores its workflow artifact, and that holds every linked action. So "a run keeps what it started with" and "cleaning the cache breaks no run" need no reference counting between the cache and the databases. What is left for #251 is the list of spores in the artifact's manifest, and the tests.

### R7. One registry file per version

crates.io keeps one file per crate, with a line per version. Separate files mean two pull requests never conflict, "never change a published version" is a check on the paths a pull request touches, and the publisher is the third path segment.

### R8. Digests only

The registry names each artifact by SHA-256, and Git and HTTPS carry the registry. Signing spores stays out, as `spec/README.md` has it. An entry can gain a signature field later without changing what exists.

### R9. Withdrawing, not deleting

As crates.io yanks: new resolutions skip the version, and locks that hold it keep working. Content that must really go, such as malware, is removed by its host; an installation then fails on the download.

### R10. Publishing a path dependency

Refused unless it also gives a version, as Cargo does. Bundling the folder would publish one spore's code under another's name.

### R11. The cache

Under `$SPORE_HOME/cache/`, beside `db/` and `compiled/`, named by digest. Nothing in it is removed on its own: it is small, and a clean-up that guesses would be one more thing to explain.

### R12. Plain command names

`add`, `remove`, `install`, `update`, `publish`. C18's grammar is still a draft, and these act on the project, not on a kind, as its `init` and `validate` do.

## Left to later tickets

- The JSON Schemas of `spore.toml` and `action.json`, generated from the types: #247.
- Who checks rights on a pull request before the marketplace has accounts: maintainers, by hand, in the registry repository (#260).
