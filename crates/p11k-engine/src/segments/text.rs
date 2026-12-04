//! The static text segment.

use anyhow::{Result, bail};

use super::{Registration, RenderContext, Segment, SegmentBehavior, SegmentOutput};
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

    fn parse_behavior(
        &self,
        value: Option<&serde_json::Value>,
    ) -> Result<Box<dyn SegmentBehavior>> {
        if value.is_some() {
            bail!("{}", i18n::t("config-text-behavior-invalid"));
        }
        Ok(Box::new(TextBehavior))
    }
}

struct TextBehavior;

impl SegmentBehavior for TextBehavior {
    fn render(&self, _: &RenderContext) -> Option<SegmentOutput> {
        None
    }
}
