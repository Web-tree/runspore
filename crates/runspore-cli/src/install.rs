//! Installing (spec/spore.md §7): what a project needs is resolved, downloaded, checked
//! and agreed to, in that order, and only then stored and locked. Nothing that is
//! installed runs here.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use runspore_build::link::{Allowed, Installed, Located};
use runspore_build::lock::{self, Lock, Locked, LOCK_FILE};
use runspore_build::registry::{self, Entry, Needs, Origin, Wanted};
use runspore_build::{BuildError, Machine, MANIFEST_FILE};
use runspore_types::digest;
use serde_json::{json, Value};

use crate::cli::{build_fail, write_whole, Fail, Output};
use crate::project;

/// The largest spore artifact that is downloaded.
const LARGEST: u64 = 512 * 1024 * 1024;

/// How an installation was asked for.
pub struct Options {
    /// Fail instead of changing the lock.
    pub locked: bool,
    /// Agree to everything without asking.
    pub yes: bool,
    /// Whether nothing but JSON may be printed.
    pub json: bool,
}

/// The folders under `$SPORE_HOME/cache`. All of it may be deleted at any time.
struct Cache {
    root: PathBuf,
}

impl Cache {
    fn new(cwd: &Path) -> Result<Self, Fail> {
        let home = project::home(cwd).ok_or_else(|| {
            Fail::usage(
                "project.no-home",
                "no home folder to keep installed spores in: set SPORE_HOME",
            )
        })?;
        Ok(Self {
            root: home.join("cache"),
        })
    }

    /// The artifact with this digest.
    fn artifact(&self, hex: &str) -> PathBuf {
        self.root.join("spores/sha256").join(format!("{hex}.wasm"))
    }

    /// Its files, for a build to link.
    fn unpacked(&self, hex: &str) -> PathBuf {
        self.root.join("unpacked/sha256").join(hex)
    }

    fn registry(&self, address: &str) -> PathBuf {
        let name = digest::file(address.as_bytes());
        self.root
            .join("registries")
            .join(&name["sha256:".len()..][..16])
    }
}

/// The hexadecimal part of a digest; it becomes a file's name, so nothing else may pass.
fn hex(digest: &str) -> Option<&str> {
    let hex = digest.strip_prefix("sha256:")?;
    let good = hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    good.then_some(hex)
}

fn unwritable(path: &Path) -> impl Fn(std::io::Error) -> Fail + '_ {
    move |e| {
        let code = match e.kind() {
            std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded => {
                "install.disk-full"
            }
            _ => "file.unwritable",
        };
        Fail::usage(code, format!("{}: {e}", path.display()))
    }
}

fn from_build(e: BuildError) -> Fail {
    build_fail(e)
}

/// A folder an installation works in until all of it is checked, removed when it ends,
/// however it ends.
struct Staging {
    folder: PathBuf,
}

impl Staging {
    /// Only for who holds the cache's lock: then any other folder here was left by an
    /// installation that was killed.
    fn new(cache: &Cache) -> Result<Self, Fail> {
        let all = cache.root.join("staging");
        std::fs::create_dir_all(&all).map_err(unwritable(&all))?;
        for left in std::fs::read_dir(&all).into_iter().flatten().flatten() {
            let _ = std::fs::remove_dir_all(left.path());
        }
        let folder = all.join(format!("{}", std::process::id()));
        std::fs::create_dir(&folder).map_err(unwritable(&folder))?;
        Ok(Self { folder })
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

/// Runs `git` on a registry's copy. It asks nobody for a password, runs no hook, and
/// checks links out as plain files.
fn git(args: &[&str], what: &str) -> Result<(), Fail> {
    let mut command = Command::new("git");
    command
        .args([
            "-c",
            "core.symlinks=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    let out = command.stderr(Stdio::piped()).output().map_err(|e| {
        let message = format!("git is needed to read registries, and did not start: {e}");
        Fail::usage("install.no-git", message)
    })?;
    if out.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&out.stderr);
    let said = said.lines().map(str::trim).filter(|l| !l.is_empty());
    let said: Vec<&str> = said.take(3).collect();
    Err(Fail::usage(
        "install.registry-unreachable",
        format!("{what}: {}", said.join("; ")),
    ))
}

/// Copies of the registries an installation reads, each made new once.
struct Registries<'a> {
    cache: &'a Cache,
    staging: &'a Path,
    fresh: BTreeSet<String>,
}

