//! `action.json`, a shared action: a signature plus a binding (docs/design/c23). Its
//! checks are the ones an action in `settings.json` gets: the file is read as the
//! settings of a workflow with that one action, and what the checks find is moved back
//! to where it is in `action.json`.

use std::path::Path;

use serde_json::{json, Map, Value};

use crate::closure::Closure;
use crate::diagnostic::{pointer, steps, Arg, At, Diagnostic, Edit, Fix, Found, Phase};
use crate::dot::Dialect;
use crate::link::{Links, Shared, Stack};
use crate::manifest::ACTION_FILE;
use crate::near::closest;
use crate::report::Report;
use crate::settings::Broken;
use crate::spans::Spans;
use crate::{canonical, checks, BuildError, EntryKind, File, Machine, DOT_FILE};

/// The format of this version.
pub const FORMAT: &str = "runspore.action/0.1";

const TOP: [&str; 4] = ["$schema", "format", "signature", "binding"];
/// The signature's fields. The first two are an action's own in `settings.json` too.
const SIGNATURE: [&str; 5] = [
    "effect",
    "outcomes",
    "inputSchema",
    "paramsSchema",
    "outputSchemas",
];
/// The signature's fields that the stand-in action holds.
const SHARED: [&str; 2] = ["effect", "outcomes"];

/// Where the schema is published.
pub const SCHEMA_ADDRESS: &str =
    "https://raw.githubusercontent.com/Web-tree/runspore/main/spec/action.schema.json";

/// The schema as the file `spec/action.schema.json` holds it: the settings' schema of an
/// action, with the signature's fields in a part of their own.
pub fn schema_text() -> String {
    let settings = crate::settings::schema();
    let mut defs = settings["$defs"].as_object().cloned().unwrap_or_default();
    let mut binding = defs.remove("Action").unwrap_or_default();
    let mut signature = Map::new();
    for field in SHARED {
        if let Some(schema) = binding["properties"]
            .as_object_mut()
            .and_then(|p| p.remove(field))
        {
            signature.insert(field.to_string(), schema);
        }
    }
    // A `workflow` binding runs the folder's own workflow, so it names none.
    if let Some(properties) = binding["properties"].as_object_mut() {
        properties.remove("workflow");
    }
    if let Some(rules) = binding["allOf"].as_array_mut() {
        rules.retain(|r| r.pointer("/if/properties/kind/const") != Some(&json!("workflow")));
    }
    binding["required"] = json!(["kind"]);
    binding["description"] = json!("How the action runs.");
    for (field, about) in [
        ("inputSchema", "The input it accepts; any without one."),
        (
            "paramsSchema",
            "The node parameters it accepts; any without one.",
        ),
    ] {
        signature.insert(
            field.to_string(),
            json!({"$ref": "#/$defs/SchemaOrFile", "description": about}),
        );
    }
    signature.insert(
        "outputSchemas".to_string(),
        json!({"type": "object", "additionalProperties": {"$ref": "#/$defs/SchemaOrFile"},
               "description": "By outcome, the output it gives; any for an outcome with none."}),
    );
    // Only what the two parts reach.
    for unused in [
        "Failure",
        "Format",
        "Limits",
        "LoopLimit",
        "OnIntervention",
        "Signal",
        "Step",
    ] {
        defs.remove(unused);
    }
    let schema = json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": SCHEMA_ADDRESS,
        "title": "Runspore action (action.json)",
        "description": "A shared action: what callers check against, and how it runs.",
        "type": "object",
        "required": ["format", "signature", "binding"],
        "additionalProperties": false,
        "properties": {
            "$schema": {"type": "string"},
            "format": {"const": FORMAT},
            "signature": {
                "type": "object",
                "description": "What callers check against.",
                "required": ["effect"],
                "additionalProperties": false,
                "properties": signature,
            },
            "binding": binding,
        },
        "$defs": defs,
    });
    let mut text = serde_json::to_string_pretty(&schema).expect("a schema serializes");
    text.push('\n');
    text
}

