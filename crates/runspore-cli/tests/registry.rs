//! `spore install` against a registry of this test's own (spec/spore.md §6, §7): a Git
//! repository on this computer, which Git is told stands for an `https` address.

mod common;

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use common::{run, Dir, Out, BIN};
use serde_json::{json, Value};

const OFFICIAL: &str = "https://github.com/Web-tree/runspore-registry";
const TEAM: &str = "https://registry.test/team";

/// A project, a home of its own, and two registries.
struct World {
    dir: Dir,
}

fn write(path: &Path, text: impl AsRef<[u8]>) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn workflow_dot(name: &str) -> String {
    format!(
        "digraph {name} {{\n  dialect=\"runspore/0.2\"; start=work;\n  work -> done;\n  \
         done [kind=complete];\n}}\n"
    )
}

fn settings(uses: &str) -> String {
    json!({"format": "runspore.workflow/0.2", "actions": {"work": {"use": uses}},
           "nodes": {"work": {"action": "work"}, "done": {"output": {"$get": ["nodes", "work", "output"]}}}})
    .to_string()
}

/// What a published version does: `say` prints `says` with `program`.
struct Version<'a> {
    name: &'a str,
    version: &'a str,
    program: &'a str,
    says: &'a str,
    /// Lines of `[dependencies]`.
    needs: &'a str,
}

impl World {
    fn new(name: &str) -> Self {
        let world = Self {
            dir: Dir::new(&format!("registry-{name}")),
        };
        for registry in ["official", "team"] {
            let folder = world.dir.file(registry);
            let about = json!({"format": "runspore.registry/0.1", "name": registry});
            write(&folder.join("registry.json"), about.to_string());
            world.git(registry, &["init", "--quiet", "--initial-branch=main"]);
            world.commit(registry);
        }
        write(
            &world.dir.file("app/.spore/workflows/day/workflow.dot"),
            workflow_dot("day"),
        );
        world.uses("@acme/text/say");
        world
    }

    fn uses(&self, action: &str) {
        write(
            &self.dir.file("app/.spore/workflows/day/settings.json"),
            settings(action),
        );
    }

    fn git(&self, folder: &str, args: &[&str]) {
        let status = Command::new("git")
            .current_dir(self.dir.file(folder))
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.com",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .status();
        assert!(status.unwrap().success(), "git {args:?}");
    }

    fn commit(&self, registry: &str) {
        self.git(registry, &["add", "-A"]);
        self.git(
            registry,
            &["commit", "--quiet", "--allow-empty", "-m", "change"],
        );
    }

    /// `spore` in `cwd` with its home at `home`, both in this world.
    fn command(&self, home: &str, cwd: &str, args: &[&str]) -> Command {
        let mut cmd = Command::new(BIN);
        cmd.current_dir(self.dir.file(cwd))
            .env("SPORE_HOME", self.dir.file(home))
            .env_remove("RUNSPORE_DB")
            .env_remove("RUNSPORE_FAILPOINTS")
            .env("GIT_CONFIG_COUNT", "2")
            .args(["--native-kernel", "--poll-ms", "20", "--json"])
            .args(args)
            .stdin(Stdio::null());
        for (i, (address, folder)) in [(OFFICIAL, "official"), (TEAM, "team")].iter().enumerate() {
            let here = format!("url.file://{}.insteadOf", self.dir.file(folder).display());
            cmd.env(format!("GIT_CONFIG_KEY_{i}"), here)
                .env(format!("GIT_CONFIG_VALUE_{i}"), address);
        }
        cmd
    }

    fn spore(&self, args: &[&str]) -> Out {
        run(self.command("home", "app", args))
    }

