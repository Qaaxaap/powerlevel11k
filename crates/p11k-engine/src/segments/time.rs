//! The prompt-time clock segment.

use std::collections::BTreeMap;
use std::os::unix::ffi::OsStrExt;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Result, anyhow};
use schemars::{JsonSchema, Schema};
use serde::Deserialize;

use super::{
    Behavior, InputRow, Registration, RenderContext, Segment, SegmentBehavior, SegmentOutput,
    SegmentSpan,
};
use crate::config::raw::IconSpec;
use crate::env::EnvironmentSnapshot;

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
        format_time(&config.format, &jiff::ZonedDateTime::now()).map_err(|error| {
            anyhow!(crate::i18n::t_args(
                "config-time-format-invalid",
                &[("format", &config.format), ("error", &error.to_string())],
            ))
        })?;
        Ok(Behavior::Sync(std::sync::Arc::new(TimeBehavior {
            format: config.format,
            realtime: config.realtime,
        })))
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct TimeBehaviorConfig {
    #[serde(default = "default_format")]
    format: String,
    #[serde(default = "default_realtime")]
    realtime: bool,
}

impl Default for TimeBehaviorConfig {
    fn default() -> Self {
        Self {
            format: default_format(),
            realtime: default_realtime(),
        }
    }
}

fn default_format() -> String {
    DEFAULT_FORMAT.to_owned()
}

fn default_realtime() -> bool {
    true
}

fn format_time(format: &str, now: &jiff::ZonedDateTime) -> Result<String> {
    jiff::fmt::strtime::format(format, now).map_err(|error| anyhow!(error.to_string()))
}

fn prompt_zone(env: &EnvironmentSnapshot) -> jiff::tz::TimeZone {
    static ZONES: OnceLock<Mutex<BTreeMap<Option<Vec<u8>>, jiff::tz::TimeZone>>> = OnceLock::new();
    let key = env.get("TZ").map(|value| value.as_bytes().to_vec());
    let zones = ZONES.get_or_init(|| Mutex::new(BTreeMap::new()));
    prompt_zone_entry(
        key,
        &mut zones.lock().expect("time zone cache"),
        &mut |message| log::warn!("{message}"),
    )
}

fn prompt_zone_entry(
    key: Option<Vec<u8>>,
    zones: &mut BTreeMap<Option<Vec<u8>>, jiff::tz::TimeZone>,
    warn: &mut impl FnMut(&str),
) -> jiff::tz::TimeZone {
    if let Some(zone) = zones.get(&key).cloned() {
        return zone;
    }
    let zone = match key.as_deref() {
        Some(tz) => match jiff::tz::TimeZone::try_system_with_tz_env(Some(tz)) {
            Ok(zone) => zone,
            Err(error) => {
                warn(&format!(
                    "cannot use TZ from the prompt environment; using the system local time zone: {error}"
                ));
                local_zone()
            }
        },
        None => local_zone(),
    };
    zones.insert(key, zone.clone());
    zone
}

fn local_zone() -> jiff::tz::TimeZone {
    jiff::tz::TimeZone::try_system_with_tz_env(None).unwrap_or_else(|error| {
        log::warn!("cannot read the system local time zone; using UTC: {error}");
        jiff::tz::TimeZone::UTC
    })
}

fn next_second() -> Instant {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let wait_ns = 1_000_000_000u64 - u64::from(now.subsec_nanos());
    Instant::now() + Duration::from_nanos(wait_ns)
}

struct TimeBehavior {
    format: String,
    realtime: bool,
}

