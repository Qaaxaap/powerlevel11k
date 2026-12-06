use anyhow::{Context, Result, bail};

use super::super::raw::{Item, LayoutFile, Presentation, TextItem};
use super::behavior::{compile_behavior, is_empty_behavior, merged_behavior};
use super::presentation::{compile_presentation, compile_text_presentation};
use super::types::{CompileContext, CompiledInput, CompiledItem, CompiledLayout, Metadata};
use super::unknown_segment;
use crate::i18n;
use crate::segments::{self, InputRow};
use std::collections::{BTreeMap, BTreeSet};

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

fn compile_segment_item(
    name: &str,
    joined: bool,
    presentation: Option<&Presentation>,
    path: &str,
    context: &CompileContext<'_>,
    input: bool,
) -> Result<CompiledItem> {
    validate_segment_use(name, context.metadata, input).with_context(|| path.to_owned())?;
    let meta = context.metadata.get(name).expect("metadata");
    let segment = segments::registry()
        .get(name)
        .copied()
        .expect("metadata comes from the registry");
    let default = Presentation::default();
    let raw = presentation.unwrap_or(&default);
    let presentation = compile_presentation(name, path, raw, meta, context.icons)?;
    let behavior = if raw.behavior.is_none() || is_empty_behavior(raw.behavior.as_ref()) {
        context
            .segments
            .get(name)
            .expect("segment is compiled from the layout")
            .behavior
            .clone()
    } else {
        compile_behavior(
            segment,
            merged_behavior(
                context.behaviors.get(name).and_then(Option::as_ref),
                raw.behavior.as_ref(),
            )
            .as_ref(),
            path,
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
    validate_segment_use("text", context.metadata, input).with_context(|| path.to_owned())?;
    let meta = context.metadata.get("text").expect("text is registered");
    let segment = segments::registry()
        .get("text")
        .copied()
        .expect("text is registered");
    let presentation = compile_text_presentation(item, path, meta, context.icons)?;
    let behavior = if item.behavior.is_none() || is_empty_behavior(item.behavior.as_ref()) {
        context
            .segments
            .get("text")
            .expect("text is compiled from the layout")
            .behavior
            .clone()
    } else {
        compile_behavior(
            segment,
            merged_behavior(
                context.behaviors.get("text").and_then(Option::as_ref),
                item.behavior.as_ref(),
            )
            .as_ref(),
            path,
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

pub(super) fn validate_segment_use(
    name: &str,
    metadata: &BTreeMap<String, Metadata>,
    input: bool,
) -> Result<()> {
    let Some(meta) = metadata.get(name) else {
        bail!("{}", unknown_segment(name));
    };
    if input && meta.input_row == InputRow::No {
        bail!(
            "{}",
            i18n::t_args("config-input-row-unsupported", &[("segment", name)])
        );
    }
    Ok(())
}
