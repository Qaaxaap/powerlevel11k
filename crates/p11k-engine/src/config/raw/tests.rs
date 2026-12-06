use super::*;

const MINIMAL: &str = r#"
        version = 1

        [layout]
        left = [["dir"]]
        right = []
    "#;

#[test]
fn parses_the_minimal_file() {
    let theme: ThemeFile = toml::from_str(MINIMAL).expect("minimal config parses");
    assert_eq!(theme.version, 1);
    assert_eq!(theme.layout.left.len(), 1);
    assert!(theme.layout.input.is_none());
    assert!(theme.dir_classes.is_none());
}

#[test]
fn keeps_the_input_row() {
    let theme: ThemeFile = toml::from_str(
        r#"
                version = 1

                [layout]
                left = []
                right = []

                [layout.input]
                left = [["dir", { segment = "text", content = "> ", fg = 1 }]]
                right = [[]]
            "#,
    )
    .expect("input row parses");
    let input = theme.layout.input.expect("input table");
    let left = input.left.expect("left rows");
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].len(), 2);
    assert!(input.right.expect("right rows").iter().all(Vec::is_empty));
}

#[test]
fn distinguishes_absent_and_empty_dir_classes() {
    let absent: ThemeFile = toml::from_str(MINIMAL).expect("minimal config parses");
    assert!(absent.dir_classes.is_none());

    let empty: ThemeFile = toml::from_str(
        r#"
                version = 1
                dir-classes = []

                [layout]
                left = []
                right = []
            "#,
    )
    .expect("empty class table parses");
    assert!(empty.dir_classes.is_some_and(|classes| classes.is_empty()));
}

#[test]
fn rejects_unknown_top_level_keys() {
    let error = toml::from_str::<ThemeFile>(
        r#"
                version = 1
                shell = "zsh"

                [layout]
                left = []
                right = []
            "#,
    )
    .expect_err("unknown key must fail");
    assert!(error.to_string().contains("unknown field"), "{error}");
}

#[test]
fn rejects_unknown_instance_fields() {
    let error = toml::from_str::<ThemeFile>(
        r#"
                version = 1

                [layout]
                left = [[{ segment = "dir", unknown = 1 }]]
                right = []
            "#,
    )
    .expect_err("unknown instance field must fail");
    assert!(error.to_string().contains("unknown field"), "{error}");
}

#[test]
fn rejects_text_plus_content() {
    let error = toml::from_str::<ThemeFile>(
        r#"
                version = 1

                [layout]
                left = [[{ text = "a", content = "b" }]]
                right = []
            "#,
    )
    .expect_err("text and content must not coexist");
    assert!(
        error
            .to_string()
            .contains(&i18n::t("config-text-content-conflict")),
        "{error}"
    );
}

#[test]
fn rejects_a_non_boolean_joined() {
    let error = toml::from_str::<ThemeFile>(
        r#"
                version = 1

                [layout]
                left = [[{ segment = "dir", joined = "yes" }]]
                right = []
            "#,
    )
    .expect_err("joined must be boolean");
    assert!(
        error
            .to_string()
            .contains(&i18n::t("config-layout-instance-joined")),
        "{error}"
    );
}

#[test]
fn parses_states_roles_and_parts() {
    let theme: ThemeFile = toml::from_str(
        r#"
                version = 1

                [layout]
                left = [[{ segment = "dir", states = { WORK = { fg = 2 } } }]]
                right = []

                [segments.dir]
                content = "{cwd}"
                icon = ""
                parts = { left = { text = "in ", fg = 8 }, middle = " " }
                [segments.dir.roles.ANCHOR]
                fg = 1
            "#,
    )
    .expect("presentation parses");
    let dir = theme.segments.get("dir").expect("dir definition");
    assert!(dir.parts.left.is_some());
    assert!(dir.roles.contains_key("ANCHOR"));
}
