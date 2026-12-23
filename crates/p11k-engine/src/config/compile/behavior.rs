use anyhow::{Context, Result};

use super::behavior_error;
use crate::segments::{Behavior, BehaviorContext, Segment};

pub(super) fn compile_behavior(
    segment: &dyn Segment,
    behavior: Option<&serde_json::Value>,
    path: &str,
    context: &BehaviorContext<'_>,
) -> Result<Behavior> {
    segment
        .parse_behavior_with_context(behavior, context)
        .map_err(|error| behavior_error(segment.name(), error))
        .with_context(|| format!("{path}.behavior"))
}

pub(super) fn merged_behavior(
    definition: Option<&serde_json::Value>,
    instance: Option<&serde_json::Value>,
) -> Option<serde_json::Value> {
    match (definition, instance) {
        (None, None) => None,
        (Some(value), None) | (None, Some(value)) => Some(value.clone()),
        (Some(definition), Some(instance)) => {
            let (Some(definition), Some(instance)) = (definition.as_object(), instance.as_object())
            else {
                return Some(instance.clone());
            };
            let mut merged = definition.clone();
            for (key, value) in instance {
                merged.insert(key.clone(), value.clone());
            }
            Some(serde_json::Value::Object(merged))
        }
    }
}

pub(super) fn is_empty_behavior(value: Option<&serde_json::Value>) -> bool {
    matches!(value, Some(serde_json::Value::Object(object)) if object.is_empty())
}