    /// Builds a version and adds it to `registry`, its artifact kept there; the entry.
    fn publish(&self, registry: &str, v: &Version) -> Value {
        let source = self.dir.file("source");
        let _ = std::fs::remove_dir_all(&source);
        let manifest = format!(
            "format = \"runspore.spore/0.1\"\n[spore]\nname = \"{}\"\nversion = \"{}\"\n\
             [exports]\nactions = [\"say\"]\nworkflows = [\"talk\"]\n[dependencies]\n{}\n",
            v.name, v.version, v.needs
        );
        write(&source.join("spore.toml"), manifest);
        let action = json!({"format": "runspore.action/0.1", "signature": {"effect": "pure"},
                            "binding": {"kind": "command", "argv": [v.program, "-c", format!("printf '{}'", v.says)]}});
        write(&source.join("actions/say/action.json"), action.to_string());
        write(
            &source.join("workflows/talk/workflow.dot"),
            workflow_dot("talk"),
        );
        write(
            &source.join("workflows/talk/settings.json"),
            settings("say"),
        );
        let out = run(self.command("author", ".", &["build", "source", "-o", "built.wasm"]));
        assert_eq!(out.code(), Some(0), "{}{}", out.stdout, out.stderr);
        let bytes = std::fs::read(self.dir.file("built.wasm")).unwrap();
        let path = format!("{}-{}.spore.wasm", v.name.replace('/', "-"), v.version);
        write(&self.dir.file(registry).join("files").join(&path), &bytes);
        let inspected = run(self.command("author", ".", &["inspect", "built.wasm"])).json();
        let needs = inspected["manifest"]["dependencies"].clone();
        let entry = json!({
            "format": "runspore.registry-entry/0.1", "name": v.name, "version": v.version,
            "artifact": {"url": format!("files/{path}"), "bytes": bytes.len(),
                         "digest": runspore_types::digest::file(&bytes)},
            "dependencies": needs, "allows": {"programs": ["nothing-at-all"]},
        });
        self.index(registry, &entry);
        entry
    }

    fn index(&self, registry: &str, entry: &Value) {
        let name = entry["name"].as_str().unwrap().trim_start_matches('@');
        let file = format!("spores/{name}/{}.json", entry["version"].as_str().unwrap());
        write(&self.dir.file(registry).join(file), entry.to_string());
        self.commit(registry);
    }

    fn depends(&self, lines: &str) {
        let manifest = format!(
            "format = \"runspore.spore/0.1\"\n[dependencies]\n{lines}\n[registries]\nteam = \"{TEAM}\"\n"
        );
        write(&self.dir.file("app/.spore/spore.toml"), manifest);
    }

    fn lock(&self) -> String {
        std::fs::read_to_string(self.dir.file("app/.spore/spore.lock")).unwrap_or_default()
    }

    /// The artifacts and unpacked spores a home holds.
    fn cached(&self, home: &str) -> Vec<PathBuf> {
        let mut found = Vec::new();
        for kind in ["spores/sha256", "unpacked/sha256"] {
            let folder = self.dir.file(home).join("cache").join(kind);
            let files = std::fs::read_dir(folder).into_iter().flatten().flatten();
            found.extend(files.map(|f| f.path()));
        }
        found.sort();
        found
    }

    /// What the one step of the workflow `name` prints.
    fn says(&self, name: &str) -> Value {
        let out = self.spore(&["run", name]);
        assert_eq!(out.code(), Some(0), "{}{}", out.stdout, out.stderr);
        out.json()["result"]["output"]["stdout"].clone()
    }
}

fn code(out: &Out) -> String {
    let code = out.json()["error"]["code"].clone();
    code.as_str().unwrap_or(&out.stdout).to_string()
}

fn ok(out: Out) -> Value {
    assert_eq!(out.code(), Some(0), "{}{}", out.stdout, out.stderr);
    out.json()
}

const TEXT: Version = Version {
    name: "@acme/text",
    version: "1.0.0",
    program: "sh",
    says: "one",
    needs: "",
};

