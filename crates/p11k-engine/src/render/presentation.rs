//! Presentation fallback for one compiled layout item.

use std::borrow::Cow;

use crate::config::Color;
use crate::config::compile::{
    CompiledItem, CompiledPart, CompiledParts, CompiledPresentation, CompiledSegment, CompiledState,
};
use crate::config::raw::{AutoMode, BgColor, IconBefore, IconSpec, NoneColor, StyleFile};
use crate::config::template::Template;
use crate::segments::SegmentOutput;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedStyle {
    pub fg: Color,
    pub bg: BgColor,
    pub bold: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedPart {
    pub text: Template,
    pub fg: Color,
    pub bg: BgColor,
    pub bold: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ResolvedParts {
    pub left: Option<ResolvedPart>,
    /// `None` means the styled renderer applies the built-in one-space default when
    /// both an icon and content exist. An explicit empty part disables it.
    pub middle: Option<ResolvedPart>,
    pub right: Option<ResolvedPart>,
}

#[derive(Debug, Clone)]
pub(crate) struct ResolvedPresentation {
    pub content: Option<Template>,
    pub parts: ResolvedParts,
    pub style: ResolvedStyle,
    pub icon: Option<IconSpec>,
    pub icon_fg: Color,
    pub icon_before_content: IconBefore,
}

/// One level of the presentation fallback chain.
#[derive(Clone, Copy)]
enum Level<'a> {
    StateRole {
        state: &'a CompiledState,
        role: &'a str,
    },
    PresentationRole {
        presentation: &'a CompiledPresentation,
        role: &'a str,
    },
    State {
        state: &'a CompiledState,
    },
    Presentation {
        presentation: &'a CompiledPresentation,
    },
}

/// The order is the one documented in `config.md`: item state, item base, segment
/// state, segment base. A role inserts the role-specific layer before each base
/// layer at the same level.
fn push_side<'a>(
    levels: &mut Vec<Level<'a>>,
    presentation: &'a CompiledPresentation,
    states: &[Cow<'static, str>],
    role: Option<&'a str>,
) {
    if let Some(role) = role {
        for state in states {
            if let Some(state) = presentation.states.get(state.as_ref()) {
                levels.push(Level::StateRole { state, role });
            }
        }
        levels.push(Level::PresentationRole { presentation, role });
    }
    for state in states {
        if let Some(state) = presentation.states.get(state.as_ref()) {
            levels.push(Level::State { state });
        }
    }
    levels.push(Level::Presentation { presentation });
}

fn levels<'a>(
    item: &'a CompiledPresentation,
    segment: &'a CompiledPresentation,
    states: &[Cow<'static, str>],
    role: Option<&'a str>,
) -> Vec<Level<'a>> {
    let mut levels = Vec::new();
    push_side(&mut levels, item, states, role);
    push_side(&mut levels, segment, states, role);
    levels
}

fn pick<'a, T>(levels: &[Level<'a>], field: impl Fn(&Level<'a>) -> Option<&'a T>) -> Option<&'a T> {
    levels.iter().find_map(field)
}

fn style_fg<'a>(level: &Level<'a>) -> Option<&'a Color> {
    match level {
        Level::StateRole { state, role } => {
            state.roles.get(*role).and_then(|role| role.fg.as_ref())
        }
        Level::PresentationRole { presentation, role } => presentation
            .roles
            .get(*role)
            .and_then(|role| role.fg.as_ref()),
        Level::State { state } => state.fg.as_ref(),
        Level::Presentation { presentation } => presentation.fg.as_ref(),
    }
}

fn style_bg<'a>(level: &Level<'a>) -> Option<&'a BgColor> {
    match level {
        Level::StateRole { state, role } => {
            state.roles.get(*role).and_then(|role| role.bg.as_ref())
        }
        Level::PresentationRole { presentation, role } => presentation
            .roles
            .get(*role)
            .and_then(|role| role.bg.as_ref()),
        Level::State { state } => state.bg.as_ref(),
        Level::Presentation { presentation } => presentation.bg.as_ref(),
    }
}