/// What checking an action folder gives.
#[derive(Debug)]
pub struct CheckedAction {
    /// With a `workflow` binding, the workflow's report is below it.
    pub report: Report,
    /// The action, ready to link, when nothing is wrong with it.
    pub shared: Option<Shared>,
}

/// Checks the action folder `folder`, whose `action.json` is there.
pub fn check(folder: &Path, machine: &Machine) -> Result<CheckedAction, BuildError> {
    let here = folder
        .canonicalize()
        .unwrap_or_else(|_| folder.to_path_buf());
    check_in(folder, machine, &Stack::at(folder).with(here))
}

/// [`check`], while the actions of `stack`, this one the last, are being linked.
pub(crate) fn check_in(
    folder: &Path,
    machine: &Machine,
    stack: &Stack,
) -> Result<CheckedAction, BuildError> {
    crate::action_stays_inside(folder, folder)?;
    let text = crate::read_file(&folder.join(ACTION_FILE))?;
    let name = crate::folder_name(folder);
    let parsed: Result<Value, serde_json::Error> = serde_json::from_str(&text);
    let mut found = Found::default();
    found.phase(Phase::Settings);
    let spans = parsed
        .as_ref()
        .ok()
        .map(|_| Spans::scan(&text, canonical::MAX_DEPTH));
    let (mut workflow, mut shared) = (None, None);
    match (&parsed, &spans) {
        (Ok(value), Some(spans)) => {
            if value.is_object() {
                // What JSON allows and the package does not, such as a key given twice, is
                // looked for in the file itself: the stand-in below cannot show it.
                let (closure, links) = (Closure::default(), Links::default());
                let mut checks = checks::Checks::new(
                    folder, "", None, value, spans, &text, &mut found, machine, &closure, None,
                    &links,
                );
                checks.canonical();
                let broken = checks.broken;
                shape(value, &mut found);
                let bound = binding(
                    folder, &name, value, spans, &text, machine, broken, stack, &mut found,
                )?;
                (workflow, shared) = bound;
            } else {
                found.push(
                    Diagnostic::new("settings.not-object", At::value(""))
                        .arg("value", Arg::Input(String::new())),
                );
            }
        }
        _ => {
            if let Err(e) = &parsed {
                let (line, col) = crate::json_error_spot(&text, e);
                found.push(Diagnostic::new(
                    "settings.not-json",
                    At::settings_text(line, col, 1),
                ));
            }
        }
    }
    if let Some(shared) = &mut shared {
        shared.files.push(File {
            path: ACTION_FILE.to_string(),
            kind: EntryKind::Source,
            owner: None,
            executable: false,
            bytes: text.clone().into_bytes(),
            step_path: None,
            origin: folder.join(ACTION_FILE),
            foreign: false,
        });
        shared.files.sort_by(|a, b| a.path.cmp(&b.path));
    }
    let mut report = Report::new(
        folder.display().to_string(),
        name,
        String::new(),
        text,
        parsed.ok(),
        spans,
        found.list,
    )
    .of_file(ACTION_FILE);
    if let Some(workflow) = workflow {
        report.add_child("", workflow);
    }
    let shared = shared.filter(|_| report.problems() == 0);
    Ok(CheckedAction { report, shared })
}