#[test]
fn what_is_installed_is_used_kept_and_never_fetched_again() {
    let world = World::new("use");
    world.publish("official", &TEXT);
    world.depends("\"@acme/text\" = \"1\"");
    let before = world.spore(&["validate", "day"]);
    assert!(
        before.stdout.contains("use.missing-spore"),
        "{}",
        before.stdout
    );

    assert_eq!(
        ok(world.spore(&["install", "--yes"]))["changed"],
        json!(true)
    );
    let lock = world.lock();
    assert!(lock.contains("programs = [\"sh\"]"), "{lock}");
    assert!(
        lock.contains(&format!("source = \"registry+{OFFICIAL}\"")),
        "{lock}"
    );
    assert_eq!(world.says("day"), "one");
    // A workflow it exports is named with it, and one it does not is refused.
    assert_eq!(world.says("@acme/text/talk"), "one");
    assert_eq!(
        code(&world.spore(&["start", "@acme/text/other"])),
        "workflow.not-exported"
    );

    // The lock is enough: no registry is read again, and nothing asked.
    std::fs::rename(world.dir.file("official"), world.dir.file("gone")).unwrap();
    assert_eq!(ok(world.spore(&["install"]))["changed"], json!(false));
    let _ = std::fs::remove_dir_all(world.dir.file("home/cache/unpacked"));
    assert_eq!(
        ok(world.spore(&["install", "--locked"]))["changed"],
        json!(false)
    );
    assert_eq!(world.says("day"), "one");
    assert_eq!(world.lock(), lock);
}

/// What a spore may do is asked once, from what it holds and not from what its registry
/// says; the answer is the project's, and an update that wants more asks again.
#[test]
fn what_a_spore_may_do_is_asked_once_and_again_when_it_grows() {
    let world = World::new("ask");
    world.publish("official", &TEXT);
    world.depends("\"@acme/text\" = \"1\"");
    let asked = world.spore(&["install"]);
    assert_eq!(
        (asked.code(), code(&asked).as_str()),
        (Some(2), "install.needs-consent")
    );
    let details = asked.json()["error"]["details"].clone();
    assert_eq!(details["allows"], json!({"programs": ["sh"]}));
    assert_eq!(
        (world.lock(), world.cached("home")),
        (String::new(), vec![])
    );
    ok(world.spore(&["install", "--yes"]));

    // A teammate, and CI, with the lock: nothing to ask.
    let other = run(world.command("teammate", "app", &["install", "--locked"]));
    assert_eq!(ok(other)["changed"], json!(false));
    assert_eq!(world.cached("teammate").len(), 2);

    // A newer version that does no more is taken without a question, one that does is not.
    world.publish(
        "official",
        &Version {
            version: "1.1.0",
            says: "two",
            ..TEXT
        },
    );
    world.depends("\"@acme/text\" = \"1.1\"");
    ok(world.spore(&["install"]));
    assert_eq!(world.says("day"), "two");
    world.publish(
        "official",
        &Version {
            version: "1.2.0",
            program: "bash",
            ..TEXT
        },
    );
    world.depends("\"@acme/text\" = \"1.2\"");
    let lock = world.lock();
    assert_eq!(code(&world.spore(&["install"])), "install.needs-consent");
    assert_eq!(world.lock(), lock);
    ok(world.spore(&["install", "--yes"]));
    assert!(
        world.lock().contains("programs = [\"bash\"]"),
        "{}",
        world.lock()
    );
}

