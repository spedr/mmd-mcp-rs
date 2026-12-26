//! Trims the generated tool schemas, which every conversation carries.

use rmcp::handler::server::router::tool::ToolRouter;
use serde_json::{Map, Value};

/// Marks a field for which null means something else than leaving it out.
pub(crate) const NULL_MATTERS: &str = "x-null-matters";

pub(crate) fn trimmed<S>(mut router: ToolRouter<S>) -> ToolRouter<S> {
    for route in router.map.values_mut() {
        let mut schema = route.attr.input_schema.as_ref().clone();
        schema.remove("$schema");
        trim(&mut schema);
        route.attr.input_schema = schema.into();
    }
    router
}

/// Drops what repeats the type, and null as another way to leave a field out.
fn trim(schema: &mut Map<String, Value>) {
    schema.remove("format");
    if schema.get("minimum").is_some_and(|minimum| *minimum == 0) {
        schema.remove("minimum");
    }
    if schema.get("maximum").is_some_and(|maximum| *maximum == 255) {
        schema.remove("maximum");
    }
    if schema.get("default").is_some_and(Value::is_null) {
        schema.remove("default");
    }
    if schema.remove(NULL_MATTERS).is_none() {
        if let Some(Value::Array(types)) = schema.get_mut("type") {
            types.retain(|name| name != "null");
            if let [only] = &mut types[..] {
                let only = only.take();
                schema.insert("type".into(), only);
            }
        }
        if let Some(Value::Array(mut choices)) = schema.remove("anyOf") {
            choices.retain(|choice| choice["type"] != "null");
            match &mut choices[..] {
                [Value::Object(only)] => schema.append(only),
                _ => drop(schema.insert("anyOf".into(), choices.into())),
            }
        }
    }
    for (key, value) in schema {
        match value {
            Value::Object(fields) if key == "properties" || key == "$defs" => {
                fields.values_mut().filter_map(Value::as_object_mut).for_each(trim);
            }
            Value::Object(child) if key == "items" || key == "additionalProperties" => trim(child),
            Value::Array(choices) if key == "oneOf" || key == "anyOf" => {
                choices.iter_mut().filter_map(Value::as_object_mut).for_each(trim);
            }
            _ => {}
        }
    }
}
