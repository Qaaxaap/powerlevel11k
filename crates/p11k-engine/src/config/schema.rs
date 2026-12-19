//! JSON Schema generation.
//!
//! The top-level schema comes from [`ThemeFile`]. `[segments]` is then specialized from the
//! registry so `[segments.<name>.behavior]` is typed by the segment that owns the name.

use schemars::schema_for;
use serde_json::Value;

use super::raw::ThemeFile;
use crate::segments;

pub fn config_schema() -> Value {
    let mut schema = serde_json::to_value(schema_for!(ThemeFile)).expect("schema serializes");
    specialize_segments(&mut schema);
    schema
}

fn specialize_segments(schema: &mut Value) {
    let mut definitions = schema
        .get("$defs")
        .and_then(Value::as_object)
        .cloned()
        .expect("schemars emits $defs");
    let presentation = definitions
        .get("Presentation")
        .cloned()
        .expect("schemars emits the Presentation definition");

    let mut properties = serde_json::Map::new();
    for (name, segment) in segments::registry() {
        // Double-underscore names are internal test segments. They register only in test builds
        // and must never become part of the public schema or configuration language.
        if !is_public_segment(name) {
            continue;
        }
        let mut definition = presentation.clone();
        if let Some(behavior) = definition
            .get_mut("properties")
            .and_then(Value::as_object_mut)
            .and_then(|properties| properties.get_mut("behavior"))
        {
            let mut schema = serde_json::to_value(segment.behavior_schema())
                .expect("behavior schema serializes");
            merge_definitions(&mut schema, &mut definitions, name);
            if let Some(object) = schema.as_object_mut() {
                object.remove("$schema");
            }
            *behavior = schema;
        }
        properties.insert((*name).to_owned(), definition);
    }

    let segments_schema = schema
        .pointer_mut("/properties/segments")
        .and_then(Value::as_object_mut)
        .expect("ThemeFile schema has a segments property");
    segments_schema.insert("properties".to_owned(), Value::Object(properties));
    segments_schema.insert("additionalProperties".to_owned(), Value::Bool(false));
    schema["$defs"] = Value::Object(definitions);
}

fn is_public_segment(name: &str) -> bool {
    !name.starts_with("__")
}

fn merge_definitions(
    schema: &mut Value,
    definitions: &mut serde_json::Map<String, Value>,
    segment: &str,
) {
    let Some(nested) = schema
        .as_object_mut()
        .and_then(|schema| schema.remove("$defs"))
        .and_then(|definitions| definitions.as_object().cloned())
    else {
        return;
    };
    let mut renamed = std::collections::BTreeMap::new();
    for (name, definition) in nested {
        let qualified = format!("{segment}.{name}");
        renamed.insert(name, (qualified.clone(), definition));
    }
    let replacements: std::collections::BTreeMap<_, _> = renamed
        .values()
        .map(|(qualified, _)| {
            let name = qualified.split_once('.').expect("qualified name").1;
            (format!("#/$defs/{name}"), format!("#/$defs/{qualified}"))
        })
        .collect();
    rewrite_refs(schema, &replacements);
    for (_, (qualified, mut definition)) in renamed {
        rewrite_refs(&mut definition, &replacements);
        definitions.insert(qualified, definition);
    }
}

fn rewrite_refs(value: &mut Value, replacements: &std::collections::BTreeMap<String, String>) {
    match value {
        Value::Object(object) => {
            if let Some(Value::String(reference)) = object.get_mut("$ref")
                && let Some(replacement) = replacements.get(reference)
            {
                *reference = replacement.clone();
            }
            for value in object.values_mut() {
                rewrite_refs(value, replacements);
            }
        }
        Value::Array(values) => {
            for value in values {
                rewrite_refs(value, replacements);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_are_closed_and_typed() {
        let schema = config_schema();
        let segments = &schema["properties"]["segments"];
        assert_eq!(segments["additionalProperties"], false);
        assert!(segments["properties"].get("dir").is_some());
        assert!(segments["properties"].get("text").is_some());
        let dir_behavior = &segments["properties"]["dir"]["properties"]["behavior"];
        assert!(
            dir_behavior.is_object(),
            "dir behavior should have a schema"
        );
        assert_ne!(dir_behavior, &serde_json::json!({}));
        assert_eq!(schema["properties"]["version"]["minimum"], 1);
        assert_eq!(schema["properties"]["version"]["maximum"], 1);
        assert_eq!(
            schema["$defs"]["InputFile"]["properties"]["left"]["maxItems"],
            1
        );
        assert_eq!(
            schema["$defs"]["InputFile"]["properties"]["right"]["maxItems"],
            1
        );
        assert_eq!(schema["$defs"]["Instance"]["additionalProperties"], false);
        let strategy = &dir_behavior["properties"]["shorten-strategy"]["anyOf"][0]["$ref"];
        let strategy = strategy.as_str().expect("shorten strategy ref");
        let strategy = strategy.strip_prefix("#/$defs/").expect("local ref");
        let values = schema["$defs"][strategy]["enum"]
            .as_array()
            .expect("shorten strategy enum");
        assert!(
            values
                .iter()
                .any(|value| value == "truncate_with_package_name")
        );
        assert_eq!(
            dir_behavior["properties"]["shorten-dir-length"]["minimum"],
            1
        );
        assert_eq!(
            dir_behavior["properties"]["shorten-dir-length"]["maximum"],
            20
        );
        assert_eq!(
            segments["properties"]["text"]["properties"]["behavior"]["additionalProperties"],
            false
        );
        assert_eq!(
            segments["properties"]["text"]["properties"]["behavior"]["properties"],
            serde_json::json!({})
        );
        let definitions = schema["$defs"].as_object().expect("definitions");
        let mut refs = Vec::new();
        collect_defs(&schema, &mut refs);
        for reference in refs {
            let name = reference
                .strip_prefix("#/$defs/")
                .expect("only local definitions are referenced");
            assert!(
                definitions.contains_key(name),
                "missing definition {name} for {reference}"
            );
        }
    }

    #[test]
    fn test_segments_are_hidden_from_the_public_schema() {
        let schema = config_schema();
        let properties = schema["properties"]["segments"]["properties"]
            .as_object()
            .expect("segment properties");
        assert!(
            !properties.keys().any(|name| name.starts_with("__")),
            "a test segment leaked into the public schema"
        );
        for name in crate::segments::TEST_SEGMENT_NAMES {
            assert!(
                !is_public_segment(name),
                "{name} must stay out of the schema"
            );
        }
        assert!(is_public_segment("dir"));
    }

    #[cfg(feature = "test-segments")]
    #[test]
    fn test_segments_are_registered_but_stay_out_of_the_schema() {
        let schema = config_schema();
        let properties = schema["properties"]["segments"]["properties"]
            .as_object()
            .expect("segment properties");
        for name in crate::segments::TEST_SEGMENT_NAMES {
            assert!(
                segments::registry().contains_key(name),
                "{name} is registered"
            );
            assert!(
                properties.get(*name).is_none(),
                "{name} must not appear in the public schema"
            );
        }
    }

    fn collect_defs(value: &Value, refs: &mut Vec<String>) {
        match value {
            Value::Object(object) => {
                if let Some(reference) = object.get("$ref").and_then(Value::as_str)
                    && reference.starts_with("#/$defs/")
                {
                    refs.push(reference.to_owned());
                }
                for value in object.values() {
                    collect_defs(value, refs);
                }
            }
            Value::Array(values) => {
                for value in values {
                    collect_defs(value, refs);
                }
            }
            _ => {}
        }
    }
}