impl Registries<'_> {
    /// The folder of a fresh copy of the registry at `address`.
    fn folder(&mut self, address: &str) -> Result<PathBuf, Fail> {
        let folder = self.cache.registry(address);
        if self.fresh.contains(address) {
            return Ok(folder);
        }
        if !runspore_build::manifest::is_registry(address) {
            let message = format!("{address:?} is not the https address of a registry");
            return Err(Fail::usage("install.registry-unreachable", message));
        }
        let at = folder.display().to_string();
        if folder.join(".git").is_dir() {
            let fetch = [
                "-C",
                &at,
                "fetch",
                "--quiet",
                "--depth",
                "1",
                "--no-tags",
                "origin",
                "HEAD",
            ];
            git(&fetch, address)?;
            git(
                &["-C", &at, "reset", "--quiet", "--hard", "FETCH_HEAD"],
                address,
            )?;
        } else {
            let copy = self.staging.join("registry").display().to_string();
            let clone = [
                "clone",
                "--quiet",
                "--depth",
                "1",
                "--no-tags",
                "--",
                address,
                &copy,
            ];
            git(&clone, address)?;
            let parent = folder.parent().unwrap_or(&folder);
            std::fs::create_dir_all(parent).map_err(unwritable(parent))?;
            let _ = std::fs::remove_dir_all(&folder);
            std::fs::rename(&copy, &folder).map_err(unwritable(&folder))?;
        }
        let about = std::fs::read(folder.join("registry.json")).unwrap_or_default();
        let about: Value = serde_json::from_slice(&about).unwrap_or_default();
        if about["format"] != registry::FORMAT {
            return Err(Fail::usage(
                "registry.invalid",
                format!(
                    "{address} is not a registry this spore reads: its registry.json has no format {:?}",
                    registry::FORMAT
                ),
            ));
        }
        self.fresh.insert(address.to_string());
        Ok(folder)
    }

    fn versions(&mut self, origin: &Origin) -> Result<Vec<Entry>, Fail> {
        let folder = self.folder(&origin.0)?;
        registry::versions(&folder, &origin.1).map_err(from_build)
    }

    /// The index entry of a locked spore.
    fn entry(&mut self, spore: &Locked) -> Result<(Entry, String), Fail> {
        let address = spore.source.trim_start_matches("registry+").to_string();
        let found = self.versions(&(address.clone(), spore.name.clone()))?;
        let version = spore.version.clone().unwrap_or_default();
        let entry = found.into_iter().find(|e| e.version.to_string() == version);
        let entry = entry.ok_or_else(|| {
            let message = format!("{address} has no {} any more", spore.title());
            Fail::usage("resolve.not-found", message)
        })?;
        Ok((entry, address))
    }
}

/// Downloads `url` into `target`, at most `bytes` of it.
fn download(url: &str, bytes: u64, target: &Path, title: &str) -> Result<(), Fail> {
    let failed = |why: String| {
        Fail::usage(
            "install.fetch-failed",
            format!("{title} could not be downloaded from {url}: {why}"),
        )
    };
    // Plain http only from this computer, which is how tests serve files.
    let here = ["http://127.0.0.1:", "http://localhost:"];
    let local = here.iter().any(|h| url.starts_with(h));
    if !url.starts_with("https://") && !local {
        return Err(failed("the address is not https".into()));
    }
    let only = if local { "=http" } else { "=https" };
    let limit = bytes.to_string();
    let target = target.display().to_string();
    let out = Command::new("curl")
        // No ~/.curlrc: it could send credentials to whoever published the spore.
        .args(["-q", "--silent", "--show-error", "--fail", "--location"])
        .args(["--max-redirs", "5", "--proto", only, "--proto-redir", only])
        .args([
            "--connect-timeout",
            "30",
            "--speed-limit",
            "1",
            "--speed-time",
            "60",
        ])
        .args(["--max-filesize", &limit, "--output", &target, "--url", url])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| {
            let message = format!("curl is needed to download spores, and did not start: {e}");
            Fail::usage("install.no-curl", message)
        })?;
    match (out.status.success(), out.status.code()) {
        (true, _) => Ok(()),
        // curl's own code for a file it could not write.
        (_, Some(23)) => Err(Fail::usage(
            "install.disk-full",
            format!("{title} could not be written to {target}: is the disk full?"),
        )),
        _ => Err(failed(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        )),
    }
}