/// The file's own shape: its format, and its parts with their keys.
fn shape(value: &Value, found: &mut Found) {
    match value.get("format") {
        None => found.push(
            Diagnostic::new("shared-action.no-format", At::value("")).fix(Fix::safe(vec![
                Edit::Set {
                    at: "/format".into(),
                    value: json!(FORMAT),
                },
            ])),
        ),
        Some(format) if format != FORMAT => found.push(
            Diagnostic::new("shared-action.unknown-format", At::value("/format"))
                .arg("format", Arg::Input("/format".into())),
        ),
        Some(_) => {}
    }
    keys(value, "", &TOP, found);
    for part in ["signature", "binding"] {
        let at = pointer("", part);
        match value.get(part) {
            None => found.push(
                Diagnostic::new("settings.missing-field", At::value(""))
                    .arg("field", Arg::computed(part)),
            ),
            Some(Value::Object(_)) => {}
            Some(_) => wrong_type(&at, "an object", found),
        }
    }
    keys(value, "/signature", &SIGNATURE, found);
    schema_types(value, found);
    let binding = value.get("binding").and_then(Value::as_object);
    for key in binding.into_iter().flat_map(Map::keys) {
        if SIGNATURE.contains(&key.as_str()) {
            let at = pointer("/binding", key);
            let to = pointer("/signature", key);
            let mut d = Diagnostic::new("shared-action.misplaced", At::key(&at))
                .arg("key", Arg::Key(at.clone()));
            if value.pointer(&to).is_none() {
                d = d.fix(Fix::review(vec![
                    Edit::Remove { at: at.clone() },
                    Edit::Set {
                        at: to,
                        value: value.pointer(&at).cloned().unwrap_or_default(),
                    },
                ]));
            }
            found.push(d);
        }
    }
}

/// The signature's schemas are each an object or a file's name; the stand-in has none of
/// them.
fn schema_types(value: &Value, found: &mut Found) {
    let schema = |v: &Value| v.is_object() || v.is_string();
    let either = "a schema, or the name of a file holding one";
    for field in ["inputSchema", "paramsSchema"] {
        let at = pointer("/signature", field);
        if value.pointer(&at).is_some_and(|v| !schema(v)) {
            wrong_type(&at, either, found);
        }
    }
    let at = "/signature/outputSchemas";
    match value.pointer(at) {
        None => {}
        Some(Value::Object(schemas)) => {
            for (outcome, _) in schemas.iter().filter(|(_, v)| !schema(v)) {
                wrong_type(&pointer(at, outcome), either, found);
            }
        }
        Some(_) => wrong_type(at, "an object of schemas by outcome", found),
    }
}

fn wrong_type(at: &str, expected: &str, found: &mut Found) {
    found.push(
        Diagnostic::new("settings.wrong-type", At::value(at))
            .arg("value", Arg::Input(at.to_string()))
            .arg("place", Arg::Place(at.to_string()))
            .arg("expected", Arg::Code(expected.to_string()))
            .arg("actual", Arg::Code("another type".to_string())),
    );
}

/// Reports the keys of the object at `at` that are not in `allowed`. A binding's
/// field written in the signature is misplaced, like the other way round.
fn keys(value: &Value, at: &str, allowed: &[&str], found: &mut Found) {
    let object = value.pointer(at).and_then(Value::as_object);
    for key in object.into_iter().flat_map(Map::keys) {
        if allowed.contains(&key.as_str()) {
            continue;
        }
        let child = pointer(at, key);
        let near = closest(key, allowed.iter().copied());
        let d = match near {
            Some(near) => Diagnostic::new("settings.typo-key", At::key(&child)).fix(
                Fix::review(vec![Edit::Rename {
                    at: child.clone(),
                    to: near.to_string(),
                }])
                .arg("closest", Arg::computed(near)),
            ),
            None => Diagnostic::new("settings.unknown-key", At::key(&child)).fix(
                Fix::review(vec![Edit::Remove { at: child.clone() }])
                    .arg("allowed", Arg::computed(allowed.to_vec())),
            ),
        };
        found.push(
            d.arg("key", Arg::Key(child.clone()))
                .arg("place", Arg::Place(at.to_string())),
        );
    }
}

