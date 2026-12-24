//! Test-only segment exposing fields from the prompt state snapshot. Compiled only with the
//! `test-segments` feature and hidden from the public configuration schema.

use std::sync::Arc;

use anyhow::Result;
use schemars::Schema;

use super::{
    Behavior, InputRow, Registration, RenderContext, Segment, SegmentBehavior, SegmentOutput,
    SegmentSpan,
};

pub struct TestPromptState;

static TEST_PROMPT_STATE: TestPromptState = TestPromptState;

inventory::submit! {
    Registration { segment: &TEST_PROMPT_STATE }
}

impl Segment for TestPromptState {
    fn name(&self) -> &'static str {
        "__test_prompt_state"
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
        if let Some(value) = value
            && value.as_object().is_some_and(|object| !object.is_empty())
        {
            anyhow::bail!("the test prompt state segment takes no behavior keys");
        }
        Ok(Behavior::Sync(Arc::new(TestPromptStateBehavior)))
    }
}

struct TestPromptStateBehavior;

impl SegmentBehavior for TestPromptStateBehavior {
    fn render(&self, context: &RenderContext) -> Result<Option<SegmentOutput>> {
        let state = &context.prompt_state;
        let pipe = state
            .pipestatus()
            .map(|values| {
                values
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .unwrap_or_else(|| "-".to_owned());
        let text = format!(
            "S[generation={}|cwd={}|exit-status={}|pipestatus={}|first-prompt={}|duration-ms={}|background-jobs={}|history-number={}|keymap={}|overwrite={}|region={}|per-directory-history={}]",
            state
                .generation()
                .map(|value| value.to_string())
                .unwrap_or_else(|| "-".to_owned()),
            state
                .cwd()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "-".to_owned()),
            state
                .exit_status()
                .map(|value| value.to_string())
                .unwrap_or_else(|| "-".to_owned()),
            pipe,
            state
                .first_prompt()
                .map(|value| if value { "1" } else { "0" }.to_owned())
                .unwrap_or_else(|| "-".to_owned()),
            state
                .duration_ms()
                .map(|value| value.to_string())
                .unwrap_or_else(|| "-".to_owned()),
            state
                .background_jobs()
                .map(|value| value.to_string())
                .unwrap_or_else(|| "-".to_owned()),
            state
                .history_number()
                .map(|value| value.to_string())
                .unwrap_or_else(|| "-".to_owned()),
            state.keymap().unwrap_or("-"),
            state
                .overwrite()
                .map(|value| if value { "1" } else { "0" }.to_owned())
                .unwrap_or_else(|| "-".to_owned()),
            state.region().unwrap_or("-"),
            state.per_directory_history().unwrap_or("-"),
        );
        Ok(Some(SegmentOutput {
            spans: vec![SegmentSpan {
                text,
                role: None,
                icon: None,
            }],
            ..SegmentOutput::default()
        }))
    }
}
