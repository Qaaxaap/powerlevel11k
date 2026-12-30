//! Resolve one layout item into styled spans.

use std::collections::BTreeMap;

use anyhow::{Result, anyhow};

use crate::async_runtime::{AsyncCache, AsyncTarget, behavior_id};
use crate::config::compile::{CompiledItem, CompiledSegment, CompiledTheme};
use crate::config::raw::{Icon, IconBefore, IconMode, IconPadding, IconSpec};
use crate::icons;
use crate::segments::{Behavior, RenderContext};

use super::presentation::{self, ResolvedPart, ResolvedStyle};
use super::template;
use super::width::sanitize_text;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StyledSpan {
    pub(crate) text: String,
    pub(crate) style: ResolvedStyle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Block {
    pub(crate) spans: Vec<StyledSpan>,
    pub(crate) base: ResolvedStyle,
    pub(crate) joined: bool,
}

impl Block {
    pub(crate) fn visible(&self) -> bool {
        self.spans.iter().any(|span| !span.text.is_empty())
    }
}

/// Render one layout item using the compiled presentation and its segment behavior.
pub(crate) fn render_item(
    theme: &CompiledTheme,
    item: &CompiledItem,
    context: &RenderContext,
    cache: &AsyncCache,
    target: AsyncTarget,
    mode: IconMode,
    right_column: bool,
) -> Result<Block> {
    let segment = theme
        .segments
        .get(&item.segment)
        .ok_or_else(|| anyhow!("compiled theme has no segment {:?}", item.segment))?;
    let is_async = matches!(&item.behavior, Behavior::Async(_));
    let rendered = match &item.behavior {
        Behavior::Sync(behavior) => behavior.render(context),
        Behavior::Async(behavior) => {
            let id = behavior_id(behavior);
            if cache.failed(id) {
                // A failed asynchronous computation is hidden by the engine; the behavior's
                // render hook is not asked to invent an error state or extra text.
                Ok(None)
            } else {
                let view = cache.view(id, target);
                behavior.render(context, view)
            }
        }
    };
    let output = match rendered {
        Ok(Some(output)) => output,
        Ok(None) if is_async => {
            // An asynchronous segment that returns no output is hidden as a whole. A configured
            // content template must not render empty variables for a non-repository, a disabled
            // workdir, a failed computation or a hidden test segment, and instance icon/parts
            // must not leak through. Synchronous segments may return None while their layout
            // text/parts still render, so this rule is limited to asynchronous behaviors.
            let empty = crate::segments::SegmentOutput::default();
            let resolved = presentation::resolve(item, segment, &empty, &theme.defaults);
            return Ok(Block {
                spans: Vec::new(),
                base: resolved.style,
                joined: item.joined,
            });
        }
        Ok(None) => crate::segments::SegmentOutput::default(),
        Err(error) => {
            log::warn!("segment {} failed: {error:#}", item.segment);
            crate::segments::SegmentOutput::default()
        }
    };
    let resolved = presentation::resolve(item, segment, &output, &theme.defaults);
    let base = resolved.style.clone();

    let content = render_content(theme, item, segment, &output, &resolved, &context.env, mode);
    let icon = resolved
        .icon
        .as_ref()
        .and_then(|spec| icon_text(theme, spec, mode))
        .map(|text| {
            (
                text,
                ResolvedStyle {
                    fg: resolved.icon_fg.clone(),
                    bg: base.bg.clone(),
                    bold: base.bold,
                },
            )
        });
    let left = render_part(
        resolved.parts.left.as_ref(),
        &output.variables,
        &context.env,
    );
    let right = render_part(
        resolved.parts.right.as_ref(),
        &output.variables,
        &context.env,
    );
    let has_content = content.iter().any(|span| !span.text.is_empty());
    let has_icon = icon.is_some();
    let middle = if has_icon && has_content {
        match resolved.parts.middle.as_ref() {
            Some(part) => render_part(Some(part), &output.variables, &context.env),
            None => Some((" ".to_owned(), base.clone())),
        }
    } else {
        None
    };
    let icon_before = match resolved.icon_before_content {
        IconBefore::Bool(value) => value,
        IconBefore::Auto(_) => !right_column,
    };
    let padding = icon_padding(theme.separators.icon_padding);
    let add_padding = has_icon
        && match padding {
            IconPadding::None => false,
            IconPadding::Moderate => has_content,
            IconPadding::Always => true,
        };

    let mut spans = Vec::new();
    if let Some((text, style)) = left {
        push(&mut spans, text, style);
    }
    if icon_before {
        if let Some((text, style)) = icon {
            push(&mut spans, text, style);
        }
        if add_padding {
            push(&mut spans, " ".to_owned(), base.clone());
        }
        if let Some((text, style)) = middle {
            push(&mut spans, text, style);
        }
        spans.extend(content);
    } else {
        spans.extend(content);
        if let Some((text, style)) = middle {
            push(&mut spans, text, style);
        }
        if add_padding {
            push(&mut spans, " ".to_owned(), base.clone());
        }
        if let Some((text, style)) = icon {
            push(&mut spans, text, style);
        }
    }
    if let Some((text, style)) = right {
        push(&mut spans, text, style);
    }
    Ok(Block {
        spans,
        base,
        joined: item.joined,
    })
}

/// Resolve the icon mode from the theme or, when it is absent, from the process locale.
pub(crate) fn icon_mode(theme: &CompiledTheme) -> IconMode {
    theme.icon_mode.unwrap_or_else(|| {
        if locale_is_utf8() {
            IconMode::Nerdfont
        } else {
            IconMode::Ascii
        }
    })
}

/// The icon mode needs the locale's codeset, so read the raw variables. `sys_locale` strips the
/// encoding and turns `C.UTF-8` into `C`.
fn locale_is_utf8() -> bool {
    ["LC_ALL", "LC_CTYPE", "LANG"]
        .into_iter()
        .find_map(|name| {
            std::env::var(name)
                .ok()
                .filter(|value| !value.trim().is_empty())
        })
        .is_some_and(|locale| locale_str_is_utf8(&locale))
}

fn locale_str_is_utf8(locale: &str) -> bool {
    let codeset = locale
        .rsplit_once('.')
        .map(|(_, codeset)| codeset)
        .unwrap_or("")
        .split('@')
        .next()
        .unwrap_or("");
    codeset.eq_ignore_ascii_case("utf-8") || codeset.eq_ignore_ascii_case("utf8")
}

fn push(spans: &mut Vec<StyledSpan>, text: String, style: ResolvedStyle) {
    let text = sanitize_text(&text);
    if !text.is_empty() {
        spans.push(StyledSpan { text, style });
    }
}

#[allow(clippy::too_many_arguments)]
fn render_content(
    theme: &CompiledTheme,
    item: &CompiledItem,
    segment: &CompiledSegment,
    output: &crate::segments::SegmentOutput,
    resolved: &presentation::ResolvedPresentation,
    env: &crate::env::EnvironmentSnapshot,
    mode: IconMode,
) -> Vec<StyledSpan> {
    // Configured content replaces the segment's spans. A loading placeholder bypasses it: a
    // template has no conditional syntax and would otherwise hide the loading text entirely.
    if let Some(template) = &resolved.content
        && !output.placeholder
    {
        let text = sanitize_text(&template::render(template, &output.variables, env));
        if text.is_empty() {
            return Vec::new();
        }
        if !output.override_content {
            return vec![StyledSpan {
                text,
                style: resolved.style.clone(),
            }];
        }
    }
    let mut spans = Vec::new();
    for span in &output.spans {
        let style = presentation::resolve_style(
            &item.presentation,
            &segment.presentation,
            &output.states,
            span.role,
            &theme.defaults,
        );
        if let Some(icon) = &span.icon
            && let Some(glyph) = icon_text(theme, icon, mode)
        {
            push(&mut spans, glyph, style.clone());
        }
        push(&mut spans, span.text.clone(), style);
    }
    spans
}

fn render_part(
    part: Option<&ResolvedPart>,
    variables: &BTreeMap<&'static str, String>,
    env: &crate::env::EnvironmentSnapshot,
) -> Option<(String, ResolvedStyle)> {
    let part = part?;
    let text = sanitize_text(&template::render(&part.text, variables, env));
    if text.is_empty() {
        return None;
    }
    Some((
        text,
        ResolvedStyle {
            fg: part.fg.clone(),
            bg: part.bg.clone(),
            bold: part.bold,
        },
    ))
}

fn icon_text(theme: &CompiledTheme, spec: &IconSpec, mode: IconMode) -> Option<String> {
    let custom = match spec {
        IconSpec::Name(name) if name.is_empty() => return None,
        IconSpec::Name(name) => theme.icons.get(name),
        IconSpec::Inline(icon) => Some(icon),
    };
    if let Some(icon) = custom {
        return custom_slot(icon, mode);
    }
    let IconSpec::Name(name) = spec else {
        return None;
    };
    let glyphs = icons::lookup(name)?;
    let active = icons::glyph(glyphs, mode);
    (!active.is_empty()).then(|| active.to_owned())
}

fn custom_slot(icon: &Icon, mode: IconMode) -> Option<String> {
    let active = match mode {
        IconMode::Nerdfont => icon.nf.as_deref(),
        IconMode::Compatible => icon.compat.as_deref(),
        IconMode::Ascii => icon.ascii.as_deref(),
    };
    let slot = active.or(icon.nf.as_deref())?;
    (!slot.is_empty()).then(|| slot.to_owned())
}

fn icon_padding(padding: Option<IconPadding>) -> IconPadding {
    padding.unwrap_or(IconPadding::Moderate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Color;
    use crate::config::raw::ThemeFile;

    fn compile(source: &str) -> CompiledTheme {
        toml::from_str::<ThemeFile>(source)
            .expect("theme parses")
            .compile()
            .expect("theme compiles")
    }

    fn blocks(theme: &CompiledTheme, mode: IconMode, right: bool) -> Block {
        render_item(
            theme,
            &theme.layout.left[0][0],
            &RenderContext::new("/tmp", crate::shell::Shell::Zsh, 100, 24),
            &AsyncCache::default(),
            AsyncTarget::Header,
            mode,
            right,
        )
        .expect("item renders")
    }

    fn texts(block: &Block) -> String {
        block.spans.iter().map(|span| span.text.as_str()).collect()
    }

    #[test]
    fn renders_content_with_the_base_style() {
        let theme = compile(
            r#"
                version = 1

                [layout]
                left = [["dir"]]
                right = []
                [segments.dir]
                fg = 1
                [segments.dir.states.NOT_WRITABLE]
                fg = 2
            "#,
        );
        let block = blocks(&theme, IconMode::Nerdfont, false);
        assert_eq!(texts(&block), "\u{f115}  /tmp");
        assert_eq!(block.base.fg, Color::Ansi(1));
    }

    #[test]
    fn icon_modes_use_the_selected_slot_and_explicit_padding() {
        let theme = compile(
            r#"
                version = 1

                [layout]
                left = [[{ text = "hi", icon = "star", parts = { middle = "" } }]]
                right = []

                [icons.star]
                nf = "N"
                compat = "C"
                ascii = "A"

                [separators]
                icon-padding = "none"
            "#,
        );
        assert_eq!(texts(&blocks(&theme, IconMode::Nerdfont, false)), "Nhi");
        assert_eq!(texts(&blocks(&theme, IconMode::Compatible, false)), "Chi");
        assert_eq!(texts(&blocks(&theme, IconMode::Ascii, false)), "Ahi");
    }

    #[test]
    fn icon_padding_follows_none_moderate_always_and_icon_order() {
        let theme = compile(
            r#"
                version = 1

                [layout]
                left = [[{ segment = "dir", icon = "star", icon-before-content = false, parts = { middle = "" } }]]
                right = []

                [icons.star]
                nf = "N"
                compat = "C"
                ascii = "A"

                [separators]
                icon-padding = "always"
            "#,
        );
        let block = blocks(&theme, IconMode::Nerdfont, false);
        assert_eq!(texts(&block), "/tmp N");

        let always_without_content = compile(
            r#"
                version = 1

                [layout]
                left = [[{ text = "", icon = "star", parts = { middle = "" } }]]
                right = []

                [icons.star]
                nf = "N"

                [separators]
                icon-padding = "always"
            "#,
        );
        assert_eq!(
            texts(&blocks(&always_without_content, IconMode::Nerdfont, false)),
            "N "
        );
    }

    #[test]
    fn custom_icon_falls_back_to_nf_when_the_active_slot_is_absent() {
        let theme = compile(
            r#"
                version = 1

                [layout]
                left = [[{ text = "hi", icon = "star", parts = { middle = "" } }]]
                right = []

                [icons.star]
                nf = "N"
                ascii = "A"

                [separators]
                icon-padding = "none"
            "#,
        );
        assert_eq!(texts(&blocks(&theme, IconMode::Nerdfont, false)), "Nhi");
        assert_eq!(texts(&blocks(&theme, IconMode::Ascii, false)), "Ahi");
        assert_eq!(texts(&blocks(&theme, IconMode::Compatible, false)), "Nhi");
    }

    #[test]
    fn parts_render_around_the_icon_and_keep_their_own_styles() {
        let theme = compile(
            r#"
                version = 1

                [layout]
                left = [[{
                    segment = "dir",
                    icon = "star",
                    parts = { left = { text = "L", fg = 3 }, middle = "M", right = { text = "R", fg = 4 } }
                }]]
                right = []

                [icons.star]
                nf = "N"

                [separators]
                icon-padding = "none"
            "#,
        );
        let block = blocks(&theme, IconMode::Nerdfont, false);
        assert_eq!(texts(&block), "LNM/tmpR");
        assert_eq!(
            block
                .spans
                .iter()
                .find(|span| span.text == "L")
                .unwrap()
                .style
                .fg,
            Color::Ansi(3)
        );
        assert_eq!(
            block
                .spans
                .iter()
                .find(|span| span.text == "R")
                .unwrap()
                .style
                .fg,
            Color::Ansi(4)
        );
    }

    #[test]
    fn explicit_moderate_padding_stacks_with_the_default_middle_space() {
        let theme = compile(
            r#"
                version = 1

                [layout]
                left = [[{ text = "hi", icon = "star" }]]
                right = []

                [icons.star]
                nf = "N"

                [separators]
                icon-padding = "moderate"
            "#,
        );
        assert_eq!(texts(&blocks(&theme, IconMode::Nerdfont, false)), "N  hi");
    }

    #[test]
    fn locale_codesets_select_the_icon_mode() {
        assert!(locale_str_is_utf8("en_US.UTF-8"));
        assert!(locale_str_is_utf8("C.utf8"));
        assert!(locale_str_is_utf8("C.UTF-8@euro"));
        assert!(!locale_str_is_utf8("C"));
        assert!(!locale_str_is_utf8("POSIX"));

        let explicit = compile(
            r#"
                version = 1
                icon-mode = "compatible"
                [layout]
                left = [["dir"]]
                right = []
            "#,
        );
        assert_eq!(icon_mode(&explicit), IconMode::Compatible);
    }

    #[test]
    fn explicit_empty_parts_and_icon_are_hidden() {
        let theme = compile(
            r#"
                version = 1

                [layout]
                left = [[{ segment = "dir", icon = "", parts = { left = "", right = "" } }]]
                right = []
            "#,
        );
        let block = blocks(&theme, IconMode::Nerdfont, false);
        assert_eq!(texts(&block), "/tmp");
    }

    #[test]
    fn control_characters_are_sanitized_before_width_and_painting() {
        let theme = compile(
            r#"
                version = 1

                [layout]
                left = [[{ text = "A\nB\tC" }]]
                right = []
            "#,
        );
        let block = blocks(&theme, IconMode::Nerdfont, false);
        assert_eq!(texts(&block), "A?B?C");
    }

    #[test]
    fn first_visible_block_style_and_right_column_order_are_available() {
        let theme = compile(
            r#"
                version = 1

                [layout]
                left = [["dir"]]
                right = []
            "#,
        );
        let right = blocks(&theme, IconMode::Nerdfont, true);
        assert_eq!(texts(&right), "/tmp  \u{f115}");
        assert!(right.visible());
    }

    #[test]
    fn env_template_reads_the_prompt_snapshot_and_context_keeps_static() {
        use std::sync::Arc;

        use crate::env::EnvironmentSnapshot;

        let theme = compile(
            r#"
                version = 1

                [layout]
                left = [[{ text = "E:{env:P11K_TEST_ENV}" }]]
                right = []
            "#,
        );
        let prompt = Arc::new(
            EnvironmentSnapshot::parse(b"P11K_TEST_ENV=prompt-value\0").expect("prompt snapshot"),
        );
        let static_env = Arc::new(
            EnvironmentSnapshot::parse(b"P11K_TEST_ENV=static-value\0").expect("static snapshot"),
        );
        let context = RenderContext::with_env(
            "/tmp",
            crate::shell::Shell::Zsh,
            100,
            24,
            Arc::clone(&prompt),
            Arc::clone(&static_env),
        );
        let block = render_item(
            &theme,
            &theme.layout.left[0][0],
            &context,
            &AsyncCache::default(),
            AsyncTarget::Header,
            IconMode::Nerdfont,
            false,
        )
        .expect("item renders");
        assert_eq!(texts(&block), "E:prompt-value");
        assert_eq!(context.env.get_str("P11K_TEST_ENV"), Some("prompt-value"));
        assert_eq!(
            context.env_static.get_str("P11K_TEST_ENV"),
            Some("static-value")
        );
    }
}
