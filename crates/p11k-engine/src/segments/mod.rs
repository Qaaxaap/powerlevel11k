//! Segment registry and rendering interface.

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

/// What a segment contributes to the prompt.
pub struct SegmentOutput {
    pub content: String,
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

    #[test]
    fn registered_names_are_unique() {
        let registry = registry();
        assert!(registry.contains_key("dir"));
        assert!(registry.contains_key("text"));
    }
}
