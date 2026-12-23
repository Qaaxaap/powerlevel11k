use anyhow::{Context, Result, bail};

use super::super::raw::{Item, LayoutFile, Presentation, TextItem};
use super::behavior::{compile_behavior, is_empty_behavior, merged_behavior};
use super::presentation::{compile_presentation, compile_text_presentation};
use super::types::{
    CompileContext, CompiledInput, CompiledItem, CompiledLayout, CompiledSegment, Metadata,
};
use super::{internal_error, unknown_segment};
use crate::i18n;
use crate::segments::{self, BehaviorContext, InputRow};
use std::collections::BTreeSet;

pub(super) fn compile_layout(
    layout: &LayoutFile,
    context: &CompileContext<'_>,
) -> Result<CompiledLayout> {
    let left = compile_rows(&layout.left, "layout.left", context, false)?;
    let right = compile_rows(&layout.right, "layout.right", context, false)?;
    let input = layout
        .input
        .as_ref()
        .map(|input| compile_input(input, context))
        .transpose()?;
    Ok(CompiledLayout {
        left,
        right,
        input,
        prompt_add_newline: layout.prompt_add_newline,
        show_ruler: layout.show_ruler,
        transient_prompt: layout.transient_prompt,
        right_indent: layout.right_indent,
    })
}

fn compile_rows(
    rows: &[Vec<Item>],
    path: &str,
    context: &CompileContext<'_>,
    input: bool,
) -> Result<Vec<Vec<CompiledItem>>> {
    rows.iter()
        .enumerate()
        .map(|(row_index, row)| {
            row.iter()
                .enumerate()
                .map(|(item_index, item)| {
                    compile_item(
                        item,
                        &format!("{path}[{row_index}][{item_index}]"),
                        context,
                        input,
                    )
                })
                .collect()
        })
        .collect()
}

fn compile_input(
    input: &super::super::raw::InputFile,
    context: &CompileContext<'_>,
) -> Result<CompiledInput> {
    let compile_side =
        |rows: &Option<Vec<Vec<Item>>>, side: &str| -> Result<Option<Vec<CompiledItem>>> {
            let Some(rows) = rows else {
                return Ok(None);
            };
            let Some(row) = rows.first() else {
                return Ok(Some(Vec::new()));
            };
            let path = format!("layout.input.{side}");
            compile_rows(std::slice::from_ref(row), &path, context, true).map(|mut rows| rows.pop())
        };
    Ok(CompiledInput {
        left: compile_side(&input.left, "left")?,
        right: compile_side(&input.right, "right")?,
    })
}

pub(super) fn compile_item(
    item: &Item,
    path: &str,
    context: &CompileContext<'_>,
    input: bool,
) -> Result<CompiledItem> {
    match item {
        Item::Segment(name) => compile_segment_item(name, false, None, path, context, input),
        Item::Instance(instance) => compile_segment_item(
            &instance.segment,
            instance.joined,
            Some(&instance.presentation),
            path,
            context,
            input,
        ),
        Item::Text(item) => compile_text_item(item, path, context, input),
    }
}

struct ResolvedUse<'a> {
    meta: &'a Metadata,
    segment: &'a dyn segments::Segment,
    compiled: &'a CompiledSegment,
}

fn resolve_use<'a>(
    name: &str,
    context: &'a CompileContext<'_>,
    input: bool,
) -> Result<ResolvedUse<'a>> {
    let meta = context
        .metadata
        .get(name)
        .ok_or_else(|| anyhow::anyhow!(unknown_segment(name)))?;
    if input && meta.input_row == InputRow::No {
        bail!(
            "{}",
            i18n::t_args("config-input-row-unsupported", &[("segment", name)])
        );
    }
    let segment = segments::registry().get(name).copied().ok_or_else(|| {
        internal_error(&format!("segment \"{name}\" is missing from the registry"))
    })?;
    let compiled = context.segments.get(name).ok_or_else(|| {
        internal_error(&format!(
            "segment \"{name}\" is missing from the compiled layout"
        ))
    })?;
    Ok(ResolvedUse {
        meta,
        segment,
        compiled,
    })
}

fn compile_segment_item(
    name: &str,
    joined: bool,
    presentation: Option<&Presentation>,
    path: &str,
    context: &CompileContext<'_>,
    input: bool,
) -> Result<CompiledItem> {
    let resolved = resolve_use(name, context, input).with_context(|| path.to_owned())?;
    let default = Presentation::default();
    let raw = presentation.unwrap_or(&default);
    let presentation = compile_presentation(name, path, raw, resolved.meta, context.icons)?;
    let behavior = if raw.behavior.is_none() || is_empty_behavior(raw.behavior.as_ref()) {
        resolved.compiled.behavior.clone()
    } else {
        let behavior_context = BehaviorContext {
            known_icons: context.icons,
            vcs_remote_icons: context.vcs_remote_icons,
        };
        compile_behavior(
            resolved.segment,
            merged_behavior(
                context.behaviors.get(name).and_then(Option::as_ref),
                raw.behavior.as_ref(),
            )
            .as_ref(),
            path,
            &behavior_context,
        )?
    };
    Ok(CompiledItem {
        segment: name.to_owned(),
        joined,
        presentation,
        behavior,
    })
}

fn compile_text_item(
    item: &TextItem,
    path: &str,
    context: &CompileContext<'_>,
    input: bool,
) -> Result<CompiledItem> {
    let resolved = resolve_use("text", context, input).with_context(|| path.to_owned())?;
    let presentation = compile_text_presentation(item, path, resolved.meta, context.icons)?;
    let behavior = if item.behavior.is_none() || is_empty_behavior(item.behavior.as_ref()) {
        resolved.compiled.behavior.clone()
    } else {
        let behavior_context = BehaviorContext {
            known_icons: context.icons,
            vcs_remote_icons: context.vcs_remote_icons,
        };
        compile_behavior(
            resolved.segment,
            merged_behavior(
                context.behaviors.get("text").and_then(Option::as_ref),
                item.behavior.as_ref(),
            )
            .as_ref(),
            path,
            &behavior_context,
        )?
    };
    Ok(CompiledItem {
        segment: "text".to_owned(),
        joined: item.joined,
        presentation,
        behavior,
    })
}

pub(super) fn layout_segment_names(layout: &LayoutFile) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for rows in [&layout.left, &layout.right] {
        for row in rows {
            for item in row {
                collect_item_name(item, &mut names);
            }
        }
    }
    if let Some(input) = &layout.input {
        for rows in [&input.left, &input.right].into_iter().flatten() {
            for row in rows {
                for item in row {
                    collect_item_name(item, &mut names);
                }
            }
        }
    }
    names
}

fn collect_item_name(item: &Item, names: &mut BTreeSet<String>) {
    match item {
        Item::Segment(name) => {
            names.insert(name.clone());
        }
        Item::Instance(instance) => {
            names.insert(instance.segment.clone());
        }
        Item::Text(_) => {
            names.insert("text".to_owned());
        }
    }
}