/// A spore of the lock with its files in place: in the cache, or in staging.
struct Ready {
    /// Its artifact in staging, when the cache lacks it.
    artifact: Option<PathBuf>,
    /// The folder its files are in now.
    files: PathBuf,
    /// Whether that folder is in staging.
    staged: bool,
    /// The name and version it gives itself.
    title: String,
    needs: Vec<Needs>,
}

/// Puts a locked spore's files in place, downloading and checking what the cache lacks.
fn fetch(
    spore: &Locked,
    cache: &Cache,
    staging: &Path,
    registries: &mut Registries,
) -> Result<Ready, Fail> {
    let title = spore.title();
    let digest = spore.digest.clone().unwrap_or_default();
    let hex = hex(&digest).ok_or_else(|| {
        let message = format!("{LOCK_FILE} has no digest for {title}: run `spore install` again");
        Fail::usage("lock.invalid", message)
    })?;
    let kept = cache.artifact(hex);
    let mut bytes = std::fs::read(&kept)
        .ok()
        .filter(|b| digest::file(b) == digest);
    let mut artifact = None;
    if bytes.is_none() {
        let (found, address) = registries.entry(spore)?;
        let target = staging.join(format!("{hex}.wasm"));
        let mismatch = |what: String| {
            Fail::usage(
                "install.digest-mismatch",
                format!("{title}: {what}; nothing was installed"),
            )
        };
        if found.artifact.digest != digest {
            return Err(mismatch(format!(
                "the lock has {digest}, and {address} now says {}",
                found.artifact.digest
            )));
        }
        if found.artifact.bytes > LARGEST {
            let message = format!("{title} says it is {} bytes", found.artifact.bytes);
            return Err(Fail::usage("install.fetch-failed", message));
        }
        let url = &found.artifact.url;
        if url.contains("://") {
            download(url, found.artifact.bytes, &target, &title)?;
        } else {
            // A file the registry keeps itself, by a path that stays inside it.
            let folder = registries.folder(&address)?;
            let inside =
                runspore_types::artifact::check_path(url).is_ok() && !url.starts_with(".git/");
            let source = folder.join(url);
            let plain = source.symlink_metadata().is_ok_and(|m| m.is_file());
            if !inside || !plain {
                let message = format!("{title}: {address} has no file {url:?}");
                return Err(Fail::usage("install.fetch-failed", message));
            }
            std::fs::copy(&source, &target).map_err(unwritable(&target))?;
        }
        let read = std::fs::read(&target).map_err(unwritable(&target))?;
        if read.len() as u64 != found.artifact.bytes || digest::file(&read) != digest {
            return Err(mismatch(format!(
                "what was downloaded is {} bytes, {}, and must be {} bytes, {digest}",
                read.len(),
                digest::file(&read),
                found.artifact.bytes
            )));
        }
        (bytes, artifact) = (Some(read), Some(target));
    }
    let bytes = bytes.unwrap_or_default();
    let invalid = |why: String| Fail::usage("install.invalid-spore", format!("{title}: {why}"));
    let loaded = runspore_wasmtime::load_spore(&bytes).map_err(|e| invalid(e.to_string()))?;
    let about = &loaded.manifest;
    let needs: Vec<Needs> = (about.dependencies.iter())
        .map(|d| Needs {
            key: d.key.clone(),
            name: d.name.clone(),
            requirement: d.requirement.clone(),
            registry: d.registry.clone(),
        })
        .collect();
    let files = cache.unpacked(hex);
    let staged = !files.is_dir();
    let files = match staged {
        true => staging.join(format!("{hex}.files")),
        false => files,
    };
    if staged {
        runspore_build::spore::unpack(&loaded, &files).map_err(unwritable(&files))?;
    }
    Ok(Ready {
        artifact,
        files,
        staged,
        title: format!("{} {}", about.spore.name, about.spore.version),
        needs,
    })
}