impl SegmentBehavior for TimeBehavior {
    fn render(&self, context: &RenderContext) -> Result<Option<SegmentOutput>> {
        let zone = prompt_zone(context.env.as_ref());
        let now = jiff::Timestamp::now().to_zoned_datetime(zone);
        let time = format_time(&self.format, &now)?;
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
            override_content: false,
        }))
    }

    fn next_refresh(&self, _context: &RenderContext) -> Option<Instant> {
        self.realtime.then(next_second)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::Shell;
    use std::sync::Arc;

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
    fn renders_in_the_prompt_environment_time_zone() {
        let env = |tz: &str| {
            let bytes = format!("TZ={tz}\0").into_bytes();
            Arc::new(EnvironmentSnapshot::parse(&bytes).expect("environment parses"))
        };
        let render = |tz: &str| {
            let env = env(tz);
            let context = RenderContext::with_env("/", Shell::Zsh, 80, 24, env.clone(), env);
            TimeBehavior {
                format: "%Z %z".to_owned(),
                realtime: true,
            }
            .render(&context)
            .expect("time renders")
            .expect("time has output")
            .variables["time"]
                .clone()
        };

        assert_eq!(render("Asia/Tokyo"), "JST +0900");
        assert_eq!(render("UTC"), "UTC +0000");
    }

    #[test]
    fn next_refresh_returns_the_next_second_only_when_realtime_is_enabled() {
        let context = RenderContext::new("/", Shell::Zsh, 80, 24);
        let before = Instant::now();
        let default = Time.parse_behavior(None).expect("default behavior");
        let deadline = default
            .next_refresh(&context)
            .expect("default realtime deadline");
        assert!(deadline > before);
        assert!(deadline <= Instant::now() + Duration::from_secs(1));

        let disabled = Time
            .parse_behavior(Some(&serde_json::json!({ "realtime": false })))
            .expect("disabled behavior");
        assert_eq!(disabled.next_refresh(&context), None);

        let enabled = Time
            .parse_behavior(Some(&serde_json::json!({ "realtime": true })))
            .expect("enabled behavior");
        assert!(enabled.next_refresh(&context).is_some());
    }

    #[test]
    fn invalid_or_missing_prompt_tz_falls_back_to_the_system_local_zone() {
        let now = jiff::Timestamp::now();
        let expected = format_time("%z", &now.to_zoned_datetime(local_zone())).expect("format");
        for entries in ["TZ=Not/AZone\0", "PATH=/bin\0"] {
            let env = Arc::new(
                EnvironmentSnapshot::parse(entries.as_bytes()).expect("environment parses"),
            );
            let context = RenderContext::with_env("/", Shell::Zsh, 80, 24, Arc::clone(&env), env);
            let behavior = Time
                .parse_behavior(Some(
                    &serde_json::json!({ "format": "%z", "realtime": false }),
                ))
                .expect("time behavior");
            let output = behavior
                .as_sync()
                .expect("time is synchronous")
                .render(&context)
                .expect("time renders")
                .expect("time has output");
            assert_eq!(output.variables["time"], expected, "entries: {entries:?}");
        }
    }

    #[test]
    fn prompt_tz_cache_warns_once_per_distinct_invalid_value() {
        let mut cache = BTreeMap::new();
        let mut warnings = 0usize;
        let now = jiff::Timestamp::now();
        let offset = |zone: jiff::tz::TimeZone| {
            format_time("%z", &now.to_zoned_datetime(zone)).expect("format offset")
        };

        let invalid = Some(b"Not/AZone".to_vec());
        let zone = prompt_zone_entry(invalid.clone(), &mut cache, &mut |_| warnings += 1);
        assert_eq!(offset(zone.clone()), offset(local_zone()));
        let again = prompt_zone_entry(invalid, &mut cache, &mut |_| warnings += 1);
        assert_eq!(offset(again), offset(zone));
        assert_eq!(warnings, 1, "the cached invalid value must not warn again");

        let other_invalid = Some(b"Also/Bad".to_vec());
        let other = prompt_zone_entry(other_invalid, &mut cache, &mut |_| warnings += 1);
        assert_eq!(warnings, 2);
        assert_eq!(offset(other), offset(local_zone()));

        let utc = Some(b"UTC".to_vec());
        let utc_zone = prompt_zone_entry(utc.clone(), &mut cache, &mut |_| warnings += 1);
        let utc_again = prompt_zone_entry(utc, &mut cache, &mut |_| warnings += 1);
        assert_eq!(offset(utc_zone.clone()), "+0000");
        assert_eq!(offset(utc_again), offset(utc_zone));
        assert_eq!(warnings, 2, "valid and cached zones must not warn");
    }

    #[test]
    fn rejects_invalid_formats_and_unknown_keys() {
        let error = Time
            .parse_behavior(Some(&serde_json::json!({ "format": "%" })))
            .err()
            .expect("invalid format must fail")
            .to_string();
        assert!(
            error.contains("invalid time format")
                && error.contains('%')
                && error.contains("end of format string"),
            "invalid format error lost its detail: {error}"
        );
        assert!(
            Time.parse_behavior(Some(&serde_json::json!({ "other": 1 })))
                .is_err()
        );
    }

    #[test]
    fn defaults_to_hours_minutes_and_seconds() {
        let fixed = fixed_time("UTC");
        assert_eq!(
            format_time(DEFAULT_FORMAT, &fixed).expect("default format"),
            "16:24:59"
        );
        let behavior = Time.parse_behavior(None).expect("default behavior");
        let sync = behavior.as_sync().expect("time is synchronous");
        let output = sync
            .render(&RenderContext::new("/", Shell::Zsh, 80, 24))
            .expect("time renders")
            .expect("time has output");
        let time = &output.variables["time"];
        let bytes = time.as_bytes();
        assert_eq!(bytes.len(), 8, "default time must use HH:MM:SS");
        assert!(
            bytes.iter().enumerate().all(|(index, byte)| {
                if index == 2 || index == 5 {
                    *byte == b':'
                } else {
                    byte.is_ascii_digit()
                }
            }),
            "default time must be HH:MM:SS: {time}"
        );
        assert_eq!(output.spans[0].text, *time);
        assert_eq!(output.icon, Some(IconSpec::Name("time".to_owned())));
    }
}
