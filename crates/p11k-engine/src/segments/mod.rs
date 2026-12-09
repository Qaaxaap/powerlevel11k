//! Segment registry and rendering interface.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::OnceLock;

use anyhow::Result;
use schemars::Schema;

pub mod dir;
pub mod text;

/// Everything a segment may read for one prompt.
pub struct RenderContext<'a> {
    pub cwd: &'a Path,
}

/// One run of text with an optional role declared by the segment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SegmentSpan {
    pub text: String,
    pub role: Option<&'static str>,
}

/// What a segment contributes to the prompt.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SegmentOutput {
    /// Spans in visual order. An empty list hides the content.
    pub spans: Vec<SegmentSpan>,
    /// Active states, most specific first. The compiled renderer tries them in this order.
    pub states: Vec<Cow<'static, str>>,
    /// Values for the variables this segment declares. A missing value expands to an
    /// empty string, as specified by the template model.
    pub variables: BTreeMap<&'static str, String>,
    /// Default icon name. A configured icon overrides it.
    pub icon: Option<&'static str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputRow {
    Yes,
    Snapshot,
    No,
}

/// A segment implementation, registered once.
pub trait Segment: Sync {
    fn name(&self) -> &'static str;

    fn states(&self) -> &'static [&'static str];

    fn roles(&self) -> &'static [&'static str];

    fn variables(&self) -> &'static [&'static str];

    fn input_row(&self) -> InputRow;

    /// The JSON Schema for `[segments.<name>.behavior]`.
    fn behavior_schema(&self) -> Schema;

    /// Parse the `[segments.<name>.behavior]` table.
    fn parse_behavior(&self, value: Option<&serde_json::Value>)
    -> Result<Box<dyn SegmentBehavior>>;
}

/// The compiled, per-prompt part of a segment.
pub trait SegmentBehavior: Send + Sync {
    fn render(&self, context: &RenderContext) -> Option<SegmentOutput>;
}

pub struct Registration {
    pub segment: &'static dyn Segment,
}

inventory::collect!(Registration);

/// All registered segments, keyed by name. The map is built once.
pub fn registry() -> &'static BTreeMap<&'static str, &'static dyn Segment> {
    static REGISTRY: OnceLock<BTreeMap<&'static str, &'static dyn Segment>> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        let mut segments = BTreeMap::new();
        for registration in inventory::iter::<Registration> {
            let name = registration.segment.name();
            assert!(
                segments.insert(name, registration.segment).is_none(),
                "duplicate segment {name}"
            );
        }
        segments
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::borrow::Cow;
    use std::path::Path;

    #[test]
    fn registered_names_are_unique() {
        let registry = registry();
        assert!(registry.contains_key("dir"));
        assert!(registry.contains_key("text"));
    }

    #[test]
    fn output_keeps_span_roles_and_state_order() {
        let output = SegmentOutput {
            spans: vec![
                SegmentSpan {
                    text: "plain".to_owned(),
                    role: None,
                },
                SegmentSpan {
                    text: "anchor".to_owned(),
                    role: Some("ANCHOR"),
                },
            ],
            states: vec![
                Cow::Borrowed("WORK"),
                Cow::Owned("WORK_NOT_WRITABLE".to_owned()),
            ],
            variables: BTreeMap::from([("cwd", "/tmp".to_owned())]),
            icon: None,
        };
        assert_eq!(output.spans[0].role, None);
        assert_eq!(output.spans[1].role, Some("ANCHOR"));
        assert_eq!(output.states[0], "WORK");
        assert_eq!(output.states[1], "WORK_NOT_WRITABLE");
        assert!(matches!(output.states[0], Cow::Borrowed(_)));
        assert!(matches!(output.states[1], Cow::Owned(_)));
        assert_eq!(output.variables["cwd"], "/tmp");
    }

    #[test]
    fn text_behavior_contributes_nothing() {
        let behavior = crate::segments::text::Text
            .parse_behavior(None)
            .expect("default behavior");
        assert!(
            behavior
                .render(&RenderContext {
                    cwd: Path::new("/"),
                })
                .is_none()
        );
    }
}