/// Where each dependency of the spore in `root` is, when it needs `needs` and the lock
/// took `taken`, whose files `folder` finds.
fn located(
    needs: impl Iterator<Item = (String, Wanted)>,
    taken: &[Locked],
    folder: &dyn Fn(&Locked) -> Option<PathBuf>,
) -> BTreeMap<String, Located> {
    let found = needs.filter_map(|(key, wanted)| {
        let spore = lock::serving(taken, &wanted)?;
        let located = Located {
            root: folder(spore)?,
            source: spore.source.clone(),
            name: spore.name.clone(),
            version: spore.version.clone().unwrap_or_default(),
            unpacked: true,
        };
        Some((key, located))
    });
    found.collect()
}

fn wanted(needs: &Needs, by: &str) -> (String, Wanted) {
    let wanted = Wanted {
        origin: (needs.registry.clone(), needs.name.clone()),
        requirement: needs.requirement.clone(),
        by: by.to_string(),
    };
    (needs.key.clone(), wanted)
}

/// Where the spores that the project of `folder` has locked are, for a build: those the
/// cache holds. One it lacks is missing, which the build says.
pub fn installed(folder: &Path) -> Result<Installed, Fail> {
    let mut installed = Installed::new();
    // A folder with two spore roots is told about by whoever checks it.
    let Ok(Some(root)) = project::spore_root(folder) else {
        return Ok(installed);
    };
    let Some(lock) = Lock::read(&root).map_err(from_build)? else {
        return Ok(installed);
    };
    let taken = lock.taken();
    if taken.is_empty() {
        return Ok(installed);
    }
    let cache = Cache::new(folder)?;
    let at = |spore: &Locked| {
        let files = cache.unpacked(hex(spore.digest.as_ref()?)?);
        files.is_dir().then_some(files)
    };
    // A manifest with a problem is told by whoever checks it.
    let Ok(locals) = lock::locals(&root) else {
        return Ok(installed);
    };
    for (root, local) in &locals.spores {
        let needs = local.needs.clone().into_iter();
        installed.insert(root.clone(), located(needs, &taken, &at));
    }
    for spore in &taken {
        let Some(files) = at(spore) else { continue };
        let needs = needs_of(&files);
        let needs = needs.iter().map(|n| wanted(n, &spore.name));
        installed.insert(files.clone(), located(needs, &taken, &at));
    }
    Ok(installed)
}

/// What the spore unpacked in `files` needs, by its own manifest.
fn needs_of(files: &Path) -> Vec<Needs> {
    let Ok(locals) = lock::locals_unpacked(files) else {
        return Vec::new();
    };
    let own = locals.needs.into_iter();
    own.map(|(key, wanted)| Needs {
        key,
        name: wanted.origin.1,
        requirement: wanted.requirement,
        registry: wanted.origin.0,
    })
    .collect()
}

/// Asks whoever is at the terminal whether `spore` may do `asked`.
fn ask(spore: &Locked, asked: &Allowed, options: &Options) -> Result<(), Fail> {
    let mut list = format!(
        "{} from {} wants to:\n",
        spore.title(),
        &spore.source["registry+".len()..]
    );
    for (kind, items) in asked {
        let words = match kind.as_str() {
            "programs" => "run programs",
            "sockets" => "use sockets",
            "folders" => "read folders",
            "writeFolders" => "write into folders",
            "actors" => "wait for",
            other => other,
        };
        // Names come from whoever published it: shown so that none can pass for
        // something else on a terminal.
        let items = items.iter().map(|i| match i.as_str() {
            "*" if kind == "programs" => "any program, chosen when it runs".to_string(),
            "" if kind == "actors" => "anyone".to_string(),
            item => item.escape_debug().to_string(),
        });
        let items: Vec<String> = items.collect();
        list.push_str(&format!("  {words}: {}\n", items.join(", ")));
    }
    if options.yes {
        if !options.json {
            eprint!("{list}  agreed to with --yes\n");
        }
        return Ok(());
    }
    if !std::io::stdin().is_terminal() || !std::io::stderr().is_terminal() {
        let mut fail = Fail::usage(
            "install.needs-consent",
            format!("{list}Nobody is here to agree to it: run `spore install` in a terminal and commit {LOCK_FILE}, or pass --yes"),
        );
        fail.details =
            Some(json!({"spore": spore.title(), "source": spore.source, "allows": asked}));
        return Err(fail);
    }
    eprint!("{list}A program you allow can do what you can. Allow it? [y/N] ");
    let _ = std::io::stderr().flush();
    let mut answer = String::new();
    let _ = std::io::stdin().lock().read_line(&mut answer);
    match answer.trim().to_lowercase().as_str() {
        "y" | "yes" => Ok(()),
        _ => Err(Fail::usage(
            "install.refused",
            format!("{} was not allowed; nothing was installed", spore.title()),
        )),
    }
}

