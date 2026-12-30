use super::behavior::merged_behavior;
use super::layout::compile_item;
use super::types::{CompileContext, Metadata};
use crate::config::raw::Item;
use crate::config::raw::ThemeFile;
use crate::segments::InputRow;
use crate::segments::RenderContext;
use crate::shell::Shell;
use std::collections::{BTreeMap, BTreeSet};

fn parse(source: &str) -> ThemeFile {
    toml::from_str(source).expect("fixture parses")
}

fn compile_error(theme: ThemeFile) -> anyhow::Error {
    match theme.compile() {
        Ok(_) => panic!("theme must not compile"),
        Err(error) => error,
    }
}

#[test]
fn compiles_dir_and_text() {
    let theme = parse(
        r#"
                version = 1
                [layout]
                left = [["dir", { text = "> " }]]
                right = []
            "#,
    );
    let compiled = theme.compile().expect("fixture compiles");
    assert!(compiled.segments.contains_key("dir"));
    assert!(compiled.segments.contains_key("text"));
    assert_eq!(compiled.layout.left[0].len(), 2);
    assert_eq!(compiled.layout.left[0][1].segment, "text");
    let content = compiled.layout.left[0][1]
        .presentation
        .content
        .as_ref()
        .expect("text content is compiled");
    assert_eq!(
        content.tokens(),
        &[crate::config::template::Token::Literal("> ".into())]
    );
}

#[test]
fn next_header_refresh_scans_only_header_instances() {
    let context = RenderContext::new("/", Shell::Zsh, 80, 24);
    let header = parse(
        r#"
                version = 1
                [layout]
                left = [[{ segment = "time" }]]
                right = []
            "#,
    )
    .compile()
    .expect("header theme compiles");
    assert!(header.next_header_refresh(&context).is_some());

    let right_only = parse(
        r#"
                version = 1
                [layout]
                left = []
                right = [[{ segment = "time" }]]
            "#,
    )
    .compile()
    .expect("right header theme compiles");
    assert!(right_only.next_header_refresh(&context).is_some());

    let input_only = parse(
        r#"
                version = 1
                [layout]
                left = []
                right = []
                [layout.input]
                left = [[{ segment = "time" }]]
                right = []
            "#,
    )
    .compile()
    .expect("input-only theme compiles");
    assert!(input_only.next_header_refresh(&context).is_none());

    let disabled = parse(
        r#"
                version = 1
                [layout]
                left = [[{ segment = "time" }]]
                right = []
                [segments.time.behavior]
                realtime = false
            "#,
    )
    .compile()
    .expect("disabled realtime theme compiles");
    assert!(disabled.next_header_refresh(&context).is_none());

    let mixed = parse(
        r#"
                version = 1
                [layout]
                left = [[{ segment = "time" }]]
                right = []
                [layout.input]
                left = [[{ segment = "time" }]]
                right = []
            "#,
    )
    .compile()
    .expect("mixed theme compiles");
    assert!(mixed.next_header_refresh(&context).is_some());
}

#[test]
fn merges_behavior_tables_shallowly() {
    let definition = serde_json::json!({
        "content": "definition",
        "suffix": "!",
        "nested": { "left": true }
    });
    let instance = serde_json::json!({
        "content": "instance",
        "nested": { "right": true }
    });
    let merged = merged_behavior(Some(&definition), Some(&instance)).expect("merged");
    assert_eq!(merged["content"], "instance");
    assert_eq!(merged["suffix"], "!");
    assert_eq!(merged["nested"], serde_json::json!({ "right": true }));
}

#[test]
fn keeps_defaults_in_the_compiled_theme() {
    let theme = parse(
        r#"
                version = 1
                [defaults]
                fg = 42
                [layout]
                left = [["dir"]]
                right = []
            "#,
    );
    let compiled = theme.compile().expect("fixture compiles");
    assert_eq!(compiled.defaults.fg, Some(super::super::Color::Ansi(42)));
}

