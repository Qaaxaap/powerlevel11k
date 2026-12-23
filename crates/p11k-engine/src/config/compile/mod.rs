//! Compile a raw theme against the segment registry.

use std::collections::BTreeMap;

use anyhow::Result;

use super::raw::{Presentation, ThemeFile};
use crate::i18n;
use crate::segments::{self, BehaviorContext, Segment};

mod behavior;
mod layout;
mod metadata;
mod presentation;
mod types;

use behavior::compile_behavior;
use layout::{compile_layout, layout_segment_names};
use metadata::{build_metadata, known_icons, validate_dir_classes, validate_vcs_icons};
use presentation::compile_presentation;

pub use types::{
    CompiledInput, CompiledItem, CompiledLayout, CompiledPart, CompiledParts, CompiledPresentation,
    CompiledSegment, CompiledState, CompiledTheme,
};

use types::CompileContext;

impl ThemeFile {
    pub fn compile(self) -> Result<CompiledTheme> {
        self.validate()?;
        let registry = segments::registry();
        let metadata = build_metadata(&self.dir_classes, registry)?;
        let icons = known_icons(&self.icons)?;
        validate_dir_classes(&self.dir_classes, &icons)?;
        // A present `vcs-remote-icons` array replaces the built-in p10k domain map; an absent
        // key keeps the built-in map, matching `dir-classes` replacement semantics.
        let remote_icons = self
            .vcs_remote_icons
            .clone()
            .unwrap_or_else(segments::vcs::builtin_vcs_remote_icons);
        validate_vcs_icons(&remote_icons, &icons)?;
        let behavior_context = BehaviorContext {
            known_icons: &icons,
            vcs_remote_icons: &remote_icons,
        };
        let definition_behaviors: BTreeMap<String, Option<serde_json::Value>> = self
            .segments
            .iter()
            .map(|(name, presentation)| (name.clone(), presentation.behavior.clone()))
            .collect();

        let mut compiled = BTreeMap::new();
        for (name, raw_presentation) in &self.segments {
            let segment = resolve_segment(name, registry)?;
            let meta = metadata.get(name.as_str()).ok_or_else(|| {
                internal_error(&format!("metadata for segment \"{name}\" is missing"))
            })?;
            let path = format!("segments.{name}");
            let presentation = compile_presentation(name, &path, raw_presentation, meta, &icons)?;
            let behavior = compile_behavior(
                segment,
                raw_presentation.behavior.as_ref(),
                &path,
                &behavior_context,
            )?;
            compiled.insert(
                name.clone(),
                CompiledSegment {
                    presentation,
                    behavior,
                    states: meta.states.clone(),
                    roles: meta.roles.clone(),
                    variables: meta.variables.clone(),
                    input_row: meta.input_row,
                },
            );
        }
        for name in layout_segment_names(&self.layout) {
            if compiled.contains_key(&name) {
                continue;
            }
            let segment = resolve_segment(&name, registry)?;
            let meta = metadata.get(name.as_str()).ok_or_else(|| {
                internal_error(&format!("metadata for segment \"{name}\" is missing"))
            })?;
            let path = format!("segments.{name}");
            let presentation =
                compile_presentation(&name, &path, &Presentation::default(), meta, &icons)?;
            let behavior = compile_behavior(segment, None, &path, &behavior_context)?;
            compiled.insert(
                name,
                CompiledSegment {
                    presentation,
                    behavior,
                    states: meta.states.clone(),
                    roles: meta.roles.clone(),
                    variables: meta.variables.clone(),
                    input_row: meta.input_row,
                },
            );
        }

        let context = CompileContext {
            metadata: &metadata,
            icons: &icons,
            vcs_remote_icons: &remote_icons,
            segments: &compiled,
            behaviors: &definition_behaviors,
        };
        let layout = compile_layout(&self.layout, &context)?;
        Ok(CompiledTheme {
            defaults: self.defaults,
            icon_mode: self.icon_mode,
            layout,
            segments: compiled,
            separators: self.separators,
            frame: self.frame,
            ruler: self.ruler,
            icons: self.icons,
            dir_classes: self.dir_classes,
            vcs_remote_icons: remote_icons,
        })
    }
}

fn resolve_segment<'a>(
    name: &str,
    registry: &'a BTreeMap<&'static str, &'static dyn Segment>,
) -> Result<&'a dyn Segment> {
    registry
        .get(name)
        .copied()
        .ok_or_else(|| anyhow::anyhow!(unknown_segment(name)))
}

pub(super) fn unknown_segment(name: &str) -> String {
    i18n::t_args("config-unknown-segment", &[("segment", name)])
}

pub(super) fn internal_error(detail: &str) -> anyhow::Error {
    anyhow::anyhow!("internal compiler invariant failed: {detail}")
}

pub(super) fn behavior_error(name: &str, error: anyhow::Error) -> anyhow::Error {
    anyhow::anyhow!(i18n::t_args(
        "config-behavior-invalid",
        &[("segment", name), ("error", &error.to_string())]
    ))
}

#[cfg(test)]
mod tests;
