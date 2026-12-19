//! The static text segment.

use anyhow::{Result, bail};
use schemars::Schema;

use super::{
    Behavior, InputRow, Registration, RenderContext, Segment, SegmentBehavior, SegmentOutput,
};
use crate::i18n;

pub struct Text;

static TEXT: Text = Text;

inventory::submit! {
    Registration { segment: &TEXT }
}

impl Segment for Text {
    fn name(&self) -> &'static str {
        "text"
    }

    fn states(&self) -> &'static [&'static str] {
        &[]
    }

    fn roles(&self) -> &'static [&'static str] {
        &[]
    }

    fn variables(&self) -> &'static [&'static str] {
        &[]
    }

    fn input_row(&self) -> InputRow {
        InputRow::Yes
    }

    fn behavior_schema(&self) -> Schema {
        schemars::json_schema!({
            "type": "object",
            "additionalProperties": false,
            "properties": {}
        })
    }

    fn parse_behavior(&self, value: Option<&serde_json::Value>) -> Result<Behavior> {
        if let Some(value) = value {
            let Some(object) = value.as_object() else {
                bail!("{}", i18n::t("config-text-behavior-invalid"));
            };
            if !object.is_empty() {
                bail!("{}", i18n::t("config-text-behavior-invalid"));
            }
        }
        Ok(Behavior::Sync(std::sync::Arc::new(TextBehavior)))
    }
}

struct TextBehavior;

impl SegmentBehavior for TextBehavior {
    fn render(&self, _: &RenderContext) -> Result<Option<SegmentOutput>> {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_an_empty_behavior_table() {
        Text.parse_behavior(Some(&serde_json::json!({})))
            .expect("an empty behavior table is valid");
    }

    #[test]
    fn rejects_behavior_keys() {
        assert!(
            Text.parse_behavior(Some(&serde_json::json!({ "foo": 1 })))
                .is_err()
        );
    }
}
