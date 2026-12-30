//! The registry must see a segment registered outside the library.

use p11k_engine::segments::{
    Behavior, InputRow, Registration, RenderContext, Segment, SegmentBehavior, SegmentOutput,
    SegmentSpan, registry,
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

    fn behavior_schema(&self) -> schemars::Schema {
        schemars::schema_for!(TestConfig)
    }

    fn parse_behavior(&self, value: Option<&serde_json::Value>) -> anyhow::Result<Behavior> {
        let config = match value {
            Some(value) => serde_json::from_value::<TestConfig>(value.clone())?,
            None => TestConfig::default(),
        };
        Ok(Behavior::Sync(std::sync::Arc::new(TestBehavior {
            content: config.content,
            suffix: config.suffix,
        })))
    }
}

#[derive(Default, serde::Deserialize, schemars::JsonSchema)]
struct TestConfig {
    #[serde(default)]
    content: String,
    #[serde(default)]
    suffix: String,
}

struct TestBehavior {
    content: String,
    suffix: String,
}

impl SegmentBehavior for TestBehavior {
    fn render(&self, _: &RenderContext) -> anyhow::Result<Option<SegmentOutput>> {
        Ok(Some(SegmentOutput {
            spans: vec![SegmentSpan {
                text: format!("{}{}", self.content, self.suffix),
                role: None,
                icon: None,
            }],
            states: Vec::new(),
            variables: std::collections::BTreeMap::new(),
            icon: None,
            placeholder: false,
            override_content: false,
        }))
    }
}

#[test]
fn a_third_registered_segment_is_visible() {
    assert!(registry().contains_key("test"));
}

#[test]
fn behavior_overlays_the_segment_definition() {
    use p11k_engine::config::raw::ThemeFile;
    use p11k_engine::segments::RenderContext;

    let theme: ThemeFile = toml::from_str(
        r#"
            version = 1

            [layout]
            left = [[
              "test",
              { segment = "test", behavior = { content = "instance" } },
              { segment = "test", behavior = {} },
            ]]
            right = []

            [segments.test.behavior]
            content = "definition"
            suffix = "!"
        "#,
    )
    .expect("theme parses");

    let compiled = theme.compile().expect("theme compiles");
    let context = RenderContext::new("/", p11k_engine::shell::Shell::Bash, 80, 24);
    let plain = &compiled.layout.left[0][0];
    let overridden = &compiled.layout.left[0][1];
    let empty = &compiled.layout.left[0][2];
    assert_eq!(
        plain
            .behavior
            .as_sync()
            .expect("sync behavior")
            .render(&context)
            .expect("render")
            .expect("output")
            .spans[0]
            .text
            .clone(),
        "definition!"
    );
    assert_eq!(
        overridden
            .behavior
            .as_sync()
            .expect("sync behavior")
            .render(&context)
            .expect("render")
            .expect("output")
            .spans[0]
            .text
            .clone(),
        "instance!"
    );
    assert_eq!(
        empty
            .behavior
            .as_sync()
            .expect("sync behavior")
            .render(&context)
            .expect("render")
            .expect("output")
            .spans[0]
            .text
            .clone(),
        "definition!"
    );
}