fn style_bold<'a>(level: &Level<'a>) -> Option<&'a bool> {
    match level {
        Level::StateRole { state, role } => {
            state.roles.get(*role).and_then(|role| role.bold.as_ref())
        }
        Level::PresentationRole { presentation, role } => presentation
            .roles
            .get(*role)
            .and_then(|role| role.bold.as_ref()),
        Level::State { state } => state.bold.as_ref(),
        Level::Presentation { presentation } => presentation.bold.as_ref(),
    }
}

fn content_field<'a>(level: &Level<'a>) -> Option<&'a Template> {
    match level {
        Level::State { state } => state.content.as_ref(),
        Level::Presentation { presentation } => presentation.content.as_ref(),
        Level::StateRole { .. } | Level::PresentationRole { .. } => None,
    }
}

fn icon_field<'a>(level: &Level<'a>) -> Option<&'a IconSpec> {
    match level {
        Level::State { state } => state.icon.as_ref(),
        Level::Presentation { presentation } => presentation.icon.as_ref(),
        Level::StateRole { .. } | Level::PresentationRole { .. } => None,
    }
}

fn icon_fg_field<'a>(level: &Level<'a>) -> Option<&'a Color> {
    match level {
        Level::State { state } => state.icon_fg.as_ref(),
        Level::Presentation { presentation } => presentation.icon_fg.as_ref(),
        Level::StateRole { .. } | Level::PresentationRole { .. } => None,
    }
}

fn icon_before_field<'a>(level: &Level<'a>) -> Option<&'a IconBefore> {
    match level {
        Level::State { state } => state.icon_before_content.as_ref(),
        Level::Presentation { presentation } => presentation.icon_before_content.as_ref(),
        Level::StateRole { .. } | Level::PresentationRole { .. } => None,
    }
}

/// Resolve one layout item against its segment definition and the segment's output.
pub(crate) fn resolve(
    item: &CompiledItem,
    segment: &CompiledSegment,
    output: &SegmentOutput,
    defaults: &StyleFile,
) -> ResolvedPresentation {
    let states = &output.states;
    let style = resolve_style(
        &item.presentation,
        &segment.presentation,
        states,
        None,
        defaults,
    );
    let levels = levels(&item.presentation, &segment.presentation, states, None);
    let content = pick(&levels, content_field).cloned();
    let parts = ResolvedParts {
        left: resolve_part(&levels, &style, |parts| parts.left.as_ref()),
        middle: resolve_part(&levels, &style, |parts| parts.middle.as_ref()),
        right: resolve_part(&levels, &style, |parts| parts.right.as_ref()),
    };
    let icon = pick(&levels, icon_field)
        .cloned()
        .or_else(|| output.icon.map(|icon| IconSpec::Name(icon.to_owned())));
    let icon_fg = pick(&levels, icon_fg_field)
        .cloned()
        .unwrap_or_else(|| style.fg.clone());
    let icon_before_content = pick(&levels, icon_before_field)
        .copied()
        .unwrap_or(IconBefore::Auto(AutoMode::Auto));
    ResolvedPresentation {
        content,
        parts,
        style,
        icon,
        icon_fg,
        icon_before_content,
    }
}

