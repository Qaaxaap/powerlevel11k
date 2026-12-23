//! Configuration syntax fixtures from `docs/design/config.md`.

use p11k_engine::config::raw::ThemeFile;

#[test]
fn parses_the_full_spec_fixture() {
    let source = include_str!("fixtures/config/full.toml");
    let theme: ThemeFile = toml::from_str(source).expect("full fixture parses");
    theme.validate().expect("full fixture validates");
    assert_eq!(theme.version, 1);
    assert_eq!(theme.layout.left.len(), 2);
    assert_eq!(theme.layout.right.len(), 1);
    let input = theme.layout.input.expect("input row");
    let left = input.left.expect("input left");
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].len(), 2);
    assert!(input.right.expect("input right").is_empty());

    let dir = theme.segments.get("dir").expect("dir definition");
    assert_eq!(dir.content.as_deref(), Some("{cwd}"));
    assert!(dir.parts.left.is_some());
    assert!(dir.states.contains_key("WORK"));
    assert!(dir.roles.contains_key("ANCHOR"));
    assert!(dir.behavior.is_some());

    assert_eq!(theme.dir_classes.as_deref().map(<[_]>::len), Some(1));
    assert_eq!(theme.vcs_remote_icons.as_deref().map(<[_]>::len), Some(1));
}

#[test]
fn accepts_an_absent_optional_section() {
    let theme: ThemeFile = toml::from_str(
        r#"
            version = 1

            [layout]
            left = []
            right = []
        "#,
    )
    .expect("minimal config parses");
    assert!(theme.dir_classes.is_none());
    assert!(theme.segments.is_empty());
    assert!(theme.icons.is_empty());
}

#[test]
fn the_checked_in_schema_is_current() {
    let generated = p11k_engine::config::schema::config_schema();
    let mut expected = serde_json::to_string_pretty(&generated).expect("schema serializes as JSON");
    expected.push('\n');
    let checked_in = include_str!("../../../docs/reference/config.schema.json");
    assert_eq!(checked_in, expected);
}

#[test]
fn rejects_an_item_with_both_segment_and_text() {
    let error = toml::from_str::<ThemeFile>(
        r#"
            version = 1

            [layout]
            left = [[{ segment = "dir", text = "x" }]]
            right = []
        "#,
    )
    .expect_err("segment and text are mutually exclusive");
    assert!(
        error.to_string().contains("exactly one of segment or text"),
        "{error}"
    );
}

#[test]
fn rejects_an_item_with_neither_segment_nor_text() {
    let error = toml::from_str::<ThemeFile>(
        r#"
            version = 1

            [layout]
            left = [[{ fg = 1 }]]
            right = []
        "#,
    )
    .expect_err("an item must name a segment or provide text");
    assert!(
        error.to_string().contains("exactly one of segment or text"),
        "{error}"
    );
}

#[test]
fn validates_version_and_ruler_width() {
    let mut theme: ThemeFile = toml::from_str(
        r#"
            version = 1
            [layout]
            left = []
            right = []
        "#,
    )
    .expect("minimal config parses");
    theme.version = 2;
    assert!(theme.validate().is_err());

    let theme: ThemeFile = toml::from_str(
        r#"
            version = 1
            [layout]
            left = []
            right = []
            right-indent = 70000
        "#,
    )
    .expect("out-of-range right indent parses");
    assert!(theme.validate().is_err());

    let theme: ThemeFile = toml::from_str(
        r#"
            version = 1
            [layout]
            left = []
            right = []
            [ruler]
            char = "中"
        "#,
    )
    .expect("wide ruler parses");
    assert!(theme.validate().is_err());
}

#[test]
fn rejects_more_than_one_input_row() {
    let theme: ThemeFile = toml::from_str(
        r#"
            version = 1
            [layout]
            left = []
            right = []
            [layout.input]
            left = [["dir"], ["dir"]]
        "#,
    )
    .expect("two rows parse");
    assert!(theme.validate().is_err());
}