#[test]
fn a_failure_leaves_the_lock_and_the_cache_as_they_were() {
    let world = World::new("fail");
    let good = world.publish("official", &TEXT);
    world.depends("\"@acme/text\" = \"1\"");
    let other = world.publish(
        "official",
        &Version {
            name: "@acme/other",
            says: "other",
            ..TEXT
        },
    );
    // A port that was free a moment ago: a connection to it is refused at once.
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let nobody = format!("http://{}/x", port.local_addr().unwrap());
    drop(port);
    let artifact = |change: &dyn Fn(&mut Value)| {
        let mut entry = good.clone();
        change(&mut entry);
        world.index("official", &entry);
        let out = world.spore(&["install", "--yes"]);
        assert_eq!(out.code(), Some(2), "{}{}", out.stdout, out.stderr);
        assert_eq!(
            (world.lock(), world.cached("home")),
            (String::new(), vec![]),
            "{}",
            out.stdout
        );
        code(&out)
    };
    assert_eq!(
        artifact(&|e| e["artifact"]["url"] = json!("files/none")),
        "install.fetch-failed"
    );
    assert_eq!(
        artifact(&|e| e["artifact"]["url"] = json!("../app/.spore/spore.toml")),
        "install.fetch-failed"
    );
    assert_eq!(
        artifact(&|e| e["artifact"]["url"] = json!("http://example.com/x")),
        "install.fetch-failed"
    );
    assert_eq!(
        artifact(&|e| e["artifact"]["url"] = json!(nobody)),
        "install.fetch-failed"
    );
    assert_eq!(
        artifact(&|e| e["artifact"]["bytes"] = json!(1)),
        "install.digest-mismatch"
    );
    let zeros = format!("sha256:{}", "0".repeat(64));
    assert_eq!(
        artifact(&|e| e["artifact"]["digest"] = json!(zeros)),
        "install.digest-mismatch"
    );
    // The right bytes of another spore, and an entry that hides what the spore needs.
    assert_eq!(
        artifact(&|e| e["artifact"] = other["artifact"].clone()),
        "install.invalid-spore"
    );
    let hidden = json!([{"key": "@acme/other", "name": "@acme/other", "requirement": "1", "registry": OFFICIAL}]);
    assert_eq!(
        artifact(&|e| e["dependencies"] = hidden.clone()),
        "install.invalid-spore"
    );
    assert_eq!(
        artifact(&|e| e["format"] = json!("other")),
        "registry.invalid"
    );

    std::fs::rename(world.dir.file("official"), world.dir.file("gone")).unwrap();
    assert_eq!(
        code(&world.spore(&["install", "--yes"])),
        "install.registry-unreachable"
    );
    assert_eq!(
        (world.lock(), world.cached("home")),
        (String::new(), vec![])
    );
    let staging = world.dir.file("home/cache/staging");
    assert_eq!(std::fs::read_dir(staging).unwrap().count(), 0);
}

/// Killed while it writes, as by a full disk's limit or a person: what was there stays, and
/// the next installation works and clears up.
#[test]
fn an_installation_that_is_killed_leaves_nothing_behind_that_counts() {
    let world = World::new("killed");
    world.publish("official", &TEXT);
    world.depends("\"@acme/text\" = \"1\"");
    // A file may grow to one block: copying the artifact into staging is the end of it.
    let spore = world.command("home", "app", &["install", "--yes"]);
    let mut limited = Command::new("sh");
    limited
        .args(["-c", "ulimit -f 1; exec \"$0\" \"$@\"", BIN])
        .args(spore.get_args())
        .current_dir(world.dir.file("app"))
        .envs(spore.get_envs().filter_map(|(k, v)| Some((k, v?))));
    let out = limited.output().unwrap();
    assert!(!out.status.success());
    assert_eq!(
        (world.lock(), world.cached("home")),
        (String::new(), vec![])
    );
    ok(world.spore(&["install", "--yes"]));
    assert_eq!(world.says("day"), "one");
    let staging = world.dir.file("home/cache/staging");
    assert_eq!(std::fs::read_dir(staging).unwrap().count(), 0);
}

#[test]
fn only_the_registry_a_dependency_names_is_asked() {
    let world = World::new("named");
    world.publish(
        "official",
        &Version {
            version: "9.0.0",
            says: "official",
            ..TEXT
        },
    );
    world.publish(
        "team",
        &Version {
            says: "team",
            ..TEXT
        },
    );
    world.depends("\"@acme/text\" = { version = \">=1\", registry = \"team\" }");
    ok(world.spore(&["install", "--yes"]));
    assert_eq!(world.says("day"), "team");
    assert!(!world.lock().contains(OFFICIAL));
    // What one registry lacks is not looked for in another.
    world.depends("\"@acme/more\" = { version = \"1\", registry = \"team\" }");
    world.publish(
        "official",
        &Version {
            name: "@acme/more",
            ..TEXT
        },
    );
    let missing = world.spore(&["install", "--yes"]);
    assert_eq!(code(&missing), "resolve.not-found");
    assert!(!missing.stdout.contains(OFFICIAL), "{}", missing.stdout);
}