#[test]
fn absent_dir_classes_include_builtins() {
    let theme = parse(
        r#"
                version = 1
                [layout]
                left = [["dir"]]
                right = []
            "#,
    );
    let compiled = theme.compile().expect("fixture compiles");
    let states = &compiled.segments["dir"].states;
    assert!(states.contains("DEFAULT"));
    assert!(states.contains("HOME"));
    assert!(states.contains("DEFAULT_NOT_WRITABLE"));
}

#[test]
fn empty_dir_classes_disable_builtins() {
    let theme = parse(
        r#"
                version = 1
                dir-classes = []
                [layout]
                left = [["dir"]]
                right = []
            "#,
    );
    let compiled = theme.compile().expect("fixture compiles");
    let states = &compiled.segments["dir"].states;
    assert!(!states.contains("DEFAULT"));
    assert!(states.contains("NOT_WRITABLE"));
}

#[test]
fn rejects_an_invalid_dir_pattern() {
    let theme = parse(
        r#"
                version = 1
                [layout]
                left = [["dir"]]
                right = []
                [[dir-classes]]
                pattern = "["
                state = "WORK"
            "#,
    );
    assert!(theme.compile().is_err());
}

#[test]
fn rejects_an_invalid_icon_name() {
    let theme = parse(
        r#"
                version = 1
                [layout]
                left = [["dir"]]
                right = []
                [icons."Git"]
                nf = "x"
            "#,
    );
    assert!(theme.compile().is_err());
}

#[test]
fn rejects_an_invalid_state_name() {
    let theme = parse(
        r#"
                version = 1
                [layout]
                left = [["dir"]]
                right = []
                [[dir-classes]]
                pattern = "**"
                state = "work"
            "#,
    );
    assert!(theme.compile().is_err());
}

#[test]
fn rejects_invalid_role_names_and_keeps_the_roles_path() {
    let theme = parse(
        r#"
                version = 1
                [layout]
                left = [["dir"]]
                right = []
                [segments.dir.roles.anchor]
                fg = 1
            "#,
    );
    let error = compile_error(theme);
    let message = format!("{error:#}");
    assert!(message.contains("segments.dir.roles"), "{message}");
    assert!(message.contains("invalid role name"), "{message}");
}

#[test]
fn rejects_invalid_state_roles() {
    let theme = parse(
        r#"
                version = 1
                [layout]
                left = [["dir"]]
                right = []
                [segments.dir.states.NOT_WRITABLE.roles.anchor]
                fg = 1
            "#,
    );
    let error = compile_error(theme);
    assert!(format!("{error:#}").contains("invalid role name"));
}

#[test]
fn rejects_an_icon_with_invalid_syntax() {
    let theme = parse(
        r#"
                version = 1
                [layout]
                left = [["dir"]]
                right = []
                [segments.dir]
                icon = "Git"
            "#,
    );
    assert!(theme.compile().is_err());
}

#[test]
fn instance_template_errors_use_the_instance_path() {
    let theme = parse(
        r#"
                version = 1
                [layout]
                left = [[{ segment = "dir", content = "{nope}" }]]
                right = []
            "#,
    );
    let error = compile_error(theme);
    let message = format!("{error:#}");
    assert!(message.contains("layout.left[0][0].content"), "{message}");
}

#[test]
fn rejects_unknown_state() {
    let theme = parse(
        r#"
                version = 1
                [layout]
                left = [["dir"]]
                right = []
                [segments.dir.states.NOPE]
                fg = 1
            "#,
    );
    assert!(theme.compile().is_err());
}

#[test]
fn rejects_unknown_template_variable() {
    let theme = parse(
        r#"
                version = 1
                [layout]
                left = [["dir"]]
                right = []
                [segments.dir]
                content = "{nope}"
            "#,
    );
    assert!(theme.compile().is_err());
}

#[test]
fn rejects_unknown_icon() {
    let theme = parse(
        r#"
                version = 1
                [layout]
                left = [["dir"]]
                right = []
                [segments.dir]
                icon = "missing"
            "#,
    );
    assert!(theme.compile().is_err());
}

