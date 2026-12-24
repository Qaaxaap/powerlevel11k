//! Render the header rows and the input row for the prompt handshake.

use anyhow::Result;

use crate::async_runtime::{AsyncCache, AsyncTarget};
use crate::config::Color;
use crate::config::compile::CompiledTheme;
use crate::config::raw::{BgColor, FrameFile, FrameRow, IconMode, NoneColor, Part, StyleFile};
use crate::segments::RenderContext;
use crate::shell::Shell;

use super::geometry::{HeaderLine, HeaderPlan};
use super::item::{Block, StyledSpan, icon_mode, render_item};
use super::presentation::ResolvedStyle;
use super::prompt;
use super::row::{Side, StyledRow, render_row};
use super::width::{display_width, sanitize_text, truncate};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RenderedInput {
    pub(crate) left: String,
    pub(crate) right: String,
    /// Visible text of the left prompt, without shell encoding. VS Code's `P;Prompt`
    /// property expects prompt text rather than shell prompt syntax.
    pub(crate) plain_left: String,
    /// Visible column width of the left prompt.
    pub(crate) left_columns: usize,
    pub(crate) right_indent: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RenderedPrompt {
    pub(crate) header_rows: usize,
    pub(crate) right_indent: u32,
    pub(crate) header: Vec<StyledRow>,
    pub(crate) input: Option<RenderedInput>,
    /// Terminal geometry this prompt was rendered for. A pending ack rendered for an older size
    /// is re-rendered at paint time.
    pub(crate) columns: u16,
    pub(crate) rows: u16,
}

impl RenderedPrompt {
    /// A prompt with no header and no input row, used to mark the prompt start on the input row
    /// when p11k has no theme to draw but still owns the shell integration.
    pub(crate) fn marker_only(columns: u16, rows: u16) -> Self {
        Self {
            header_rows: 0,
            right_indent: 0,
            header: Vec::new(),
            input: None,
            columns,
            rows,
        }
    }

    pub(crate) fn ack(
        &self,
        generation: u64,
        fold: bool,
        transient_prompt: &str,
    ) -> crate::protocol::PromptAck {
        let (input_left, input_right, prompt_text) = self
            .input
            .as_ref()
            .map(|input| {
                (
                    input.left.clone(),
                    input.right.clone(),
                    input.plain_left.clone(),
                )
            })
            .unwrap_or_default();
        crate::protocol::PromptAck {
            header_rows: self.header_rows,
            fold,
            input_row: self.input.is_some(),
            input_left,
            input_right,
            right_indent: self.right_indent,
            generation,
            transient_prompt: transient_prompt.to_owned(),
            prompt_text,
            input_left_columns: self.input.as_ref().map_or(0, |input| input.left_columns),
        }
    }

    /// Rows the terminal reflow adds when this header is laid out at `columns`: every row wider
    /// than one line adds extra rows above the prompt. A signal repaint clears those extra rows
    /// before painting the header, because moving up by the header height alone would land below
    /// them.
    pub(crate) fn reflow_extra_rows(&self, columns: u16) -> usize {
        let columns = usize::from(columns.max(1));
        let rows: usize = self
            .header
            .iter()
            .map(|row| {
                let width: usize = row.spans.iter().map(|span| display_width(&span.text)).sum();
                if width == 0 {
                    1
                } else {
                    width.div_ceil(columns)
                }
            })
            .sum();
        rows.saturating_sub(self.header.len())
    }
}

pub(crate) fn marker_only_prompt(columns: u16, rows: u16) -> RenderedPrompt {
    RenderedPrompt::marker_only(columns, rows)
}

pub(crate) fn render_prompt(
    theme: &CompiledTheme,
    context: &RenderContext,
    cache: &AsyncCache,
) -> Result<RenderedPrompt> {
    let plan = HeaderPlan::new(theme, context.rows);
    let mode = icon_mode(theme);
    let header = render_header(theme, &plan, context, cache, mode, context.columns)?;
    let input = render_input(theme, context, cache, mode, context.shell)?;
    Ok(RenderedPrompt {
        header_rows: plan.rows(),
        right_indent: plan.right_indent,
        header,
        input,
        columns: context.columns,
        rows: context.rows,
    })
}

fn render_header(
    theme: &CompiledTheme,
    plan: &HeaderPlan,
    context: &RenderContext,
    cache: &AsyncCache,
    mode: IconMode,
    columns: u16,
) -> Result<Vec<StyledRow>> {
    let mut rows = Vec::with_capacity(plan.lines.len());
    for line in &plan.lines {
        let row = match line {
            HeaderLine::Blank => StyledRow::default(),
            HeaderLine::Ruler => ruler_row(theme, columns),
            HeaderLine::Header { left, right, first } => {
                let kind = if *first {
                    FrameKind::First
                } else {
                    FrameKind::Newline
                };
                let left_items = left
                    .and_then(|index| theme.layout.left.get(index))
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let right_items = right
                    .and_then(|index| theme.layout.right.get(index))
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let left_blocks = render_items(
                    theme,
                    left_items,
                    context,
                    cache,
                    AsyncTarget::Header,
                    mode,
                    false,
                )?;
                let right_blocks = render_items(
                    theme,
                    right_items,
                    context,
                    cache,
                    AsyncTarget::Header,
                    mode,
                    true,
                )?;
                let mut left_spans = frame_spans(theme, kind, FrameSide::Prefix);
                left_spans.extend(render_row(&left_blocks, Side::Left, &theme.separators).spans);
                let mut right_spans =
                    render_row(&right_blocks, Side::Right, &theme.separators).spans;
                right_spans.extend(frame_spans(theme, kind, FrameSide::Suffix));
                align_row(left_spans, right_spans, columns, plan.right_indent)
            }
        };
        rows.push(row);
    }
    Ok(rows)
}

fn render_input(
    theme: &CompiledTheme,
    context: &RenderContext,
    cache: &AsyncCache,
    mode: IconMode,
    shell: Shell,
) -> Result<Option<RenderedInput>> {
    let Some(input) = &theme.layout.input else {
        return Ok(None);
    };
    let left_items = input.left.as_deref().unwrap_or(&[]);
    let left_blocks = render_items(
        theme,
        left_items,
        context,
        cache,
        AsyncTarget::Input,
        mode,
        false,
    )?;
    let mut left_spans = frame_spans(theme, FrameKind::Last, FrameSide::Prefix);
    left_spans.extend(render_row(&left_blocks, Side::Left, &theme.separators).spans);

    let right_supported = matches!(shell, Shell::Zsh | Shell::Fish);
    let mut right_spans = Vec::new();
    if right_supported {
        if let Some(right_items) = input.right.as_deref() {
            let right_blocks = render_items(
                theme,
                right_items,
                context,
                cache,
                AsyncTarget::Input,
                mode,
                true,
            )?;
            right_spans = render_row(&right_blocks, Side::Right, &theme.separators).spans;
        }
        let suffix = frame_spans(theme, FrameKind::Last, FrameSide::Suffix);
        if right_spans.is_empty() {
            right_spans = suffix;
        } else {
            right_spans.extend(suffix);
        }
    }

    let plain_left: String = left_spans.iter().map(|span| span.text.as_str()).collect();
    let left_columns = left_spans
        .iter()
        .map(|span| display_width(&span.text))
        .sum();
    let left = prompt::encode_input(&left_spans, shell)?;
    let right = if right_supported {
        prompt::encode_input(&right_spans, shell)?
    } else {
        String::new()
    };
    Ok(Some(RenderedInput {
        left,
        right,
        plain_left,
        left_columns,
        right_indent: theme.layout.right_indent,
    }))
}

fn render_items(
    theme: &CompiledTheme,
    items: &[crate::config::compile::CompiledItem],
    context: &RenderContext,
    cache: &AsyncCache,
    target: AsyncTarget,
    mode: IconMode,
    right_column: bool,
) -> Result<Vec<Block>> {
    items
        .iter()
        .map(|item| render_item(theme, item, context, cache, target, mode, right_column))
        .collect()
}

fn ruler_row(theme: &CompiledTheme, columns: u16) -> StyledRow {
    let character = theme.ruler.char.as_deref().unwrap_or("─");
    if columns == 0 || character.is_empty() {
        return StyledRow::default();
    }
    let style = ResolvedStyle {
        fg: theme.ruler.fg.clone().unwrap_or(Color::Default),
        bg: BgColor::None(NoneColor::None),
        bold: false,
    };
    StyledRow {
        spans: vec![StyledSpan {
            text: character.repeat(usize::from(columns)),
            style,
        }],
    }
}

fn align_row(
    mut left: Vec<StyledSpan>,
    mut right: Vec<StyledSpan>,
    columns: u16,
    right_indent: u32,
) -> StyledRow {
    let columns = usize::from(columns);
    let left_width = spans_width(&left);
    let right_width = spans_width(&right);
    if right_width == 0 {
        return StyledRow {
            spans: truncate_spans(left, columns),
        };
    }
    let indent = usize::try_from(right_indent).unwrap_or(usize::MAX);
    let right_total = right_width.saturating_add(indent);
    if left_width.saturating_add(right_total) > columns {
        return StyledRow {
            spans: truncate_spans(left, columns),
        };
    }

    let gap = columns - left_width - right_total;
    let mut spans = Vec::with_capacity(left.len() + right.len() + 2);
    spans.append(&mut left);
    if gap > 0 {
        spans.push(StyledSpan {
            text: " ".repeat(gap),
            style: default_style(),
        });
    }
    spans.append(&mut right);
    if indent > 0 {
        spans.push(StyledSpan {
            text: " ".repeat(indent),
            style: default_style(),
        });
    }
    StyledRow { spans }
}

fn truncate_spans(spans: Vec<StyledSpan>, columns: usize) -> Vec<StyledSpan> {
    let mut out = Vec::new();
    let mut used = 0;
    for span in spans {
        if used >= columns {
            break;
        }
        let remaining = columns - used;
        let width = display_width(&span.text);
        if width <= remaining {
            used += width;
            if !span.text.is_empty() {
                out.push(span);
            }
            continue;
        }
        let text = truncate(&span.text, remaining);
        if !text.is_empty() {
            out.push(StyledSpan {
                text,
                style: span.style,
            });
        }
        break;
    }
    out
}

fn spans_width(spans: &[StyledSpan]) -> usize {
    spans.iter().map(|span| display_width(&span.text)).sum()
}

fn default_style() -> ResolvedStyle {
    ResolvedStyle {
        fg: Color::Default,
        bg: BgColor::None(NoneColor::None),
        bold: false,
    }
}

#[derive(Clone, Copy)]
enum FrameKind {
    First,
    Newline,
    Last,
}

#[derive(Clone, Copy)]
enum FrameSide {
    Prefix,
    Suffix,
}

fn frame_row(theme: &CompiledTheme, kind: FrameKind) -> &FrameRow {
    let frame: &FrameFile = &theme.frame;
    match kind {
        FrameKind::First => frame.first.as_ref(),
        FrameKind::Newline => frame.newline.as_ref(),
        FrameKind::Last => frame.last.as_ref(),
    }
    .unwrap_or(&EMPTY_FRAME_ROW)
}

static EMPTY_FRAME_ROW: FrameRow = FrameRow {
    prefix: None,
    suffix: None,
};

fn frame_spans(theme: &CompiledTheme, kind: FrameKind, side: FrameSide) -> Vec<StyledSpan> {
    let row = frame_row(theme, kind);
    let part = match side {
        FrameSide::Prefix => row.prefix.as_ref(),
        FrameSide::Suffix => row.suffix.as_ref(),
    };
    let Some(part) = part else {
        return Vec::new();
    };
    let (text, fg, bg, bold) = match part {
        Part::Text(text) => (text.as_str(), None, None, None),
        Part::Styled(part) => (
            part.text.as_str(),
            part.fg.as_ref(),
            part.bg.as_ref(),
            part.bold,
        ),
    };
    if text.is_empty() {
        return Vec::new();
    }
    let text = sanitize_text(text);
    if text.is_empty() {
        return Vec::new();
    }
    let style = frame_style(theme, fg, bg, bold);
    vec![StyledSpan { text, style }]
}

fn frame_style(
    theme: &CompiledTheme,
    fg: Option<&Color>,
    bg: Option<&BgColor>,
    bold: Option<bool>,
) -> ResolvedStyle {
    let frame = &theme.frame.style;
    let defaults: &StyleFile = &theme.defaults;
    ResolvedStyle {
        fg: fg
            .cloned()
            .or_else(|| frame.fg.clone())
            .or_else(|| defaults.fg.clone())
            .unwrap_or(Color::Default),
        bg: bg
            .cloned()
            .or_else(|| frame.bg.clone())
            .unwrap_or(BgColor::None(NoneColor::None)),
        bold: bold.or(frame.bold).or(defaults.bold).unwrap_or(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::raw::ThemeFile;
    use crate::protocol::PromptAck;

    const THEME: &str = r#"
        version = 1
        icon-mode = "ascii"

        [layout]
        left = [[{ text = "L1" }], [{ text = "L2" }]]
        right = [[{ text = "R1" }]]
        prompt-add-newline = 1
        show-ruler = true

        [layout.input]
        left = [[{ text = "IN" }]]
        right = [[{ text = "RP" }]]

        [separators.left]
        left-space = ""
        right-space = ""

        [separators.right]
        left-space = ""
        right-space = ""

        [frame.first]
        prefix = "F1"
        suffix = "S1"

        [frame.newline]
        prefix = "F2"
        suffix = "S2"

        [frame.last]
        prefix = "IL"
        suffix = "IS"
    "#;

    fn theme() -> CompiledTheme {
        toml::from_str::<ThemeFile>(THEME)
            .expect("theme parses")
            .compile()
            .expect("theme compiles")
    }

    fn render(shell: Shell, rows: u16) -> RenderedPrompt {
        render_prompt(
            &theme(),
            &RenderContext::new("/tmp", shell, 12, rows),
            &AsyncCache::default(),
        )
        .expect("prompt renders")
    }

    fn row_text(row: &StyledRow) -> String {
        row.spans.iter().map(|span| span.text.as_str()).collect()
    }

    #[test]
    fn header_rows_align_the_right_column_and_draw_frame_and_ruler() {
        let prompt = render(Shell::Zsh, 24);
        assert_eq!(prompt.header_rows, 4);
        let rows: Vec<String> = prompt.header.iter().map(row_text).collect();
        assert_eq!(rows[0], "");
        assert_eq!(rows[1], "────────────");
        assert_eq!(rows[2], "F1L1   R1S1 ");
        assert_eq!(rows[3], "F2L2     S2 ");
    }

    #[test]
    fn reflow_extra_rows_counts_wrapped_header_rows() {
        let prompt = render(Shell::Zsh, 24);
        assert_eq!(prompt.reflow_extra_rows(12), 0);
        // The ruler and each framed row are width 12; at width 6 every one of them takes two
        // physical rows, so three extra rows appear above the input line.
        assert_eq!(prompt.reflow_extra_rows(6), 3);
    }

    #[test]
    fn input_row_is_encoded_per_shell_and_right_is_ignored_without_a_right_prompt() {
        let zsh = render(Shell::Zsh, 24).input.expect("input row");
        assert_eq!(zsh.left, "ILIN");
        assert_eq!(zsh.right, "RPIS");
        assert_eq!(zsh.right_indent, 1);

        let fish = render(Shell::Fish, 24).input.expect("input row");
        assert_eq!(fish.left, "ILIN");
        assert_eq!(fish.right, "RPIS");

        let bash = render(Shell::Bash, 24).input.expect("input row");
        assert_eq!(bash.left, "ILIN");
        assert_eq!(bash.right, "");

        let pwsh = render(Shell::Pwsh, 24).input.expect("input row");
        assert_eq!(pwsh.left, "ILIN");
        assert_eq!(pwsh.right, "");
    }

    #[test]
    fn frame_last_suffix_is_omitted_when_there_is_no_right_prompt() {
        let theme = toml::from_str::<ThemeFile>(
            r#"
                version = 1
                [layout]
                left = [[{ text = "X" }]]
                right = []
                [layout.input]
                left = [[{ text = "L" }]]
                right = [[{ text = "R" }]]
                [frame.last]
                prefix = "["
                suffix = "]"
            "#,
        )
        .expect("theme parses")
        .compile()
        .expect("theme compiles");
        let input = |shell| {
            render_prompt(
                &theme,
                &RenderContext::new("/tmp", shell, 12, 24),
                &AsyncCache::default(),
            )
            .expect("prompt renders")
            .input
            .expect("input row")
        };

        let zsh = input(Shell::Zsh);
        assert_eq!((zsh.left.as_str(), zsh.right.as_str()), ("[ L ", " R ]"));
        let fish = input(Shell::Fish);
        assert_eq!((fish.left.as_str(), fish.right.as_str()), ("[ L ", " R ]"));
        let bash = input(Shell::Bash);
        assert_eq!((bash.left.as_str(), bash.right.as_str()), ("[ L ", ""));
        let pwsh = input(Shell::Pwsh);
        assert_eq!((pwsh.left.as_str(), pwsh.right.as_str()), ("[ L ", ""));
    }

    #[test]
    fn short_terminal_clips_the_top_rows_and_keeps_the_input_row() {
        let prompt = render(Shell::Zsh, 4);
        assert_eq!(prompt.header_rows, 3);
        let rows: Vec<String> = prompt.header.iter().map(row_text).collect();
        assert_eq!(rows[0], "────────────");
        assert_eq!(rows[1], "F1L1   R1S1 ");
        assert_eq!(rows[2], "F2L2     S2 ");
        assert!(prompt.input.is_some());

        let prompt = render(Shell::Zsh, 2);
        assert_eq!(prompt.header_rows, 1);
        assert_eq!(row_text(&prompt.header[0]), "F2L2     S2 ");
    }

    #[test]
    fn ack_marks_whether_the_input_row_exists() {
        let ack = render(Shell::Zsh, 24).ack(9, false, "❯ ");
        assert!(ack.input_row);
        assert_eq!(ack.input_left, "ILIN");
        assert_eq!(ack.input_right, "RPIS");
        assert_eq!(ack.right_indent, 1);
        assert_eq!(ack.generation, 9);
        assert_eq!(ack.prompt_text, "ILIN");

        let no_input = toml::from_str::<ThemeFile>(
            r#"
                version = 1
                [layout]
                left = [[{ text = "X" }]]
                right = []
            "#,
        )
        .expect("theme parses")
        .compile()
        .expect("theme compiles");
        let prompt = render_prompt(
            &no_input,
            &RenderContext::new("/tmp", Shell::Zsh, 12, 24),
            &AsyncCache::default(),
        )
        .expect("prompt renders");
        assert!(prompt.input.is_none());
        assert_eq!(
            prompt.ack(10, false, "❯ "),
            PromptAck {
                header_rows: 1,
                fold: false,
                input_row: false,
                input_left: String::new(),
                input_right: String::new(),
                right_indent: 1,
                generation: 10,
                transient_prompt: "❯ ".to_owned(),
                prompt_text: String::new(),
                input_left_columns: 0,
            }
        );
    }

    #[test]
    fn narrow_rows_drop_the_right_side_and_clip_the_left() {
        let left = vec![StyledSpan {
            text: "abcdef".to_owned(),
            style: default_style(),
        }];
        let right = vec![StyledSpan {
            text: "R".to_owned(),
            style: default_style(),
        }];
        assert_eq!(row_text(&align_row(left, right, 4, 1)), "abcd");

        let row = align_row(
            vec![StyledSpan {
                text: "ab".to_owned(),
                style: default_style(),
            }],
            vec![StyledSpan {
                text: "R".to_owned(),
                style: default_style(),
            }],
            6,
            1,
        );
        assert_eq!(row_text(&row), "ab  R ");
    }

    #[test]
    fn truncation_stops_after_the_first_partial_span() {
        let spans = vec![
            StyledSpan {
                text: "界界界".to_owned(),
                style: default_style(),
            },
            StyledSpan {
                text: "X".to_owned(),
                style: default_style(),
            },
        ];
        assert_eq!(
            row_text(&align_row(spans.clone(), Vec::new(), 5, 0)),
            "界界"
        );
        assert_eq!(row_text(&align_row(spans, Vec::new(), 1, 0)), "");
    }
}
