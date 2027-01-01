//! Whether everything one schema admits, another admits too (docs/design/c23 R3, R5):
//! whether a step may narrow an action's output, and whether a new version of an action
//! still serves the callers of the old one.
//!
//! The answer is never a guess. `Yes` is proved from the two schemas; `No` comes with a
//! value that fits the one and not the other; anything else is `Unknown`.

use std::cell::Cell;

use serde_json::{json, Map, Value};

use runspore_schema::{validate, DataError, MAX_BOUND};

/// Integers the canonical domain holds: |n| ≤ 2^53 − 1.
const MAX_SAFE: i64 = (1 << 53) - 1;
/// The widest range of integers checked one by one.
const COUNTED: i64 = 256;
/// The most values tried at one place when looking for one that does not fit.
const TRIED: usize = 48;

/// How much the values tried may hold in all, in bytes or so. A schema of a few lines can
/// ask for values of gigabytes, and whoever wrote it may be a stranger.
const BUDGET: usize = 4 * 1024 * 1024;

/// What is left of [`BUDGET`].
struct Budget(Cell<usize>);

impl Budget {
    fn full() -> Self {
        Self(Cell::new(BUDGET))
    }

    /// Takes `cost`, or says that so much is not left.
    fn take(&self, cost: usize) -> bool {
        let left = self.0.get().checked_sub(cost);
        self.0.set(left.unwrap_or(self.0.get()));
        left.is_some()
    }
}

/// About how much memory `value` holds.
fn weight(value: &Value) -> usize {
    32 + match value {
        Value::String(text) => text.len(),
        Value::Array(items) => items.iter().map(weight).sum(),
        Value::Object(map) => map.iter().map(|(k, v)| k.len() + weight(v)).sum(),
        _ => 0,
    }
}

/// The answer of [`fits`].
#[derive(Debug, Clone, PartialEq)]
pub enum Fit {
    /// Every value the narrow schema admits fits the wide one.
    Yes,
    /// `value` fits the narrow schema and not the wide one, which `error` says why.
    No { value: Value, error: DataError },
    /// Neither was found out.
    Unknown,
}

/// Whether every value that fits `narrow` fits `wide`. Both are checked schemas in
/// package form.
pub fn fits(narrow: &Value, wide: &Value) -> Fit {
    if proved(narrow, wide) {
        return Fit::Yes;
    }
    for value in values(narrow, wide, &Budget::full()) {
        if !validate(narrow, &value).is_empty() {
            continue;
        }
        if let Some(error) = validate(wide, &value).into_iter().next() {
            return Fit::No { value, error };
        }
    }
    Fit::Unknown
}

fn int(schema: &Value, key: &str) -> Option<i64> {
    schema.get(key).and_then(Value::as_i64)
}

fn type_of(schema: &Value) -> Option<&str> {
    schema.get("type").and_then(Value::as_str)
}

/// The branches of an `anyOf`, else the schema itself.
fn branches(schema: &Value) -> Vec<&Value> {
    match schema.get("anyOf") {
        Some(Value::Array(list)) => list.iter().collect(),
        _ => vec![schema],
    }
}

/// The bounds of an integer, a string's length or an array's.
fn range(schema: &Value) -> (i64, i64) {
    let (low, high, least, most) = match type_of(schema) {
        Some("integer") => ("minimum", "maximum", -MAX_SAFE, MAX_SAFE),
        Some("string") => ("minLength", "maxLength", 0, i64::MAX),
        _ => ("minItems", "maxItems", 0, i64::MAX),
    };
    (
        int(schema, low).unwrap_or(least),
        int(schema, high).unwrap_or(most),
    )
}

/// Whether the schema admits every value.
fn anything(schema: &Value) -> bool {
    let words = ["description", "title"];
    schema
        .as_object()
        .is_some_and(|map| map.keys().all(|k| words.contains(&k.as_str())))
}

