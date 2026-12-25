//! Input schemas and the arguments checked against them.

use rmcp::model::JsonObject;
use serde_json::{Map, Value, json};

/// 2^53 - 1: past it a JSON number no longer holds every integer, so the value
/// the caller meant could be another one.
pub const MAX_INTEGER: i64 = (1 << 53) - 1;

/// One tool parameter: its JSON schema and whether a call must carry it.
pub struct Param {
    name: &'static str,
    required: bool,
    schema: Value,
}

impl Param {
    fn new(name: &'static str, kind: &str, description: &str) -> Self {
        Self {
            name,
            required: false,
            schema: json!({"type": kind, "description": description}),
        }
    }

    pub fn string(name: &'static str, description: &str) -> Self {
        Self::new(name, "string", description)
    }

    pub fn boolean(name: &'static str, description: &str) -> Self {
        Self::new(name, "boolean", description)
    }

    pub fn integer(name: &'static str, min: i64, max: Option<i64>, description: &str) -> Self {
        let mut param = Self::new(name, "integer", description).with("minimum", min);
        if let Some(max) = max {
            param = param.with("maximum", max);
        }
        param
    }

    /// Adds a schema keyword, such as `default` or `maxLength`.
    pub fn with(mut self, keyword: &str, value: impl Into<Value>) -> Self {
        self.schema[keyword] = value.into();
        self
    }

    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }
}

/// The input schema of a tool: an object that takes these parameters only.
pub fn schema(params: Vec<Param>) -> JsonObject {
    let required: Vec<_> = params
        .iter()
        .filter(|p| p.required)
        .map(|p| p.name)
        .collect();
    let properties: Map<_, _> = params
        .into_iter()
        .map(|param| (param.name.to_owned(), param.schema))
        .collect();
    let mut schema = Map::new();
    schema.insert("type".into(), "object".into());
    schema.insert("properties".into(), properties.into());
    if !required.is_empty() {
        schema.insert("required".into(), required.into());
    }
    schema.insert("additionalProperties".into(), false.into());
    schema
}

/// The arguments of one call, already checked against the tool's schema.
pub struct Args(JsonObject);

impl Args {
    /// Checks a call against the tool's schema. The error is a sentence the
    /// model can act on. A null optional argument counts as absent.
    pub fn check(schema: &JsonObject, mut args: JsonObject) -> Result<Self, String> {
        args.retain(|_, value| !value.is_null());
        let properties = schema["properties"]
            .as_object()
            .expect("schema() writes it");
        for (name, value) in &mut args {
            let Some(rule) = properties.get(name) else {
                let known: Vec<_> = properties.keys().map(String::as_str).collect();
                return Err(if known.is_empty() {
                    format!("unknown argument {name:?}: this tool takes none")
                } else {
                    format!(
                        "unknown argument {name:?}: this tool takes {}",
                        known.join(", ")
                    )
                });
            };
            check_value(name, rule, value)?;
        }
        for name in schema
            .get("required")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let name = name.as_str().unwrap_or_default();
            if !args.contains_key(name) {
                return Err(format!("required argument {name:?} is missing"));
            }
        }
        Ok(Self(args))
    }

    pub fn text(&self, name: &str) -> Option<&str> {
        self.0.get(name)?.as_str()
    }

    /// A required string; the schema check already refused a call without it.
    pub fn required(&self, name: &str) -> &str {
        self.text(name).unwrap_or_default()
    }

    pub fn integer(&self, name: &str) -> Option<i64> {
        self.0.get(name)?.as_i64()
    }

    pub fn boolean(&self, name: &str) -> Option<bool> {
        self.0.get(name)?.as_bool()
    }
}