/// `install`: brings the project `cwd` is in up to what its manifests ask for.
pub fn install(cwd: &Path, options: &Options) -> Result<Output, Fail> {
    let root = project::spore_root(cwd)?.ok_or_else(|| {
        Fail::usage(
            "project.not-found",
            format!(
                "no project at or above {}: run `spore init`, or add a {MANIFEST_FILE}",
                cwd.display()
            ),
        )
    })?;
    let path = root.join(LOCK_FILE);
    let before = Lock::read(&root).map_err(from_build)?;
    let locals = lock::locals(&root).map_err(from_build)?;
    let wanted = locals.wanted();
    let covered = before.as_ref().filter(|lock| lock.covers(&locals));
    // With nothing from a registry, nothing is stored and no home is needed.
    let taken = if wanted.is_empty() {
        Vec::new()
    } else {
        let cache = Cache::new(cwd)?;
        // One installation at a time works on the cache, staging included, and on the
        // registries' copies.
        std::fs::create_dir_all(&cache.root).map_err(unwritable(&cache.root))?;
        let alone = cache.root.join("install.lock");
        let alone = File::create(&alone).map_err(unwritable(&alone))?;
        alone.lock().map_err(unwritable(&cache.root))?;
        let staging = Staging::new(&cache)?;
        let mut registries = Registries {
            cache: &cache,
            staging: &staging.folder,
            fresh: BTreeSet::new(),
        };
        let taken = match (covered, options.locked) {
            (Some(lock), _) => lock.taken(),
            (None, true) => return Err(outdated(&path)),
            (None, false) => choose(&wanted, before.as_ref(), &mut registries)?,
        };
        bring(
            taken,
            before.as_ref(),
            &locals,
            &cache,
            &staging.folder,
            &mut registries,
            covered.is_none(),
            options,
        )?
    };
    let after = locals.lock(&taken);
    // A project that depends on nothing needs no lock; one that has a lock keeps it true.
    let changed = match &before {
        Some(before) => before.spores != after.spores,
        None => !after.spores.is_empty(),
    };
    if changed && options.locked {
        return Err(outdated(&path));
    }
    if changed {
        write_whole(&path, after.text().as_bytes()).map_err(unwritable(&path))?;
    }
    let spores: Vec<Value> = (after.spores.iter())
        .map(|s| json!({"name": s.name, "version": s.version, "source": s.source}))
        .collect();
    let count = match spores.len() {
        1 => "1 spore".to_string(),
        n => format!("{n} spores"),
    };
    let text = match changed {
        true => format!("locked {count} in {}", path.display()),
        false => format!("{count}, nothing changed"),
    };
    Ok(Output {
        json: json!({"lock": path, "changed": changed, "spores": spores}),
        text,
        raw: None,
        stderr: String::new(),
        exit: 0,
    })
}

fn outdated(path: &Path) -> Fail {
    Fail::usage(
        "install.lock-outdated",
        format!(
            "{} does not match the manifests: run `spore install` without --locked, and commit it",
            path.display()
        ),
    )
}

/// Chooses versions anew, keeping what the lock has while it serves.
fn choose(
    wanted: &[Wanted],
    before: Option<&Lock>,
    registries: &mut Registries,
) -> Result<Vec<Locked>, Fail> {
    let kept = before.map(Lock::taken).unwrap_or_default();
    let kept: Vec<_> = (kept.iter())
        .filter_map(|spore| {
            let address = spore.source.strip_prefix("registry+")?;
            let version = spore.version.as_ref()?.parse().ok()?;
            Some(((address.to_string(), spore.name.clone()), version))
        })
        .collect();
    // The chooser speaks of builds; what a registry did wrong is kept as it was said.
    let mut failed = None;
    let chosen = registry::choose(wanted, &kept, &mut |origin| {
        registries.versions(origin).map_err(|fail| {
            failed = Some(fail);
            BuildError {
                code: "install.registry-unreachable",
                file: origin.0.clone().into(),
                message: String::new(),
            }
        })
    });
    match (chosen, failed) {
        (Ok(chosen), _) => Ok(lock::taken(&chosen, wanted)),
        (Err(_), Some(fail)) => Err(fail),
        (Err(e), None) => Err(from_build(e)),
    }
}