/// The binding with the signature it implements: the report of the workflow a `workflow`
/// binding runs, and the action as a build links it.
#[allow(clippy::too_many_arguments)]
fn binding(
    folder: &Path,
    name: &str,
    value: &Value,
    spans: &Spans,
    text: &str,
    machine: &Machine,
    broken: Broken,
    stack: &Stack,
    found: &mut Found,
) -> Result<(Option<Report>, Option<Shared>), BuildError> {
    let empty = Map::new();
    let part = |at: &str| value.get(at).and_then(Value::as_object).unwrap_or(&empty);
    let (signature, bound) = (part("signature"), part("binding"));
    if bound.is_empty() && value.get("binding").is_none() {
        return Ok((None, None));
    }
    if bound.get("kind").and_then(Value::as_str) == Some("workflow") {
        return workflow(folder, value, machine, stack, found);
    }
    if bound.get("kind").and_then(Value::as_str) == Some("native") {
        found.push(
            Diagnostic::new("shared-action.native", At::value("/binding/kind"))
                .arg("kind", Arg::Input("/binding/kind".into())),
        );
        return Ok((None, None));
    }
    // The stand-in: the binding, with the signature's `effect` and `outcomes`.
    let mut action: Map<String, Value> = bound
        .iter()
        .filter(|(k, _)| !SIGNATURE.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    for field in SHARED {
        if let Some(v) = signature.get(field) {
            action.insert(field.to_string(), v.clone());
        }
    }
    let settings = json!({"format": Dialect::NEWEST.format(), "actions": {name: action}});
    let stand_in = pointer("/actions", name);
    let places = stand_in_spans(&settings, spans, &stand_in);
    let (closure, links) = (Closure::default(), Links::default());
    let mut list = Found::default();
    let mut checks = checks::Checks::new(
        folder, "", None, &settings, &places, text, &mut list, machine, &closure, None, &links,
    );
    checks.run();
    let mut files: Vec<File> = checks.files.take().into_values().collect();
    for mut d in list.list {
        // The folder's name is an export's to check (spec/spore.md M2).
        if d.code == "action.bad-name" {
            continue;
        }
        // Without a signature, or with the effect written in the binding, a missing
        // effect is the same mistake.
        let no_effect = d.code == "action.no-effect";
        if no_effect && (value.get("signature").is_none() || bound.contains_key("effect")) {
            continue;
        }
        d.move_pointers(&|at: &str| moved(at, &stand_in));
        if no_effect {
            d.at = At::key("/signature");
        }
        found.push(d);
    }

    let mut schemas = Found::default();
    let mut checks = checks::Checks::new(
        folder,
        "",
        None,
        value,
        spans,
        text,
        &mut schemas,
        machine,
        &closure,
        None,
        &links,
    );
    let declared: Vec<&str> = match signature.get("outcomes") {
        None => vec!["ok"],
        Some(v) => v
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect(),
    };
    checks.broken = broken;
    let packaged = checks.signature_schemas(&declared);
    files.extend(checks.files.take().into_values());
    for d in schemas.list {
        found.push(d);
    }
    let mut action = settings["actions"][name].clone();
    if let Some(action) = action.as_object_mut() {
        action.remove("assets");
    }
    let shared = Shared {
        action,
        outcomes: declared.into_iter().map(String::from).collect(),
        schemas: packaged.output,
        input_schema: packaged.input,
        params_schema: packaged.params,
        files,
        workflow: None,
    };
    Ok((None, Some(shared)))
}

/// Where each part of the stand-in settings is in the text of `action.json`.
fn stand_in_spans(settings: &Value, spans: &Spans, stand_in: &str) -> Spans {
    fn walk(value: &Value, at: &str, visit: &mut dyn FnMut(&str)) {
        visit(at);
        match value {
            Value::Object(map) => map
                .iter()
                .for_each(|(k, v)| walk(v, &pointer(at, k), visit)),
            Value::Array(list) => list
                .iter()
                .enumerate()
                .for_each(|(i, v)| walk(v, &pointer(at, &i.to_string()), visit)),
            _ => {}
        }
    }
    let mut out = Spans::default();
    walk(settings, "", &mut |at| {
        if let Some(span) = spans.get(&moved(at, stand_in)) {
            out.insert(at, span.clone());
        }
    });
    out
}

/// A place in the stand-in settings as the place in `action.json`.
fn moved(at: &str, stand_in: &str) -> String {
    let Some(rest) = at.strip_prefix(stand_in) else {
        return match at {
            "/format" => at.to_string(),
            _ => String::new(),
        };
    };
    match steps(rest).first() {
        None => "/binding".to_string(),
        Some(first) if SHARED.contains(&first.as_str()) => format!("/signature{rest}"),
        Some(_) => format!("/binding{rest}"),
    }
}

/// A `workflow` binding: the folder is a workflow folder too, which gives the outcomes
/// and schemas, so the signature holds only `effect`.
fn workflow(
    folder: &Path,
    value: &Value,
    machine: &Machine,
    stack: &Stack,
    found: &mut Found,
) -> Result<(Option<Report>, Option<Shared>), BuildError> {
    // A signature's field in the binding is misplaced, which `shape` reports.
    let members = |part: &str| {
        let object = value.pointer(part).and_then(Value::as_object);
        let keys = object.into_iter().flat_map(Map::keys).map(String::as_str);
        keys.collect::<Vec<_>>()
    };
    let signature = members("/signature").into_iter();
    let derived = signature.filter(|k| *k != "effect" && SIGNATURE.contains(k));
    let binding = members("/binding").into_iter();
    let unused = binding.filter(|k| *k != "kind" && !SIGNATURE.contains(k));
    for at in derived
        .map(|k| pointer("/signature", k))
        .chain(unused.map(|k| pointer("/binding", k)))
    {
        found.push(
            Diagnostic::new("shared-action.from-workflow", At::key(&at))
                .arg("key", Arg::Key(at.clone()))
                .fix(Fix::review(vec![Edit::Remove { at: at.clone() }])),
        );
    }
    let effect = value.pointer("/signature/effect").and_then(Value::as_str);
    match effect {
        Some("pure" | "read-only" | "idempotent" | "unsafe") => {}
        Some(_) => found.push(
            Diagnostic::new(
                "shared-action.unknown-effect",
                At::value("/signature/effect"),
            )
            .arg("effect", Arg::Input("/signature/effect".into())),
        ),
        None if value.pointer("/signature/effect").is_some() => {
            wrong_type("/signature/effect", "a string", found);
        }
        None if value.get("signature").is_some_and(Value::is_object) => found.push(
            Diagnostic::new("settings.missing-field", At::key("/signature"))
                .arg("field", Arg::computed("effect")),
        ),
        None => {}
    }
    if !folder.join(DOT_FILE).is_file() {
        found.push(Diagnostic::new(
            "shared-action.no-workflow",
            At::value("/binding/kind"),
        ));
        return Ok((None, None));
    }
    let checked = crate::check_in(folder, machine, stack)?;
    let held = checked.built.as_ref().and_then(|b| unsafe_in(&b.package));
    if let (Some(effect), Some(held)) = (effect, held) {
        if effect != "unsafe" {
            found.push(
                Diagnostic::new(
                    "shared-action.weaker-effect",
                    At::value("/signature/effect"),
                )
                .arg("effect", Arg::Input("/signature/effect".into()))
                .arg("held", Arg::computed(held))
                .fix(Fix::review(vec![Edit::Set {
                    at: "/signature/effect".into(),
                    value: json!("unsafe"),
                }])),
            );
        }
    }
    let shared = checked.built.map(|built| Shared {
        action: json!({"kind": "workflow", "effect": effect.unwrap_or("unsafe")}),
        outcomes: crate::link::endings(&built.package),
        // What the workflow promises: the host holds its run to the same schemas
        // (spec/host.md §2, Child runs).
        schemas: match built.package.get("outputSchemas") {
            Some(Value::Object(schemas)) => schemas.clone(),
            _ => Map::new(),
        },
        input_schema: built.package.get("inputSchema").cloned(),
        params_schema: None,
        files: Vec::new(),
        workflow: Some(built),
    });
    Ok((Some(checked.report), shared))
}

/// The first `unsafe` action of a package or of a workflow it runs.
fn unsafe_in(package: &Value) -> Option<String> {
    let actions = package.get("actions").and_then(Value::as_object);
    let own = actions
        .into_iter()
        .flatten()
        .find(|(_, a)| a.get("effect").and_then(Value::as_str) == Some("unsafe"))
        .map(|(id, _)| id.clone());
    let children = package.get("workflows").and_then(Value::as_object);
    own.or_else(|| {
        children
            .into_iter()
            .flat_map(Map::values)
            .find_map(unsafe_in)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str) -> Vec<(String, Option<String>)> {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("spore-action-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(ACTION_FILE), text).unwrap();
        let report = check(&dir, &Machine::examples()).unwrap().report;
        std::fs::remove_dir_all(&dir).unwrap();
        let resolved = report.resolved().into_iter();
        resolved.map(|r| (r.code, r.path)).collect()
    }

    fn one(code: &str, path: &str) -> Vec<(String, Option<String>)> {
        vec![(code.to_string(), Some(path.to_string()))]
    }

    #[test]
    fn each_mistake_is_found_once_where_it_is() {
        let file = |signature: &str, binding: &str| {
            found(&format!(
                r#"{{"format": "{FORMAT}", "signature": {signature}, "binding": {binding}}}"#
            ))
        };
        let run = r#"{"kind": "command", "argv": ["make"]}"#;
        assert_eq!(file(r#"{"effect": "pure"}"#, run), []);
        assert_eq!(file("{}", run), one("action.no-effect", "/signature"));
        assert_eq!(
            file(
                "{}",
                r#"{"kind": "command", "argv": ["make"], "effect": "pure"}"#
            ),
            one("shared-action.misplaced", "/binding/effect")
        );
        assert_eq!(
            file(r#"{"effect": "pure", "outcomes": ["failed"]}"#, run),
            one("action.reserved-outcome", "/signature/outcomes/0")
        );
        assert_eq!(
            file(
                r#"{"effect": "pure"}"#,
                r#"{"kind": "command", "argv": ["make lint"]}"#
            ),
            one("command.argv-spaces", "/binding/argv/0")
        );
        assert_eq!(
            file(r#"{"effect": "pure"}"#, r#"{"kind": "command"}"#),
            one("command.no-argv", "/binding")
        );
    }

    #[test]
    fn a_schema_is_an_object_or_a_file_name() {
        let binding = r#"{"kind": "command", "argv": ["make"]}"#;
        for (signature, path) in [
            (r#""inputSchema": 42"#, "/signature/inputSchema"),
            (r#""paramsSchema": false"#, "/signature/paramsSchema"),
            (r#""outputSchemas": []"#, "/signature/outputSchemas"),
            (
                r#""outputSchemas": {"ok": null}"#,
                "/signature/outputSchemas/ok",
            ),
        ] {
            let text = format!(
                r#"{{"format": "{FORMAT}", "signature": {{"effect": "pure", {signature}}}, "binding": {binding}}}"#
            );
            assert_eq!(
                found(&text),
                one("settings.wrong-type", path),
                "{signature}"
            );
        }
    }

    #[test]
    fn what_json_allows_and_the_package_does_not_is_refused() {
        let run = r#"{"kind": "command", "argv": ["make"]}"#;
        let codes = |text: String| -> Vec<String> {
            found(&text).into_iter().map(|(code, _)| code).collect()
        };
        for signature in [
            r#"{"effect": "unsafe", "effect": "pure"}"#,
            r#"{"effect": "pure", "inputSchema": {"type": "integer", "minimum": 1.5}}"#,
        ] {
            let text =
                format!(r#"{{"format": "{FORMAT}", "signature": {signature}, "binding": {run}}}"#);
            assert_eq!(codes(text.clone()).len(), 1, "{text}: {:?}", found(&text));
        }
        let workflow = format!(
            r#"{{"format": "{FORMAT}", "signature": {{"effect": "pure", "effect": "pure"}}, "binding": {{"kind": "workflow"}}}}"#
        );
        assert!(codes(workflow).contains(&"settings.repeated-key".to_string()));
    }

    #[test]
    fn a_missing_part_is_one_problem() {
        let text = format!(
            r#"{{"format": "{FORMAT}", "binding": {{"kind": "command", "argv": ["make"]}}}}"#
        );
        assert_eq!(found(&text), one("settings.missing-field", ""));
        let text = format!(r#"{{"format": "{FORMAT}", "signature": {{"effect": "pure"}}}}"#);
        assert_eq!(found(&text), one("settings.missing-field", ""));
    }
}