/// Two spores need a third, each in its own range, and the project another track of it.
#[test]
fn what_spores_need_in_turn_is_installed_and_each_gets_its_own() {
    let world = World::new("turn");
    for version in ["1.0.0", "1.4.0", "1.9.0", "2.0.0"] {
        world.publish(
            "official",
            &Version {
                version,
                says: version,
                ..TEXT
            },
        );
    }
    // Built by an author who has the dependency beside the spore.
    let text = "\"@acme/text\" = { version = \"REQ\", path = \"text\" }";
    let uses_text = |name: &'static str, requirement: &str| {
        let needs = text.replace("REQ", requirement);
        let source = world.dir.file("source");
        let _ = std::fs::remove_dir_all(&source);
        write(
            &source.join("text/spore.toml"),
            "format = \"runspore.spore/0.1\"\n[spore]\nname = \"@acme/text\"\n[exports]\nactions = [\"say\"]\n",
        );
        let action = json!({"format": "runspore.action/0.1", "signature": {"effect": "pure"},
                            "binding": {"kind": "command", "argv": ["sh"]}});
        write(
            &source.join("text/actions/say/action.json"),
            action.to_string(),
        );
        let manifest = format!(
            "format = \"runspore.spore/0.1\"\n[spore]\nname = \"{name}\"\nversion = \"1.0.0\"\n\
             [exports]\nworkflows = [\"talk\"]\n[dependencies]\n{needs}\n"
        );
        write(&source.join("spore.toml"), manifest);
        write(
            &source.join("workflows/talk/workflow.dot"),
            workflow_dot("talk"),
        );
        write(
            &source.join("workflows/talk/settings.json"),
            settings("@acme/text/say"),
        );
        ok(run(world.command(
            "author",
            ".",
            &["build", "source", "-o", "built.wasm"],
        )));
        let bytes = std::fs::read(world.dir.file("built.wasm")).unwrap();
        let path = format!("{}.wasm", name.replace('/', "-"));
        write(&world.dir.file("official/files").join(&path), &bytes);
        world.index(
            "official",
            &json!({
                "format": "runspore.registry-entry/0.1", "name": name, "version": "1.0.0",
                "artifact": {"url": format!("files/{path}"), "bytes": bytes.len(),
                             "digest": runspore_types::digest::file(&bytes)},
                "dependencies": [{"key": "@acme/text", "name": "@acme/text",
                                  "requirement": requirement, "registry": OFFICIAL}],
            }),
        );
    };
    uses_text("@acme/low", "<1.9");
    uses_text("@acme/high", "^1.2");
    world.depends("\"@acme/low\" = \"1\"\n\"@acme/high\" = \"1\"\n\"@acme/text\" = \"2\"");
    ok(world.spore(&["install", "--yes"]));
    let lock = world.lock();
    assert!(
        lock.contains("version = \"1.4.0\"") && lock.contains("version = \"2.0.0\""),
        "{lock}"
    );
    assert!(!lock.contains("version = \"1.9.0\""), "{lock}");
    assert_eq!(world.says("@acme/low/talk"), "1.4.0");
    assert_eq!(world.says("@acme/high/talk"), "1.4.0");
    assert_eq!(world.says("day"), "2.0.0");

    world.depends("\"@acme/low\" = \"1\"\n\"@acme/text\" = \"=1.9.0\"");
    let refused = world.spore(&["install", "--yes"]);
    assert_eq!(code(&refused), "resolve.conflict");
    assert!(
        refused.stdout.contains("@acme/low 1.0.0"),
        "{}",
        refused.stdout
    );
    assert_eq!(world.lock(), lock);
}

