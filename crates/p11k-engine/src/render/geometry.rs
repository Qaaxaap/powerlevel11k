//! Prompt geometry shared by the renderer and the shell handshake.

use crate::config::compile::CompiledTheme;

/// One physical line reserved above the input row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HeaderLine {
    Blank,
    Ruler,
    Header {
        left: Option<usize>,
        right: Option<usize>,
        /// The original first header row, even when earlier rows were clipped.
        first: bool,
    },
}

/// The header lines that fit on the terminal, top to bottom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HeaderPlan {
    pub(crate) lines: Vec<HeaderLine>,
    pub(crate) right_indent: u32,
}

impl HeaderPlan {
    /// Build the reserved rows and clip them from the top so the input row stays visible.
    ///
    /// Blank rows are dropped first, then the ruler, then the earliest header rows. The terminal
    /// row count includes the input row, so at most `terminal_rows - 1` rows can be reserved.
    pub(crate) fn new(theme: &CompiledTheme, terminal_rows: u16) -> Self {
        let left = theme.layout.left.len();
        let right = theme.layout.right.len();
        let height = left.max(right);
        let blank_rows = theme.layout.prompt_add_newline as usize;
        let ruler_rows = usize::from(theme.layout.show_ruler);
        let declared = blank_rows.saturating_add(ruler_rows).saturating_add(height);
        let max_rows = usize::from(terminal_rows.saturating_sub(1));
        let visible = declared.min(max_rows);
        let start = declared - visible;
        let mut lines = Vec::with_capacity(visible);
        for logical in start..declared {
            if logical < blank_rows {
                lines.push(HeaderLine::Blank);
                continue;
            }
            if theme.layout.show_ruler && logical == blank_rows {
                lines.push(HeaderLine::Ruler);
                continue;
            }
            let index = logical - blank_rows - ruler_rows;
            let left = if left == height {
                Some(index)
            } else {
                index.checked_sub(height - left)
            };
            let right = (index < right).then_some(index);
            lines.push(HeaderLine::Header {
                left,
                right,
                first: index == 0,
            });
        }
        Self {
            lines,
            right_indent: theme.layout.right_indent,
        }
    }

    pub(crate) fn rows(&self) -> usize {
        self.lines.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::raw::ThemeFile;

    fn compile(source: &str) -> CompiledTheme {
        toml::from_str::<ThemeFile>(source)
            .expect("theme parses")
            .compile()
            .expect("theme compiles")
    }

    fn plan(theme: &CompiledTheme, rows: u16) -> Vec<HeaderLine> {
        HeaderPlan::new(theme, rows).lines
    }

    #[test]
    fn counts_the_tallest_column_ruler_and_blank_rows() {
        let theme = compile(
            r#"
                version = 1

                [layout]
                left = [["dir"], ["dir"]]
                right = [["text"]]
                prompt-add-newline = 2
                show-ruler = true
            "#,
        );
        let plan = HeaderPlan::new(&theme, 30);
        assert_eq!(plan.rows(), 5);
        assert_eq!(
            plan.lines,
            vec![
                HeaderLine::Blank,
                HeaderLine::Blank,
                HeaderLine::Ruler,
                HeaderLine::Header {
                    left: Some(0),
                    right: Some(0),
                    first: true,
                },
                HeaderLine::Header {
                    left: Some(1),
                    right: None,
                    first: false,
                },
            ]
        );
    }

    #[test]
    fn pairs_columns_by_padding_left_at_the_top_and_right_at_the_bottom() {
        let theme = compile(
            r#"
                version = 1

                [layout]
                left = [["dir"], ["text"], ["text"]]
                right = [["text"]]
            "#,
        );
        assert_eq!(
            plan(&theme, 30),
            vec![
                HeaderLine::Header {
                    left: Some(0),
                    right: Some(0),
                    first: true,
                },
                HeaderLine::Header {
                    left: Some(1),
                    right: None,
                    first: false,
                },
                HeaderLine::Header {
                    left: Some(2),
                    right: None,
                    first: false,
                },
            ]
        );

        let right_taller = compile(
            r#"
                version = 1

                [layout]
                left = [["dir"]]
                right = [["text"], ["text"]]
            "#,
        );
        assert_eq!(
            plan(&right_taller, 30),
            vec![
                HeaderLine::Header {
                    left: None,
                    right: Some(0),
                    first: true,
                },
                HeaderLine::Header {
                    left: Some(0),
                    right: Some(1),
                    first: false,
                },
            ]
        );
    }

    #[test]
    fn an_empty_layout_reserves_no_rows() {
        let theme = compile(
            r#"
                version = 1

                [layout]
                left = []
                right = []
            "#,
        );
        assert!(plan(&theme, 30).is_empty());
    }

    #[test]
    fn a_short_terminal_clips_top_rows_and_keeps_the_input_row_visible() {
        let theme = compile(
            r#"
                version = 1

                [layout]
                left = [["dir"], ["dir"]]
                right = [["text"]]
                prompt-add-newline = 2
                show-ruler = true
            "#,
        );
        assert_eq!(
            plan(&theme, 4),
            vec![
                HeaderLine::Ruler,
                HeaderLine::Header {
                    left: Some(0),
                    right: Some(0),
                    first: true,
                },
                HeaderLine::Header {
                    left: Some(1),
                    right: None,
                    first: false,
                },
            ]
        );
        assert_eq!(
            plan(&theme, 3),
            vec![
                HeaderLine::Header {
                    left: Some(0),
                    right: Some(0),
                    first: true,
                },
                HeaderLine::Header {
                    left: Some(1),
                    right: None,
                    first: false,
                },
            ]
        );
        assert_eq!(
            plan(&theme, 2),
            vec![HeaderLine::Header {
                left: Some(1),
                right: None,
                first: false,
            }]
        );
        assert!(plan(&theme, 1).is_empty());
        assert!(plan(&theme, 0).is_empty());
    }

    #[test]
    fn a_huge_blank_row_count_only_builds_the_visible_rows() {
        let theme = compile(
            r#"
                version = 1

                [layout]
                left = [["dir"]]
                right = []
                prompt-add-newline = 1000000
                show-ruler = true
            "#,
        );
        let lines = plan(&theme, 4);
        assert_eq!(lines.len(), 3);
        assert_eq!(
            lines,
            vec![
                HeaderLine::Blank,
                HeaderLine::Ruler,
                HeaderLine::Header {
                    left: Some(0),
                    right: None,
                    first: true,
                },
            ]
        );
    }
}