/// Every value the schema admits, when they are few enough to list.
fn listed(schema: &Value) -> Option<Vec<Value>> {
    let all = match (schema.get("const"), schema.get("enum"), type_of(schema)) {
        (Some(one), _, _) => vec![one.clone()],
        (_, Some(Value::Array(list)), _) => list.clone(),
        (_, _, Some("null")) => vec![Value::Null],
        (_, _, Some("boolean")) => vec![json!(false), json!(true)],
        (_, _, Some("integer")) => {
            let (low, high) = range(schema);
            if high.checked_sub(low)? >= COUNTED {
                return None;
            }
            (low..=high).map(Value::from).collect()
        }
        _ => return None,
    };
    // The other keywords beside an `enum` or a `const` still hold.
    Some(
        all.into_iter()
            .filter(|v| validate(schema, v).is_empty())
            .collect(),
    )
}

fn properties(schema: &Value) -> Map<String, Value> {
    let found = schema.get("properties").and_then(Value::as_object);
    found.cloned().unwrap_or_default()
}

fn required(schema: &Value) -> Vec<&str> {
    let found = schema.get("required").and_then(Value::as_array);
    found
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

fn closed(schema: &Value) -> bool {
    schema.get("additionalProperties") == Some(&Value::Bool(false))
}

/// Whether the keywords alone show that `narrow` admits nothing `wide` does not.
fn proved(narrow: &Value, wide: &Value) -> bool {
    if anything(wide) {
        return true;
    }
    if let Some(all) = listed(narrow) {
        return all.iter().all(|v| validate(wide, v).is_empty());
    }
    if narrow.get("anyOf").is_some() {
        return branches(narrow).iter().all(|b| proved(b, wide));
    }
    if wide.get("anyOf").is_some() {
        return branches(wide).iter().any(|b| proved(narrow, b));
    }
    if listed(wide).is_some() || type_of(narrow).is_none() || type_of(narrow) != type_of(wide) {
        return false;
    }
    let ((low, high), (least, most)) = (range(narrow), range(wide));
    match type_of(narrow) {
        Some("integer" | "string") => least <= low && high <= most,
        Some("array") => {
            let any = json!({});
            let item = |schema: &Value| schema.get("items").unwrap_or(&any).clone();
            least <= low && high <= most && (high == 0 || proved(&item(narrow), &item(wide)))
        }
        Some("object") => {
            let (has, wants) = (properties(narrow), properties(wide));
            let given = required(narrow);
            let keys_fit =
                !closed(wide) || (closed(narrow) && has.keys().all(|k| wants.contains_key(k)));
            keys_fit
                && required(wide).iter().all(|k| given.contains(k))
                && wants.iter().all(|(key, want)| match has.get(key) {
                    Some(schema) => proved(schema, want),
                    // A key the narrow schema does not name may hold anything.
                    None => closed(narrow) || anything(want),
                })
        }
        _ => false,
    }
}

/// Values of `narrow` at the places where `wide` is most likely to refuse one: each
/// bound and the step past the other's, a key left out, a key added.
fn values(narrow: &Value, wide: &Value, budget: &Budget) -> Vec<Value> {
    let mut found = Vec::new();
    for narrow in branches(narrow) {
        for wide in branches(wide) {
            if found.len() >= TRIED {
                return found;
            }
            for value in simple(narrow, wide, budget) {
                if found.len() < TRIED && !found.contains(&value) {
                    found.push(value);
                }
            }
        }
    }
    found
}

/// Each value is paid for before it is made.
fn simple(narrow: &Value, wide: &Value, budget: &Budget) -> Vec<Value> {
    if let Some(mut all) = listed(narrow) {
        all.retain(|v| budget.take(weight(v)));
        return all;
    }
    let ((low, high), (least, most)) = (range(narrow), range(wide));
    let at = |n: i64| n.clamp(low, high);
    match type_of(narrow) {
        Some("integer") => {
            let same = type_of(wide) == Some("integer");
            let past = if same { (least - 1, most + 1) } else { (0, 0) };
            [past.0, past.1, 0, low, high]
                .map(|n| json!(at(n)))
                .to_vec()
        }
        Some("string") => sizes(narrow, wide)
            .into_iter()
            .filter(|n| budget.take(32 + n))
            .map(|n| json!("x".repeat(n)))
            .collect(),
        Some("array") => {
            let any = json!({});
            let item = |schema: &Value| schema.get("items").unwrap_or(&any).clone();
            let items = values(&item(narrow), &item(wide), budget);
            let fill = |n: usize, v: &Value| {
                let cost = weight(v).saturating_mul(n).saturating_add(32);
                budget.take(cost).then(|| Value::Array(vec![v.clone(); n]))
            };
            let mut out = Vec::new();
            for n in sizes(narrow, wide) {
                match items.first() {
                    Some(v) => out.extend(fill(n, v)),
                    None if n == 0 => out.push(json!([])),
                    None => {}
                }
            }
            if high > 0 {
                let n = usize::try_from(low.max(1)).unwrap_or(1);
                out.extend(items.iter().filter_map(|v| fill(n, v)));
            }
            out
        }
        Some("object") => objects(narrow, wide, budget),
        _ => vec![
            Value::Null,
            json!(true),
            json!(0),
            json!(""),
            json!([]),
            json!({}),
        ],
    }
}

/// Lengths `narrow` allows, near its own bounds and just past `wide`'s. None is large
/// unless a bound is.
fn sizes(narrow: &Value, wide: &Value) -> Vec<usize> {
    let (low, high) = range(narrow);
    let mut sizes = vec![low, (low + 1).min(high)];
    if type_of(wide) == type_of(narrow) {
        let (least, most) = range(wide);
        sizes.push((least - 1).clamp(low, high));
        sizes.push(most.saturating_add(1).clamp(low, high));
    }
    if high <= MAX_BOUND {
        sizes.push(high);
    }
    sizes.retain(|n| *n <= MAX_BOUND + 1);
    sizes.sort_unstable();
    sizes.dedup();
    sizes
        .into_iter()
        .filter_map(|n| usize::try_from(n).ok())
        .collect()
}

fn objects(narrow: &Value, wide: &Value, budget: &Budget) -> Vec<Value> {
    let (has, wants) = (properties(narrow), properties(wide));
    let any = json!({});
    let given = required(narrow);
    let choices: Vec<(&String, Vec<Value>)> = has
        .iter()
        .map(|(key, schema)| (key, values(schema, wants.get(key).unwrap_or(&any), budget)))
        .collect();
    let mut base = Map::new();
    for (key, values) in &choices {
        if given.contains(&key.as_str()) {
            match values.first() {
                Some(v) => base.insert((*key).clone(), v.clone()),
                None => return Vec::new(),
            };
        }
    }
    let held = weight(&Value::Object(base.clone()));
    let with = |key: &str, value: &Value| {
        let cost = held + key.len() + weight(value);
        budget.take(cost).then(|| {
            let mut object = base.clone();
            object.insert(key.to_string(), value.clone());
            Value::Object(object)
        })
    };
    let mut out = vec![Value::Object(base.clone())];
    for (key, values) in &choices {
        out.extend(values.iter().filter_map(|v| with(key, v)));
    }
    if !closed(narrow) {
        for (key, want) in wants.iter().filter(|(key, _)| !has.contains_key(*key)) {
            out.extend(
                values(&any, want, budget)
                    .iter()
                    .filter_map(|v| with(key, v)),
            );
        }
        let mut extra = "extra".to_string();
        while has.contains_key(&extra) || wants.contains_key(&extra) {
            extra.push('_');
        }
        out.extend(with(&extra, &Value::Null));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(properties: Value, required: Value) -> Value {
        json!({"type": "object", "properties": properties, "required": required})
    }

    #[test]
    fn what_fits_is_proved() {
        let text = json!({"type": "string"});
        for (narrow, wide) in [
            (json!({"type": "string", "maxLength": 5}), text.clone()),
            (
                json!({"enum": ["a", "b"]}),
                json!({"enum": ["b", "a", "c"]}),
            ),
            (
                json!({"const": 3}),
                json!({"type": "integer", "maximum": 3}),
            ),
            (
                json!({"type": "integer", "minimum": 1, "maximum": 3}),
                json!({"enum": [1, 2, 3]}),
            ),
            (
                text.clone(),
                json!({"anyOf": [{"type": "null"}, {"type": "string"}]}),
            ),
            (
                json!({"anyOf": [{"type": "null"}, {"const": "a"}]}),
                json!({"anyOf": [{"type": "string"}, {"type": "null"}]}),
            ),
            (
                json!({"type": "array", "items": {"type": "integer"}, "maxItems": 2}),
                json!({"type": "array", "maxItems": 3}),
            ),
            (
                json!({"type": "array", "maxItems": 0}),
                json!({"type": "array", "items": {"type": "null"}}),
            ),
            // More is promised: a field, and that one is always there.
            (
                object(
                    json!({"a": {"type": "string"}, "b": {"type": "integer"}}),
                    json!(["a"]),
                ),
                object(json!({"a": {"type": "string"}}), json!([])),
            ),
            (
                json!({"type": "object"}),
                json!({"description": "anything"}),
            ),
        ] {
            assert_eq!(fits(&narrow, &wide), Fit::Yes, "{narrow} in {wide}");
        }
    }

    #[test]
    fn what_does_not_fit_comes_with_a_value_that_shows_it() {
        let text = json!({"type": "string"});
        for (narrow, wide, path) in [
            (text.clone(), json!({"type": "integer"}), ""),
            (text.clone(), json!({"type": "string", "maxLength": 5}), ""),
            (
                json!({"type": "integer"}),
                json!({"type": "integer", "minimum": 0}),
                "",
            ),
            (json!({"enum": ["a", "b"]}), json!({"const": "a"}), ""),
            (json!({}), text.clone(), ""),
            // A field no longer promised, one that may now be missing, one of another type.
            (
                object(json!({}), json!([])),
                object(json!({"a": text}), json!(["a"])),
                "/a",
            ),
            (
                object(json!({"a": text}), json!([])),
                object(json!({"a": text}), json!(["a"])),
                "/a",
            ),
            (
                object(json!({"a": {"type": "null"}}), json!(["a"])),
                object(json!({"a": text}), json!(["a"])),
                "/a",
            ),
            // An open object may carry the key with any value.
            (
                object(json!({}), json!([])),
                object(json!({"a": text}), json!([])),
                "/a",
            ),
            (
                json!({"type": "object"}),
                json!({"type": "object", "additionalProperties": false}),
                "/extra",
            ),
            (
                json!({"type": "array", "items": {"type": "object", "properties": {"n": {"type": "integer"}}, "required": ["n"]}}),
                json!({"type": "array", "items": {"type": "object", "properties": {"n": {"type": "integer", "maximum": 9}}}}),
                "/0/n",
            ),
        ] {
            let Fit::No { value, error } = fits(&narrow, &wide) else {
                panic!("{narrow} in {wide}: {:?}", fits(&narrow, &wide));
            };
            assert!(
                validate(&narrow, &value).is_empty(),
                "{value} is not of {narrow}"
            );
            assert!(!validate(&wide, &value).is_empty(), "{value} fits {wide}");
            assert_eq!(error.path, path, "{narrow} in {wide}: {value}");
        }
    }

    #[test]
    fn a_union_that_only_together_covers_it_is_not_guessed_at() {
        let narrow = json!({"type": "integer"});
        let wide = json!({"anyOf": [{"type": "integer", "maximum": 9},
                                    {"type": "integer", "minimum": 10}]});
        assert_eq!(fits(&narrow, &wide), Fit::Unknown);
    }

    /// Schemas of a few lines that ask for gigabytes.
    #[test]
    fn a_small_schema_cannot_ask_for_much_memory() {
        let long = json!({"type": "string", "minLength": 65_530});
        let many = |items: &Value| json!({"type": "array", "maxItems": 65_536, "items": items});
        let Fit::No { value, .. } = fits(&many(&long), &json!({"type": "string"})) else {
            panic!("an empty list shows it");
        };
        assert_eq!(value, json!([]));
        let full = |items: &Value| json!({"type": "array", "minItems": 65_536, "maxItems": 65_536, "items": items});
        // Only a value too large to make would show it.
        let huge = full(&full(&json!({"type": "integer"})));
        assert_eq!(fits(&huge, &json!({"type": "string"})), Fit::Unknown);
        let mut deep = long;
        for _ in 0..8 {
            deep = json!({"type": "object", "required": ["a"],
                          "properties": {"a": many(&deep), "b": many(&deep)}});
        }
        let budget = Budget::full();
        let held: usize = values(&deep, &json!({}), &budget).iter().map(weight).sum();
        assert!(held <= BUDGET, "{held}");
    }

    /// A small generator, the same on every run.
    struct Dice(u64);

    impl Dice {
        fn roll(&mut self, sides: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % sides
        }

        fn schema(&mut self, depth: u32) -> Value {
            let small = |d: &mut Self| json!(d.roll(4));
            match self.roll(if depth == 0 { 7 } else { 10 }) {
                0 => json!({}),
                1 => json!({"type": "null"}),
                2 => json!({"type": "boolean"}),
                3 => json!({"enum": [self.roll(3), "x", null]}),
                4 => json!({"const": "x".repeat(self.roll(3) as usize)}),
                kind @ (5 | 6) => {
                    let (ty, low, high) = match kind {
                        5 => ("integer", "minimum", "maximum"),
                        _ => ("string", "minLength", "maxLength"),
                    };
                    let mut schema = json!({"type": ty});
                    let least = self.roll(3);
                    if self.roll(2) == 0 {
                        schema[low] = json!(least);
                    }
                    if self.roll(2) == 0 {
                        schema[high] = json!(least + self.roll(400));
                    }
                    schema
                }
                7 => json!({"anyOf": [self.schema(depth - 1), self.schema(depth - 1)]}),
                8 => {
                    let mut schema = json!({"type": "array", "items": self.schema(depth - 1)});
                    if self.roll(2) == 0 {
                        schema["maxItems"] = small(self);
                    }
                    schema
                }
                _ => {
                    let mut properties = Map::new();
                    let mut required = Vec::new();
                    for key in ["a", "b"] {
                        if self.roll(3) > 0 {
                            properties.insert(key.into(), self.schema(depth - 1));
                            if self.roll(2) == 0 {
                                required.push(key);
                            }
                        }
                    }
                    let mut schema = object(Value::Object(properties), json!(required));
                    if self.roll(2) == 0 {
                        schema["additionalProperties"] = json!(false);
                    }
                    schema
                }
            }
        }
    }

    /// Over many random pairs: a proof is never contradicted by a value, whichever pair
    /// the value was made for, and every refusal is real.
    #[test]
    fn no_answer_is_contradicted_by_a_value() {
        let mut dice = Dice(0x5eed);
        let (mut yes, mut no, mut unknown) = (0, 0, 0);
        for _ in 0..20_000 {
            let (narrow, wide, other) = (dice.schema(2), dice.schema(2), dice.schema(2));
            runspore_schema::check(&narrow, runspore_schema::ROOT_LEVEL).unwrap();
            match fits(&narrow, &wide) {
                Fit::Yes => {
                    yes += 1;
                    let mut tried = values(&narrow, &wide, &Budget::full());
                    tried.extend(values(&narrow, &other, &Budget::full()));
                    for value in tried {
                        if validate(&narrow, &value).is_empty() {
                            let errors = validate(&wide, &value);
                            assert!(errors.is_empty(), "{narrow} in {wide}: {value} {errors:?}");
                        }
                    }
                }
                Fit::No { value, .. } => {
                    no += 1;
                    assert!(validate(&narrow, &value).is_empty());
                    assert!(!validate(&wide, &value).is_empty());
                }
                Fit::Unknown => unknown += 1,
            }
            assert_eq!(fits(&narrow, &narrow), Fit::Yes, "{narrow} in itself");
        }
        assert!(
            yes > 1_000 && no > 5_000,
            "{yes} yes, {no} no, {unknown} unknown"
        );
        assert!(unknown < 400, "{yes} yes, {no} no, {unknown} unknown");
    }
}
