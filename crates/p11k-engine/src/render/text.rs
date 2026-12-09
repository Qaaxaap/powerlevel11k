//! Temporary text-only header adapter over the compiled theme.
//!
//! The styled renderer replaces this. Until then, this adapter keeps the existing
//! four-shell header test running on the new config model. It renders the first
//! left row as plain text: configured content, behavior spans and `parts.left` /
//! `parts.right`. The input row, right column, later rows, icons, styles,
//! `parts.middle` and icon-specific spacing belong to the styled renderer.

use std::path::Path;

use crate::config::compile::CompiledTheme;
use crate::segments::RenderContext;

use super::{presentation, template};

/// The first header row as plain text, until the styled renderer takes over.
pub(crate) fn text_line(theme: &CompiledTheme, cwd: &Path) -> Option<String> {
    let line = theme.layout.left.first()?;
    let context = RenderContext { cwd };
    let mut text = String::new();
    for item in line {
        let output = item.behavior.render(&context).unwrap_or_default();
        let Some(segment) = theme.segments.get(&item.segment) else {
            continue;
        };
        let resolved = presentation::resolve(item, segment, &output, &theme.defaults);
        if let Some(part) = &resolved.parts.left {
            text.push_str(&template::render(&part.text, &output.variables));
        }
        if let Some(content) = &resolved.content {
            text.push_str(&template::render(content, &output.variables));
        } else {
            for span in &output.spans {
                text.push_str(&span.text);
            }
        }
        // parts.middle needs an icon on its left; the text-only adapter does not
        // draw icons, so it belongs to the styled renderer.
        if let Some(part) = &resolved.parts.right {
            text.push_str(&template::render(&part.text, &output.variables));
        }
    }
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::raw::ThemeFile;
    use std::path::Path;

    fn compile(source: &str) -> CompiledTheme {
        let theme: ThemeFile = toml::from_str(source).expect("theme parses");
        theme.compile().expect("theme compiles")
    }

    #[test]
    fn renders_text_items_and_dir() {
        let theme = compile(
            r#"
                version = 1

                [layout]
                left = [[{ text = "prefix " }, "dir"]]
                right = []
            "#,
        );
        let line = text_line(&theme, Path::new("/tmp")).expect("header line");
        assert_eq!(line, "prefix /tmp");
    }

    #[test]
    fn configured_dir_content_uses_cwd() {
        let theme = compile(
            r#"
                version = 1

                [layout]
                left = [["dir"]]
                right = []

                [segments.dir]
                content = "in {cwd}"
            "#,
        );
        let line = text_line(&theme, Path::new("/tmp")).expect("header line");
        assert_eq!(line, "in /tmp");
    }

    #[test]
    fn parts_wrap_the_content() {
        let theme = compile(
            r#"
                version = 1

                [layout]
                left = [[{ segment = "dir", parts = { left = "[", right = "]" } }]]
                right = []
            "#,
        );
        let line = text_line(&theme, Path::new("/tmp")).expect("header line");
        assert_eq!(line, "[/tmp]");
    }

    #[test]
    fn empty_content_keeps_parts_visible() {
        let theme = compile(
            r#"
                version = 1

                [layout]
                left = [[{ segment = "dir", content = "", parts = { left = "<", right = ">" } }]]
                right = []
            "#,
        );
        let line = text_line(&theme, Path::new("/tmp")).expect("header line");
        assert_eq!(line, "<>");
    }

    #[test]
    fn part_templates_use_segment_variables() {
        let theme = compile(
            r#"
                version = 1

                [layout]
                left = [[{ segment = "dir", parts = { left = "{cwd}: " } }]]
                right = []
            "#,
        );
        let line = text_line(&theme, Path::new("/tmp")).expect("header line");
        assert_eq!(line, "/tmp: /tmp");
    }

    #[test]
    fn item_content_wins_over_segment_content() {
        let theme = compile(
            r#"
                version = 1

                [layout]
                left = [[{ segment = "text", content = "item" }]]
                right = []

                [segments.text]
                content = "segment"
            "#,
        );
        let line = text_line(&theme, Path::new("/tmp")).expect("header line");
        assert_eq!(line, "item");
    }

    #[test]
    fn bare_text_segment_uses_its_definition_content() {
        let theme = compile(
            r#"
                version = 1

                [layout]
                left = [["text"]]
                right = []

                [segments.text]
                content = "text"
            "#,
        );
        let line = text_line(&theme, Path::new("/tmp")).expect("header line");
        assert_eq!(line, "text");
    }

    #[test]
    fn empty_segment_content_hides_the_item() {
        let theme = compile(
            r#"
                version = 1

                [layout]
                left = [["text"]]
                right = []

                [segments.text]
                content = ""
            "#,
        );
        assert!(text_line(&theme, Path::new("/")).is_none());
    }

    #[test]
    fn empty_text_item_hides_the_item() {
        let theme = compile(
            r#"
                version = 1

                [layout]
                left = [[{ text = "" }]]
                right = []
            "#,
        );
        assert!(text_line(&theme, Path::new("/")).is_none());
    }

    #[test]
    fn unset_environment_variable_renders_empty() {
        let theme = compile(
            r#"
                version = 1

                [layout]
                left = [[{ text = "x{env:P11K_TEST_UNSET_ENVIRONMENT_VARIABLE}" }]]
                right = []
            "#,
        );
        let line = text_line(&theme, Path::new("/tmp")).expect("header line");
        assert_eq!(line, "x");
    }
}