/// An artifact elsewhere than in the registry comes over HTTP, here from this computer.
#[test]
fn an_artifact_is_downloaded_from_where_its_entry_says() {
    let world = World::new("http");
    let mut entry = world.publish("official", &TEXT);
    let bytes = std::fs::read(world.dir.file("built.wasm")).unwrap();
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    entry["artifact"]["url"] = json!(format!("http://127.0.0.1:{port}/text.wasm"));
    world.index("official", &entry);
    let served = std::thread::spawn(move || {
        let (mut stream, _) = server.accept().unwrap();
        let mut request = [0; 2048];
        let read = stream.read(&mut request).unwrap();
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            bytes.len()
        );
        stream.write_all(head.as_bytes()).unwrap();
        stream.write_all(&bytes).unwrap();
        String::from_utf8_lossy(&request[..read]).into_owned()
    });
    world.depends("\"@acme/text\" = \"1\"");
    ok(world.spore(&["install", "--yes"]));
    assert!(served.join().unwrap().starts_with("GET /text.wasm "));
    assert_eq!(world.says("day"), "one");
}

/// One artifact under two names: each name is held to what the artifact says it is.
#[test]
fn a_spore_cannot_pass_under_another_s_name() {
    let world = World::new("alias");
    let mut entry = world.publish("official", &TEXT);
    entry["name"] = json!("@acme/alias");
    world.index("official", &entry);
    // First alone, then beside the spore whose artifact it is, already checked.
    for lines in [
        "\"@acme/alias\" = \"1\"",
        "\"@acme/alias\" = \"1\"\n\"@acme/text\" = \"1\"",
    ] {
        world.depends(lines);
        let out = world.spore(&["install", "--yes"]);
        assert_eq!(code(&out), "install.invalid-spore", "{lines}");
        assert!(
            out.stdout.contains("its artifact holds @acme/text 1.0.0"),
            "{}",
            out.stdout
        );
    }
}

/// An artifact leaves out a folder its files only pass through; so does what is installed.
#[test]
fn an_installed_spore_is_read_as_it_was_built() {
    let world = World::new("through");
    let source = world.dir.file("source");
    write(
        &source.join("spore.toml"),
        "format = \"runspore.spore/0.1\"\n[spore]\nname = \"@acme/text\"\nversion = \"1.0.0\"\n[exports]\nactions = [\"say\"]\n",
    );
    let script = "cat \"$RUNSPORE_STEP_FILES/words.txt\"";
    let action = json!({"format": "runspore.action/0.1", "signature": {"effect": "pure"},
                        "binding": {"kind": "command", "argv": ["sh", "-c", script], "assets": ["unused/../words.txt"]}});
    write(&source.join("actions/say/action.json"), action.to_string());
    write(&source.join("actions/say/words.txt"), "through");
    std::fs::create_dir(source.join("actions/say/unused")).unwrap();
    ok(run(world.command(
        "author",
        ".",
        &["build", "source", "-o", "built.wasm"],
    )));
    let bytes = std::fs::read(world.dir.file("built.wasm")).unwrap();
    write(&world.dir.file("official/files/text.wasm"), &bytes);
    world.index(
        "official",
        &json!({
            "format": "runspore.registry-entry/0.1", "name": "@acme/text", "version": "1.0.0",
            "artifact": {"url": "files/text.wasm", "bytes": bytes.len(),
                         "digest": runspore_types::digest::file(&bytes)},
        }),
    );
    world.depends("\"@acme/text\" = \"1\"");
    ok(world.spore(&["install", "--yes"]));
    assert_eq!(world.says("day"), "through");
}

#[test]
fn installations_at_the_same_time_all_work() {
    let world = World::new("together");
    world.publish("official", &TEXT);
    world.depends("\"@acme/text\" = \"1\"");
    let start = |_| {
        let mut cmd = world.command("home", "app", &["install", "--yes"]);
        cmd.stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let running: Vec<_> = (0..6).map(start).collect();
    for child in running {
        let out = child.wait_with_output().unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success(),
            "{said}{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    assert_eq!(world.cached("home").len(), 2);
    assert_eq!(world.says("day"), "one");
}