#[test]
fn compiles_instances_classes_and_input_rows() {
    let theme = parse(
        r#"
                version = 1
                [layout]
                left = [["dir", { text = "> " }]]
                right = []
                [layout.input]
                left = [["dir"]]
                [[dir-classes]]
                pattern = "~/work/**"
                state = "WORK"
                [segments.dir.behavior]
                shorten-dir-length = 2
                [segments.dir.states.WORK.roles.ANCHOR]
                fg = 2
            "#,
    );
    let compiled = theme.compile().expect("valid theme compiles");
    let dir = compiled.segments.get("dir").expect("dir");
    assert!(dir.states.contains("WORK"));
    assert!(dir.states.contains("WORK_NOT_WRITABLE"));
    assert!(compiled.layout.input.is_some());
}

#[test]
fn rejects_a_segment_that_cannot_render_in_the_input_row() {
    let mut metadata = BTreeMap::new();
    metadata.insert(
        "blocked".to_owned(),
        Metadata {
            states: BTreeSet::new(),
            roles: BTreeSet::new(),
            variables: Vec::new(),
            input_row: InputRow::No,
        },
    );
    let icons = BTreeSet::new();
    let segments = BTreeMap::new();
    let behaviors = BTreeMap::new();
    let context = CompileContext {
        metadata: &metadata,
        icons: &icons,
        vcs_remote_icons: &[],
        segments: &segments,
        behaviors: &behaviors,
    };
    assert!(
        compile_item(
            &Item::Segment("blocked".into()),
            "layout.input.left[0][0]",
            &context,
            true,
        )
        .is_err()
    );
}

#[test]
fn reports_a_missing_registry_entry_as_internal() {
    let mut metadata = BTreeMap::new();
    metadata.insert(
        "blocked".to_owned(),
        Metadata {
            states: BTreeSet::new(),
            roles: BTreeSet::new(),
            variables: Vec::new(),
            input_row: InputRow::Yes,
        },
    );
    let icons = BTreeSet::new();
    let segments = BTreeMap::new();
    let behaviors = BTreeMap::new();
    let context = CompileContext {
        metadata: &metadata,
        icons: &icons,
        vcs_remote_icons: &[],
        segments: &segments,
        behaviors: &behaviors,
    };
    let error = match compile_item(&Item::Segment("blocked".into()), "path", &context, false) {
        Ok(_) => panic!("missing registry entry must fail"),
        Err(error) => error,
    };
    let message = format!("{error:#}");
    assert!(
        message.contains("internal compiler invariant failed"),
        "{message}"
    );
    assert!(!message.contains("unknown segment"), "{message}");
}

#[test]
fn reports_a_missing_compiled_segment_as_internal() {
    let mut metadata = BTreeMap::new();
    metadata.insert(
        "dir".to_owned(),
        Metadata {
            states: BTreeSet::new(),
            roles: BTreeSet::new(),
            variables: Vec::new(),
            input_row: InputRow::Yes,
        },
    );
    let icons = BTreeSet::new();
    let segments = BTreeMap::new();
    let behaviors = BTreeMap::new();
    let context = CompileContext {
        metadata: &metadata,
        icons: &icons,
        vcs_remote_icons: &[],
        segments: &segments,
        behaviors: &behaviors,
    };
    let error = match compile_item(&Item::Segment("dir".into()), "path", &context, false) {
        Ok(_) => panic!("missing compiled segment must fail"),
        Err(error) => error,
    };
    let message = format!("{error:#}");
    assert!(
        message.contains("internal compiler invariant failed"),
        "{message}"
    );
    assert!(
        message.contains("missing from the compiled layout"),
        "{message}"
    );
}

#[test]
fn reports_an_unknown_segment_as_a_config_error() {
    let metadata = BTreeMap::new();
    let icons = BTreeSet::new();
    let segments = BTreeMap::new();
    let behaviors = BTreeMap::new();
    let context = CompileContext {
        metadata: &metadata,
        icons: &icons,
        vcs_remote_icons: &[],
        segments: &segments,
        behaviors: &behaviors,
    };
    let error = match compile_item(&Item::Segment("missing".into()), "path", &context, false) {
        Ok(_) => panic!("unknown segment must fail"),
        Err(error) => error,
    };
    let message = format!("{error:#}");
    assert!(message.contains("unknown segment"), "{message}");
    assert!(
        !message.contains("internal compiler invariant"),
        "{message}"
    );
}
