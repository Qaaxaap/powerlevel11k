use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use super::super::Color;
use super::super::raw::Role;
use super::super::raw::{
    BgColor, DirClass, FrameFile, Icon, IconMode, IconSpec, RulerFile, SeparatorFile, StyleFile,
    TransientPrompt, VcsRemoteIcon,
};
use super::super::template::Template;
use crate::segments::{Behavior, InputRow, RenderContext};

pub struct CompiledPart {
    pub text: Template,
    pub fg: Option<Color>,
    pub bg: Option<BgColor>,
    pub bold: Option<bool>,
}

pub struct CompiledParts {
    pub left: Option<CompiledPart>,
    pub middle: Option<CompiledPart>,
    pub right: Option<CompiledPart>,
}

pub struct CompiledState {
    pub fg: Option<Color>,
    pub bg: Option<BgColor>,
    pub bold: Option<bool>,
    pub icon: Option<IconSpec>,
    pub icon_fg: Option<Color>,
    pub icon_before_content: Option<super::super::raw::IconBefore>,
    pub content: Option<Template>,
    pub parts: CompiledParts,
    pub roles: BTreeMap<String, Role>,
}

/// Presentation values with templates already parsed.
pub struct CompiledPresentation {
    pub fg: Option<Color>,
    pub bg: Option<BgColor>,
    pub bold: Option<bool>,
    pub icon: Option<IconSpec>,
    pub icon_fg: Option<Color>,
    pub icon_before_content: Option<super::super::raw::IconBefore>,
    pub content: Option<Template>,
    pub parts: CompiledParts,
    pub roles: BTreeMap<String, Role>,
    pub states: BTreeMap<String, CompiledState>,
}

/// One layout item with its behavior parsed once.
pub struct CompiledItem {
    pub segment: String,
    pub joined: bool,
    pub presentation: CompiledPresentation,
    pub behavior: Behavior,
}

pub struct CompiledLayout {
    pub left: Vec<Vec<CompiledItem>>,
    pub right: Vec<Vec<CompiledItem>>,
    pub input: Option<CompiledInput>,
    pub prompt_add_newline: u32,
    pub show_ruler: bool,
    pub transient_prompt: TransientPrompt,
    pub right_indent: u32,
}

pub struct CompiledInput {
    pub left: Option<Vec<CompiledItem>>,
    pub right: Option<Vec<CompiledItem>>,
}

/// A segment definition after validation.
pub struct CompiledSegment {
    pub presentation: CompiledPresentation,
    pub behavior: Behavior,
    pub states: BTreeSet<String>,
    pub roles: BTreeSet<String>,
    pub variables: Vec<&'static str>,
    pub input_row: InputRow,
}

/// A validated theme. Layout items and templates are compiled; style fallback is still
/// resolved by the renderer.
pub struct CompiledTheme {
    pub defaults: StyleFile,
    pub icon_mode: Option<IconMode>,
    pub layout: CompiledLayout,
    pub segments: BTreeMap<String, CompiledSegment>,
    pub separators: SeparatorFile,
    pub frame: FrameFile,
    pub ruler: RulerFile,
    pub icons: BTreeMap<String, Icon>,
    pub dir_classes: Option<Vec<DirClass>>,
    pub vcs_remote_icons: Vec<VcsRemoteIcon>,
}

impl CompiledTheme {
    /// Earliest refresh deadline requested by any header segment. Input-row instances are
    /// intentionally excluded: the engine never repaints the editable input row.
    pub(crate) fn next_header_refresh(&self, context: &RenderContext) -> Option<Instant> {
        self.layout
            .left
            .iter()
            .chain(self.layout.right.iter())
            .flatten()
            .filter_map(|item| item.behavior.next_refresh(context))
            .min()
    }
}

pub(super) struct Metadata {
    pub(super) states: BTreeSet<String>,
    pub(super) roles: BTreeSet<String>,
    pub(super) variables: Vec<&'static str>,
    pub(super) input_row: InputRow,
}

pub(super) struct CompileContext<'a> {
    pub(super) metadata: &'a BTreeMap<String, Metadata>,
    pub(super) icons: &'a BTreeSet<String>,
    pub(super) vcs_remote_icons: &'a [VcsRemoteIcon],
    pub(super) segments: &'a BTreeMap<String, CompiledSegment>,
    pub(super) behaviors: &'a BTreeMap<String, Option<serde_json::Value>>,
}