/// Resolve the style of the base block or one role span.
pub(crate) fn resolve_style(
    item: &CompiledPresentation,
    segment: &CompiledPresentation,
    states: &[Cow<'static, str>],
    role: Option<&str>,
    defaults: &StyleFile,
) -> ResolvedStyle {
    let levels = levels(item, segment, states, role);
    style_from_levels(&levels, defaults)
}

fn style_from_levels(levels: &[Level<'_>], defaults: &StyleFile) -> ResolvedStyle {
    let fg = pick(levels, style_fg)
        .cloned()
        .or_else(|| defaults.fg.clone())
        .unwrap_or(Color::Default);
    let bg = pick(levels, style_bg)
        .cloned()
        .or_else(|| defaults.bg.clone())
        .unwrap_or(BgColor::None(NoneColor::None));
    let bold = pick(levels, style_bold)
        .copied()
        .or(defaults.bold)
        .unwrap_or(false);
    ResolvedStyle { fg, bg, bold }
}

fn resolve_part<'a>(
    levels: &[Level<'a>],
    style: &ResolvedStyle,
    select: impl Fn(&CompiledParts) -> Option<&CompiledPart>,
) -> Option<ResolvedPart> {
    let text = pick(levels, |level| match level {
        Level::State { state } => select(&state.parts).map(|part| &part.text),
        Level::Presentation { presentation } => select(&presentation.parts).map(|part| &part.text),
        Level::StateRole { .. } | Level::PresentationRole { .. } => None,
    })?
    .clone();
    let fg = pick(levels, |level| match level {
        Level::State { state } => select(&state.parts).and_then(|part| part.fg.as_ref()),
        Level::Presentation { presentation } => {
            select(&presentation.parts).and_then(|part| part.fg.as_ref())
        }
        Level::StateRole { .. } | Level::PresentationRole { .. } => None,
    })
    .cloned()
    .unwrap_or_else(|| style.fg.clone());
    let bg = pick(levels, |level| match level {
        Level::State { state } => select(&state.parts).and_then(|part| part.bg.as_ref()),
        Level::Presentation { presentation } => {
            select(&presentation.parts).and_then(|part| part.bg.as_ref())
        }
        Level::StateRole { .. } | Level::PresentationRole { .. } => None,
    })
    .cloned()
    .unwrap_or_else(|| style.bg.clone());
    let bold = pick(levels, |level| match level {
        Level::State { state } => select(&state.parts).and_then(|part| part.bold.as_ref()),
        Level::Presentation { presentation } => {
            select(&presentation.parts).and_then(|part| part.bold.as_ref())
        }
        Level::StateRole { .. } | Level::PresentationRole { .. } => None,
    })
    .copied()
    .unwrap_or(style.bold);
    Some(ResolvedPart { text, fg, bg, bold })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::compile::CompiledTheme;
    use crate::config::raw::ThemeFile;
    use crate::config::template::Token;
    use crate::segments::{RenderContext, SegmentSpan};
    use std::borrow::Cow;
    use std::path::Path;

    fn compile(source: &str) -> CompiledTheme {
        let theme: ThemeFile = toml::from_str(source).expect("theme parses");
        theme.compile().expect("theme compiles")
    }

    fn render_context(cwd: &Path) -> RenderContext {
        RenderContext::new(cwd, crate::shell::Shell::Zsh, 100, 24)
    }

    fn output(theme: &CompiledTheme, states: &[&'static str]) -> SegmentOutput {
        let item = &theme.layout.left[0][0];
        let mut output = item
            .behavior
            .as_sync()
            .expect("presentation test uses a synchronous segment")
            .render(&render_context(Path::new("/tmp")))
            .expect("segment renders")
            .unwrap_or_default();
        output.states = states.iter().map(|state| Cow::Borrowed(*state)).collect();
        output
    }

    fn resolved(theme: &CompiledTheme, states: &[&'static str]) -> ResolvedPresentation {
        let item = &theme.layout.left[0][0];
        let segment = &theme.segments["dir"];
        resolve(item, segment, &output(theme, states), &theme.defaults)
    }

    fn simple_theme(extra: &str) -> CompiledTheme {
        compile(&format!(
            r#"
                version = 1

                [layout]
                left = [["dir"]]
                right = []

                [segments.dir]
                fg = 3

                {extra}
            "#
        ))
    }

    #[test]
    fn base_style_uses_segment_then_defaults() {
        let theme = compile(
            r#"
                version = 1

                [defaults]
                fg = 1
                bg = 2
                bold = true

                [layout]
                left = [["dir"]]
                right = []

                [segments.dir]
                fg = 3
            "#,
        );
        let presentation = resolved(&theme, &[]);
        assert_eq!(presentation.style.fg, Color::Ansi(3));
        assert_eq!(presentation.style.bg, BgColor::Color(Color::Ansi(2)));
        assert!(presentation.style.bold);
    }

    #[test]
    fn instance_base_wins_over_a_segment_state() {
        let theme = compile(
            r#"
                version = 1

                [layout]
                left = [[{ segment = "dir", fg = 7 }]]
                right = []

                [segments.dir]
                fg = 3

                [segments.dir.states.NOT_WRITABLE]
                fg = 4
            "#,
        );
        let presentation = resolved(&theme, &["NOT_WRITABLE"]);
        assert_eq!(presentation.style.fg, Color::Ansi(7));
        assert_eq!(
            resolve_style(
                &theme.layout.left[0][0].presentation,
                &theme.segments["dir"].presentation,
                &[Cow::Borrowed("NOT_WRITABLE")],
                None,
                &theme.defaults,
            )
            .fg,
            Color::Ansi(7)
        );
    }

    #[test]
    fn segment_state_role_and_content_then_fall_back_to_defaults() {
        let theme = compile(
            r#"
                version = 1

                [defaults]
                fg = 1

                [layout]
                left = [["dir"]]
                right = []

                [segments.dir]
                fg = 3

                [segments.dir.states.NOT_WRITABLE]
                fg = 4
                content = "state"

                [segments.dir.states.NOT_WRITABLE.roles.ANCHOR]
                fg = 6
            "#,
        );
        let states = [Cow::Borrowed("NOT_WRITABLE")];
        let presentation = resolved(&theme, &["NOT_WRITABLE"]);
        assert_eq!(
            presentation.content.as_ref().map(|t| t.tokens().len()),
            Some(1)
        );
        let role = resolve_style(
            &theme.layout.left[0][0].presentation,
            &theme.segments["dir"].presentation,
            &states,
            Some("ANCHOR"),
            &theme.defaults,
        );
        assert_eq!(role.fg, Color::Ansi(6));
        assert_eq!(presentation.style.fg, Color::Ansi(4));
    }

    #[test]
    fn part_text_and_styles_resolve_independently() {
        let theme = compile(
            r#"
                version = 1

                [layout]
                left = [["dir"]]
                right = []

                [segments.dir.parts]
                left = { text = "base", fg = 8, bg = 2, bold = true }

                [segments.dir.states.NOT_WRITABLE.parts]
                left = "state"
            "#,
        );
        let presentation = resolved(&theme, &["NOT_WRITABLE"]);
        let left = presentation.parts.left.expect("left part");
        assert!(matches!(
            left.text.tokens(),
            [Token::Literal(value)] if value == "state"
        ));
        assert_eq!(left.fg, Color::Ansi(8));
        assert_eq!(left.bg, BgColor::Color(Color::Ansi(2)));
        assert!(left.bold);
    }

    #[test]
    fn instance_base_part_wins_over_a_segment_state_part() {
        let theme = compile(
            r#"
                version = 1

                [layout]
                left = [[{ segment = "dir", parts = { left = { text = "instance", fg = 7 } } }]]
                right = []

                [segments.dir.states.NOT_WRITABLE.parts]
                left = { text = "state", fg = 6 }
            "#,
        );
        let presentation = resolved(&theme, &["NOT_WRITABLE"]);
        let left = presentation.parts.left.expect("left part");
        assert!(matches!(
            left.text.tokens(),
            [Token::Literal(value)] if value == "instance"
        ));
        assert_eq!(left.fg, Color::Ansi(7));
    }

    #[test]
    fn instance_role_wins_over_segment_state_role() {
        let theme = compile(
            r#"
                version = 1

                [layout]
                left = [[{ segment = "dir", roles = { ANCHOR = { fg = 7 } } }]]
                right = []

                [segments.dir.states.NOT_WRITABLE.roles.ANCHOR]
                fg = 6
            "#,
        );
        let role = resolve_style(
            &theme.layout.left[0][0].presentation,
            &theme.segments["dir"].presentation,
            &[Cow::Borrowed("NOT_WRITABLE")],
            Some("ANCHOR"),
            &theme.defaults,
        );
        assert_eq!(role.fg, Color::Ansi(7));
    }

    #[test]
    fn item_state_role_wins_over_segment_state_role() {
        let theme = compile(
            r#"
                version = 1

                [layout]
                left = [[{ segment = "dir", states = { NOT_WRITABLE = { roles = { ANCHOR = { fg = 8 } } } } }]]
                right = []

                [segments.dir.states.NOT_WRITABLE.roles.ANCHOR]
                fg = 6
            "#,
        );
        let role = resolve_style(
            &theme.layout.left[0][0].presentation,
            &theme.segments["dir"].presentation,
            &[Cow::Borrowed("NOT_WRITABLE")],
            Some("ANCHOR"),
            &theme.defaults,
        );
        assert_eq!(role.fg, Color::Ansi(8));
    }

    #[test]
    fn state_icon_overrides_behavior_default_and_icon_fg_falls_back_to_style() {
        let theme = compile(
            r#"
                version = 1

                [layout]
                left = [["dir"]]
                right = []

                [segments.dir]
                fg = 3

                [segments.dir.states.NOT_WRITABLE]
                icon = "home"
            "#,
        );
        let presentation = resolved(&theme, &["NOT_WRITABLE"]);
        assert!(matches!(
            presentation.icon,
            Some(IconSpec::Name(ref name)) if name == "home"
        ));
        assert_eq!(presentation.icon_fg, Color::Ansi(3));
    }

    #[test]
    fn parts_and_icons_follow_the_same_chain() {
        let theme = compose_with_parts();
        let presentation = resolved(&theme, &["NOT_WRITABLE"]);
        assert_eq!(
            presentation
                .parts
                .left
                .as_ref()
                .map(|part| part.text.tokens().len()),
            Some(1)
        );
        assert!(matches!(
            presentation.icon,
            Some(IconSpec::Name(ref name)) if name == "folder"
        ));
        assert_eq!(presentation.icon_fg, Color::Ansi(5));
        assert_eq!(
            presentation.icon_before_content,
            IconBefore::Auto(AutoMode::Auto)
        );
    }

    fn compose_with_parts() -> CompiledTheme {
        compile(
            r#"
                version = 1

                [layout]
                left = [[{ segment = "dir", icon = "folder", icon-fg = 5 }]]
                right = []

                [segments.dir]
                icon = "home"

                [segments.dir.parts]
                left = "base"

                [segments.dir.states.NOT_WRITABLE.parts]
                left = "state"
            "#,
        )
    }

    #[test]
    fn behavior_default_icon_is_used_when_no_icon_is_configured() {
        let theme = simple_theme("");
        let presentation = resolved(&theme, &[]);
        assert!(matches!(
            presentation.icon,
            Some(IconSpec::Name(ref name)) if name == "folder"
        ));
    }

    #[test]
    fn built_in_style_is_the_last_fallback() {
        let theme = simple_theme("");
        let presentation = resolved(&theme, &[]);
        assert_eq!(presentation.style.fg, Color::Ansi(3));
        let theme = compile(
            r#"
                version = 1

                [layout]
                left = [["dir"]]
                right = []
            "#,
        );
        let presentation = resolved(&theme, &[]);
        assert_eq!(presentation.style.fg, Color::Default);
        assert_eq!(presentation.style.bg, BgColor::None(NoneColor::None));
        assert!(!presentation.style.bold);
    }

    #[test]
    fn empty_output_has_no_content_and_uses_behavior_spans() {
        let theme = simple_theme("");
        let item = &theme.layout.left[0][0];
        let segment = &theme.segments["dir"];
        let output = SegmentOutput {
            spans: vec![SegmentSpan {
                text: "cwd".to_owned(),
                role: None,
            }],
            ..SegmentOutput::default()
        };
        let presentation = resolve(item, segment, &output, &theme.defaults);
        assert!(presentation.content.is_none());
        assert_eq!(output.spans.len(), 1);
    }
}
