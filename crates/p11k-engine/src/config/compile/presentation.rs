use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result};

use super::super::raw::{Part, Presentation, State, TextItem};
use super::super::template::Template;
use super::metadata::{validate_icon, validate_roles, validate_states};
use super::types::{CompiledPart, CompiledParts, CompiledPresentation, CompiledState, Metadata};

pub(super) fn compile_text_presentation(
    item: &TextItem,
    path: &str,
    meta: &Metadata,
    icons: &BTreeSet<String>,
) -> Result<CompiledPresentation> {
    validate_states("text", &item.states, meta).with_context(|| format!("{path}.states"))?;
    validate_roles("text", &item.roles, meta).with_context(|| format!("{path}.roles"))?;
    let content =
        Some(Template::parse(&item.text, &meta.variables).with_context(|| format!("{path}.text"))?);
    let parts = compile_parts(&item.parts, &meta.variables, &format!("{path}.parts"))?;
    if let Some(icon) = &item.icon {
        validate_icon(icon, icons).with_context(|| format!("{path}.icon"))?;
    }
    for (state_name, state) in &item.states {
        validate_state_children("text", state, state_name, path, meta, icons)?;
    }
    let mut states = BTreeMap::new();
    for (state_name, state) in &item.states {
        let compiled = compile_state(
            state,
            &meta.variables,
            &format!("{path}.states.{state_name}"),
        )?;
        states.insert(state_name.clone(), compiled);
    }
    Ok(CompiledPresentation {
        fg: item.fg.clone(),
        bg: item.bg.clone(),
        bold: item.bold,
        icon: item.icon.clone(),
        icon_fg: item.icon_fg.clone(),
        icon_before_content: item.icon_before_content,
        content,
        parts,
        roles: item.roles.clone(),
        states,
    })
}

pub(super) fn compile_presentation(
    name: &str,
    path: &str,
    presentation: &Presentation,
    meta: &Metadata,
    icons: &BTreeSet<String>,
) -> Result<CompiledPresentation> {
    validate_states(name, &presentation.states, meta).with_context(|| format!("{path}.states"))?;
    validate_roles(name, &presentation.roles, meta).with_context(|| format!("{path}.roles"))?;
    let content = presentation
        .content
        .as_ref()
        .map(|content| {
            Template::parse(content, &meta.variables).with_context(|| format!("{path}.content"))
        })
        .transpose()?;
    let parts = compile_parts(
        &presentation.parts,
        &meta.variables,
        &format!("{path}.parts"),
    )?;
    if let Some(icon) = &presentation.icon {
        validate_icon(icon, icons).with_context(|| format!("{path}.icon"))?;
    }
    let mut states = BTreeMap::new();
    for (state_name, state) in &presentation.states {
        validate_state_children(name, state, state_name, path, meta, icons)?;
        let compiled = compile_state(
            state,
            &meta.variables,
            &format!("{path}.states.{state_name}"),
        )?;
        states.insert(state_name.clone(), compiled);
    }
    Ok(CompiledPresentation {
        fg: presentation.fg.clone(),
        bg: presentation.bg.clone(),
        bold: presentation.bold,
        icon: presentation.icon.clone(),
        icon_fg: presentation.icon_fg.clone(),
        icon_before_content: presentation.icon_before_content,
        content,
        parts,
        roles: presentation.roles.clone(),
        states,
    })
}

fn validate_state_children(
    name: &str,
    state: &State,
    state_name: &str,
    path: &str,
    meta: &Metadata,
    icons: &BTreeSet<String>,
) -> Result<()> {
    validate_roles(name, &state.roles, meta)
        .with_context(|| format!("{path}.states.{state_name}.roles"))?;
    if let Some(icon) = &state.icon {
        validate_icon(icon, icons).with_context(|| format!("{path}.states.{state_name}.icon"))?;
    }
    Ok(())
}

fn compile_state(state: &State, variables: &[&str], path: &str) -> Result<CompiledState> {
    let content = state
        .content
        .as_ref()
        .map(|content| {
            Template::parse(content, variables).with_context(|| format!("{path}.content"))
        })
        .transpose()?;
    let parts = compile_parts(&state.parts, variables, &format!("{path}.parts"))?;
    Ok(CompiledState {
        fg: state.fg.clone(),
        bg: state.bg.clone(),
        bold: state.bold,
        icon: state.icon.clone(),
        icon_fg: state.icon_fg.clone(),
        icon_before_content: state.icon_before_content,
        content,
        parts,
        roles: state.roles.clone(),
    })
}

fn compile_parts(
    parts: &super::super::raw::Parts,
    variables: &[&str],
    path: &str,
) -> Result<CompiledParts> {
    let compile = |part: &Option<Part>, name: &str| -> Result<Option<CompiledPart>> {
        let Some(part) = part else {
            return Ok(None);
        };
        let (text, fg, bg, bold) = match part {
            Part::Text(text) => (text, None, None, None),
            Part::Styled(part) => (&part.text, part.fg.clone(), part.bg.clone(), part.bold),
        };
        let text = Template::parse(text, variables).with_context(|| format!("{path}.{name}"))?;
        Ok(Some(CompiledPart { text, fg, bg, bold }))
    };
    Ok(CompiledParts {
        left: compile(&parts.left, "left")?,
        middle: compile(&parts.middle, "middle")?,
        right: compile(&parts.right, "right")?,
    })
}
