//! Temporary text-only header adapter over the compiled theme.
//!
//! The styled renderer replaces this. Until then, this adapter keeps the existing
//! four-shell header test running on the new config model. It renders the first
//! left row only; the input row, right column, later rows, parts, icons, styles
//! and state overlays belong to the styled renderer.

use std::path::Path;

use crate::config::compile::CompiledTheme;
use crate::config::template::{Template, Token};
use crate::segments::RenderContext;

/// The first header row as plain text, until the styled renderer takes over.
pub(crate) fn text_line(theme: &CompiledTheme, cwd: &Path) -> Option<String> {
    let line = theme.layout.left.first()?;
    let context = RenderContext { cwd };
    let mut text = String::new();
    for item in line {
        let content = item.presentation.content.as_ref().or_else(|| {
            theme
                .segments
                .get(&item.segment)
                .and_then(|segment| segment.presentation.content.as_ref())
        });
        if let Some(template) = content {
            text.push_str(&render_template(template, cwd));
            continue;
        }
        if let Some(output) = item.behavior.render(&context) {
            for span in output.spans {
                text.push_str(&span.text);
            }
        }
    }
    (!text.is_empty()).then_some(text)
}

fn render_template(template: &Template, cwd: &Path) -> String {
    let mut out = String::new();
    for token in template.tokens() {
        match token {
            Token::Literal(value) => out.push_str(value),
            Token::Environment(name) => {
                // `{env:VAR}` reads the engine-start environment, inherited from
                // the shell that started the engine. Prompt-time shell env needs
                // the announce channel.
                if let Some(value) = std::env::var_os(name) {
                    out.push_str(&value.to_string_lossy());
                }
            }
            Token::Variable(name) if name.as_str() == "cwd" => {
                out.push_str(&cwd.display().to_string());
            }
            // The full variable channel lands with the segment output. Until then a
            // declared variable without a value expands to an empty string.
            Token::Variable(_) => {}
        }
    }
    out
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