fn check_value(name: &str, rule: &Value, value: &mut Value) -> Result<(), String> {
    match rule["type"].as_str() {
        Some("integer") => {
            let number = value
                .as_number()
                .ok_or(format!("{name} must be a number"))?;
            // 5.0 is a whole number too, and some clients write it so.
            let whole = number.as_i64().or_else(|| {
                let float = number.as_f64()?;
                (float.fract() == 0.0 && float.abs() <= MAX_INTEGER as f64).then_some(float as i64)
            });
            let whole = match whole {
                Some(whole) if (-MAX_INTEGER..=MAX_INTEGER).contains(&whole) => whole,
                _ if number.as_f64().is_some_and(|float| float.fract() != 0.0) => {
                    return Err(format!("{name} must be a whole number"));
                }
                _ => return Err(format!("{name} is too large to be represented exactly")),
            };
            let min = rule["minimum"].as_i64().unwrap_or(i64::MIN);
            match rule["maximum"].as_i64() {
                Some(max) if !(min..=max).contains(&whole) => {
                    return Err(format!("{name} must be between {min} and {max}"));
                }
                None if whole < min => return Err(format!("{name} must be at least {min}")),
                _ => *value = whole.into(),
            }
        }
        Some("boolean") if !value.is_boolean() => {
            return Err(format!("{name} must be true or false"));
        }
        Some("string") => {
            let text = value.as_str().ok_or(format!("{name} must be a string"))?;
            let length = text.chars().count() as u64;
            if let Some(min) = rule["minLength"].as_u64().filter(|min| length < *min) {
                return Err(match length {
                    0 => format!("{name} must not be empty"),
                    _ => format!("{name} must be at least {min} characters"),
                });
            }
            if let Some(max) = rule["maxLength"].as_u64().filter(|max| length > *max) {
                return Err(format!("{name} must be at most {max} characters"));
            }
            if let Some(allowed) = rule["enum"].as_array()
                && !allowed.contains(value)
            {
                let allowed: Vec<_> = allowed.iter().filter_map(Value::as_str).collect();
                return Err(format!("{name} must be one of {}", allowed.join(", ")));
            }
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(args: Value) -> Result<Args, String> {
        let schema = schema(vec![
            Param::string("chat_id", "").with("minLength", 1).required(),
            Param::integer("limit", 1, Some(500), ""),
            Param::integer("id", 0, None, ""),
            Param::boolean("archived", ""),
            Param::string("scope", "").with("enum", json!(["mine", "all"])),
            Param::string("query", "").with("maxLength", 3),
        ]);
        Args::check(&schema, args.as_object().unwrap().clone())
    }

    #[test]
    fn accepts_what_the_schema_allows() {
        let args = check(json!({
            "chat_id": "c1", "limit": 5.0, "id": 9007199254740991_i64,
            "archived": false, "scope": "all", "query": "ñññ",
        }))
        .unwrap();
        assert_eq!(args.required("chat_id"), "c1");
        assert_eq!(args.integer("limit"), Some(5));
        assert_eq!(args.integer("id"), Some(9007199254740991));
        assert_eq!(args.boolean("archived"), Some(false));
    }

    #[test]
    fn a_null_optional_argument_is_absent() {
        let args = check(json!({"chat_id": "c1", "limit": null})).unwrap();
        assert_eq!(args.integer("limit"), None);
        assert!(check(json!({"chat_id": null})).is_err());
    }

    #[test]
    fn refuses_the_rest_and_says_why() {
        for (args, want) in [
            (json!({}), "required argument \"chat_id\" is missing"),
            (json!({"chat_id": ""}), "chat_id must not be empty"),
            (json!({"chat_id": 7}), "chat_id must be a string"),
            (
                json!({"chat_id": "c", "limit": 0}),
                "limit must be between 1 and 500",
            ),
            (
                json!({"chat_id": "c", "limit": 501}),
                "limit must be between 1 and 500",
            ),
            (
                json!({"chat_id": "c", "limit": 1.5}),
                "limit must be a whole number",
            ),
            (
                json!({"chat_id": "c", "limit": "5"}),
                "limit must be a number",
            ),
            (json!({"chat_id": "c", "id": -1}), "id must be at least 0"),
            (
                json!({"chat_id": "c", "id": 9007199254740992_i64}),
                "id is too large to be represented exactly",
            ),
            (
                json!({"chat_id": "c", "id": 1e30}),
                "id is too large to be represented exactly",
            ),
            (
                json!({"chat_id": "c", "id": u64::MAX}),
                "id is too large to be represented exactly",
            ),
            (
                json!({"chat_id": "c", "archived": "yes"}),
                "archived must be true or false",
            ),
            (
                json!({"chat_id": "c", "scope": "chat"}),
                "scope must be one of mine, all",
            ),
            (
                json!({"chat_id": "c", "query": "abcd"}),
                "query must be at most 3 characters",
            ),
            (
                json!({"chat_id": "c", "chatid": "c"}),
                "unknown argument \"chatid\": this tool takes chat_id, limit, id, archived, scope, query",
            ),
        ] {
            assert_eq!(check(args.clone()).err().as_deref(), Some(want), "{args}");
        }
    }
}
