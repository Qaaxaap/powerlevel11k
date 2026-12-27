//! The prompt-time clock segment.

use std::collections::BTreeMap;

use anyhow::{Result, anyhow};
use schemars::{JsonSchema, Schema};
use serde::Deserialize;

use super::{
    Behavior, InputRow, Registration, RenderContext, Segment, SegmentBehavior, SegmentOutput,
    SegmentSpan,
};
use crate::config::raw::IconSpec;

const DEFAULT_FORMAT: &str = "%H:%M:%S";

pub struct Time;

static TIME: Time = Time;

inventory::submit! {
    Registration { segment: &TIME }
}

impl Segment for Time {
    fn name(&self) -> &'static str {
        "time"
    }

    fn states(&self) -> &'static [&'static str] {
        &[]
    }

    fn roles(&self) -> &'static [&'static str] {
        &[]
    }

    fn variables(&self) -> &'static [&'static str] {
        &["time"]
    }

    fn input_row(&self) -> InputRow {
        InputRow::Yes
    }

    fn behavior_schema(&self) -> Schema {
        schemars::schema_for!(TimeBehaviorConfig)
    }

    fn parse_behavior(&self, value: Option<&serde_json::Value>) -> Result<Behavior> {
        let config = match value {
            Some(value) => serde_json::from_value::<TimeBehaviorConfig>(value.clone())
                .map_err(|error| anyhow!(error.to_string()))?,
            None => TimeBehaviorConfig::default(),
        };
        format_time(&config.format, &jiff::ZonedDateTime::now())?;
        Ok(Behavior::Sync(std::sync::Arc::new(TimeBehavior {
            format: config.format,
        })))
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct TimeBehaviorConfig {
    #[serde(default = "default_format")]
    format: String,
}

impl Default for TimeBehaviorConfig {
    fn default() -> Self {
        Self {
            format: default_format(),
        }
    }
}

fn default_format() -> String {
    DEFAULT_FORMAT.to_owned()
}

fn format_time(format: &str, now: &jiff::ZonedDateTime) -> Result<String> {
    jiff::fmt::strtime::format(format, now).map_err(|error| anyhow!(error.to_string()))
}

struct TimeBehavior {
    format: String,
}

impl SegmentBehavior for TimeBehavior {
    fn render(&self, _: &RenderContext) -> Result<Option<SegmentOutput>> {
        let time = format_time(&self.format, &jiff::ZonedDateTime::now())?;
        Ok(Some(SegmentOutput {
            spans: vec![SegmentSpan {
                text: time.clone(),
                role: None,
                icon: None,
            }],
            states: Vec::new(),
            variables: BTreeMap::from([("time", time)]),
            icon: Some(IconSpec::Name("time".to_owned())),
            placeholder: false,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::Shell;

    fn fixed_time(zone: &str) -> jiff::ZonedDateTime {
        jiff::civil::date(2024, 7, 15)
            .at(16, 24, 59, 0)
            .in_tz(zone)
            .expect("fixed time converts to the zone")
    }

    #[test]
    fn formats_with_strftime_in_the_requested_zone() {
        let utc = fixed_time("UTC");
        assert_eq!(
            format_time("%H:%M:%S %Z %z", &utc).expect("format"),
            "16:24:59 UTC +0000"
        );
        let tokyo = fixed_time("Asia/Tokyo");
        assert_eq!(
            format_time("%H:%M:%S %Z %z", &tokyo).expect("format"),
            "16:24:59 JST +0900"
        );
    }

    #[test]
    fn formats_weekday_and_am_pm_in_english() {
        let utc = fixed_time("UTC");
        assert_eq!(
            format_time("%a %b %I:%M:%S %p", &utc).expect("format"),
            "Mon Jul 04:24:59 PM"
        );
    }

    #[test]
    fn rejects_invalid_formats_and_unknown_keys() {
        assert!(
            Time.parse_behavior(Some(&serde_json::json!({ "format": "%" })))
                .is_err()
        );
        assert!(
            Time.parse_behavior(Some(&serde_json::json!({ "other": 1 })))
                .is_err()
        );
    }

    #[test]
    fn defaults_to_hours_minutes_and_seconds() {
        let behavior = Time.parse_behavior(None).expect("default behavior");
        let sync = behavior.as_sync().expect("time is synchronous");
        let output = sync
            .render(&RenderContext::new("/", Shell::Zsh, 80, 24))
            .expect("time renders")
            .expect("time has output");
        let time = &output.variables["time"];
        assert_eq!(time.len(), 8, "default time must use HH:MM:SS");
        assert_eq!(output.spans[0].text, *time);
        assert_eq!(output.icon, Some(IconSpec::Name("time".to_owned())));
    }
}
