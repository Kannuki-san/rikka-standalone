use serde_json::{Map, Value, json};

const KEPT: &[&str] = &[
    "type",
    "format",
    "title",
    "description",
    "nullable",
    "minItems",
    "maxItems",
    "minProperties",
    "maxProperties",
    "minimum",
    "maximum",
    "minLength",
    "maxLength",
    "pattern",
    "example",
    "default",
    "propertyOrdering",
];

const DEEPEST_REFERENCE: usize = 8;

pub(super) fn gemini(schema: &Value) -> Value {
    Cleaning {
        root: schema,
        open: Vec::new(),
    }
    .clean(schema)
}

struct Cleaning<'a> {
    root: &'a Value,
    open: Vec<&'a str>,
}

impl<'a> Cleaning<'a> {
    fn clean(&mut self, schema: &'a Value) -> Value {
        let Some(fields) = schema.as_object() else {
            return json!({});
        };

        let mut out = match fields.get("$ref").and_then(Value::as_str) {
            Some(path) => self.referred(path),
            None => Map::new(),
        };
        let mut nullable = false;

        for (key, value) in fields {
            match key.as_str() {
                "type" => match value {
                    Value::Array(names) => {
                        nullable |= names.iter().any(|name| name == "null");
                        if let Some(name) = names.iter().find(|name| *name != "null") {
                            out.insert("type".to_owned(), name.clone());
                        }
                    }
                    _ => {
                        out.insert("type".to_owned(), value.clone());
                    }
                },
                "const" if value.is_string() => {
                    out.insert("enum".to_owned(), json!([value]));
                }
                "enum" => {
                    let named = value.as_array().into_iter().flatten();
                    let (named, others): (Vec<_>, Vec<_>) =
                        named.partition(|name| name.is_string());
                    nullable |= others.iter().any(|name| name.is_null());
                    if others.iter().all(|name| name.is_null()) {
                        out.insert("enum".to_owned(), json!(named));
                    }
                }
                "properties" => {
                    if let Some(properties) = value.as_object() {
                        let cleaned: Map<String, Value> = properties
                            .iter()
                            .map(|(name, schema)| (name.clone(), self.clean(schema)))
                            .collect();
                        combine(&mut out, "properties", Value::Object(cleaned));
                    }
                }
                "items" => {
                    let cleaned = self.clean(value);
                    out.insert("items".to_owned(), cleaned);
                }
                "required" => combine(&mut out, "required", value.clone()),
                "anyOf" | "oneOf" => {
                    let (branches, null) = self.union(value);
                    nullable |= null;
                    if !branches.is_empty() {
                        combine(&mut out, "anyOf", Value::Array(branches));
                    }
                }
                "allOf" => {
                    for branch in value.as_array().into_iter().flatten() {
                        if let Value::Object(cleaned) = self.clean(branch) {
                            for (key, value) in cleaned {
                                combine(&mut out, &key, value);
                            }
                        }
                    }
                }
                key if KEPT.contains(&key) => {
                    out.insert(key.to_owned(), value.clone());
                }
                _ => {}
            }
        }

        if nullable {
            out.insert("nullable".to_owned(), json!(true));
        }
        if out.len() == 1
            && let Some(Value::Array(branches)) = out.get_mut("anyOf")
            && branches.len() == 1
        {
            return branches.remove(0);
        }
        Value::Object(out)
    }

    fn union(&mut self, value: &'a Value) -> (Vec<Value>, bool) {
        let (nulls, branches): (Vec<&Value>, Vec<&Value>) = value
            .as_array()
            .into_iter()
            .flatten()
            .partition(|branch| branch.get("type").is_some_and(|name| name == "null"));
        let cleaned = branches
            .into_iter()
            .map(|branch| self.clean(branch))
            .collect();
        (cleaned, !nulls.is_empty())
    }

    fn referred(&mut self, path: &'a str) -> Map<String, Value> {
        let target = path
            .strip_prefix('#')
            .and_then(|pointer| self.root.pointer(pointer));
        let Some(target) = target else {
            return Map::new();
        };
        if self.open.len() == DEEPEST_REFERENCE || self.open.contains(&path) {
            return Map::from_iter([("type".to_owned(), json!("object"))]);
        }

        self.open.push(path);
        let cleaned = self.clean(target);
        self.open.pop();
        match cleaned {
            Value::Object(cleaned) => cleaned,
            _ => Map::new(),
        }
    }
}

fn combine(out: &mut Map<String, Value>, key: &str, value: Value) {
    match (out.get_mut(key), value) {
        (Some(Value::Object(into)), Value::Object(from)) => into.extend(from),
        (Some(Value::Array(into)), Value::Array(from)) => {
            for item in from {
                if !into.contains(&item) {
                    into.push(item);
                }
            }
        }
        (Some(_), _) => {}
        (None, value) => {
            out.insert(key.to_owned(), value);
        }
    }
}