/// Fetches every spore of `taken`, checks each with the others in place, asks for what was
/// not agreed to, and only then moves them into the cache. Returns them with what each was
/// agreed to do. `chosen`: they were chosen anew, and not by an earlier lock.
#[allow(clippy::too_many_arguments)]
fn bring(
    mut taken: Vec<Locked>,
    before: Option<&Lock>,
    locals: &lock::Locals,
    cache: &Cache,
    staging: &Path,
    registries: &mut Registries,
    chosen: bool,
    options: &Options,
) -> Result<Vec<Locked>, Fail> {
    let mut ready: BTreeMap<String, Ready> = BTreeMap::new();
    for spore in &taken {
        let digest = spore.digest.clone().unwrap_or_default();
        if !ready.contains_key(&digest) {
            ready.insert(digest.clone(), fetch(spore, cache, staging, registries)?);
        }
        // Each is held to what it says it is, also one whose artifact is another's too.
        let mine = &ready[&digest];
        let invalid = |why: &str| {
            let message = format!("{}: {why}", spore.title());
            Err(Fail::usage("install.invalid-spore", message))
        };
        if mine.title != spore.title() {
            return invalid(&format!("its artifact holds {}", mine.title));
        }
        // Versions were chosen by what the entries say is needed.
        if chosen && registries.entry(spore)?.0.dependencies != mine.needs {
            return invalid("it needs other spores than its registry says");
        }
    }
    let at = |spore: &Locked| Some(ready.get(spore.digest.as_ref()?)?.files.clone());
    let mut machine = Machine::unpacked();
    for spore in &taken {
        let Some(mine) = spore.digest.as_ref().and_then(|d| ready.get(d)) else {
            continue;
        };
        let needs = mine.needs.iter().map(|n| wanted(n, &spore.name));
        let needs = located(needs, &taken, &at);
        machine.installed.insert(mine.files.clone(), needs);
    }
    let agreed = before.map(Lock::taken).unwrap_or_default();
    let mut asked = Vec::new();
    for spore in &mut taken {
        let title = spore.title();
        let Some(mine) = spore.digest.as_ref().and_then(|d| ready.get(d)) else {
            continue;
        };
        let invalid = |why: String| Fail::usage("install.invalid-spore", format!("{title}: {why}"));
        let checked = runspore_build::spore::check_spore(&mine.files, &machine)
            .ok_or_else(|| invalid(format!("it holds no {MANIFEST_FILE}")))?
            .map_err(|e| invalid(e.to_string()))?;
        let Some(checked) = checked.spore else {
            let codes: BTreeSet<String> = checked.report.codes().into_iter().collect();
            let codes: Vec<String> = codes.into_iter().collect();
            return Err(invalid(format!("it has problems: {}", codes.join(", "))));
        };
        // What was agreed to for this spore from this registry, whatever the version.
        let mut old = Allowed::new();
        for known in (agreed.iter()).filter(|o| o.name == spore.name && o.source == spore.source) {
            for (kind, items) in known.allows.iter().flatten() {
                old.entry(kind.clone()).or_default().extend(items.clone());
            }
        }
        let wants = checked.allows.by_kind();
        if !checked.allows.within(&old) {
            asked.push((spore.clone(), wants.clone()));
        }
        spore.allows = (!wants.is_empty()).then_some(wants);
    }
    // All is known before the first question, so that no answer is given for nothing.
    if options.locked && !asked.is_empty() {
        return Err(outdated(&locals.root.join(LOCK_FILE)));
    }
    for (spore, wants) in &asked {
        ask(spore, wants, options)?;
    }
    for (digest, ready) in &ready {
        let Some(hex) = hex(digest) else { continue };
        let moves = [
            (ready.artifact.clone(), cache.artifact(hex)),
            (
                ready.staged.then(|| ready.files.clone()),
                cache.unpacked(hex),
            ),
        ];
        for (from, to) in moves {
            let Some(from) = from else { continue };
            let parent = to.parent().unwrap_or(&to);
            std::fs::create_dir_all(parent).map_err(unwritable(parent))?;
            std::fs::rename(&from, &to).map_err(unwritable(&to))?;
        }
    }
    Ok(taken)
}
