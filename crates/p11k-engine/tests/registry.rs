//! The registry must see a segment registered outside the library.

use p11k_engine::segments::{
    Registration, RenderContext, Segment, SegmentBehavior, SegmentOutput, registry,
};

struct TestSegment;

static TEST: TestSegment = TestSegment;

inventory::submit! {
    Registration { segment: &TEST }
}

impl Segment for TestSegment {
    fn name(&self) -> &'static str {
        "test"
    }

    fn behavior_schema(&self) -> schemars::Schema {
        schemars::schema_for!(EmptyBehavior)
    }

    fn parse_behavior(
        &self,
        _: Option<&serde_json::Value>,
    ) -> anyhow::Result<Box<dyn SegmentBehavior>> {
        Ok(Box::new(TestBehavior))
    }
}

struct TestBehavior;

#[derive(schemars::JsonSchema)]
struct EmptyBehavior;

impl SegmentBehavior for TestBehavior {
    fn render(&self, _: &RenderContext) -> Option<SegmentOutput> {
        Some(SegmentOutput {
            content: "test".to_string(),
        })
    }
}

#[test]
fn a_third_registered_segment_is_visible() {
    assert!(registry().contains_key("test"));
}
