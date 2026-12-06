//! Compile a raw theme against the segment registry.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use anyhow::{Context, Result, bail, ensure};

use super::Color;
use super::raw::{
    BgColor, DirClass, FrameFile, Icon, IconMode, IconSpec, Item, LayoutFile, Part, Presentation,
    Role, RulerFile, SeparatorFile, State, StyleFile, TextItem, ThemeFile, VcsRemoteIcon,
};
use super::template::Template;
use crate::i18n;
use crate::segments::{self, InputRow, Segment, SegmentBehavior};

const BUILTIN_ICONS: &[&str] = &[
    "folder",
    "home",
    "home-sub",
    "etc",
    "git",
    "git-branch",
    "git-untracked",
    "git-commit",
    "user",
    "lock",
    "ok",
    "error",
    "star",
    "time",
];

const BUILTIN_DIR_CLASSES: &[&str] = &["HOME", "HOME_SUBFOLDER", "ETC", "DEFAULT"];

/// A parsed template attachment.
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
    pub icon_before_content: Option<super::raw::IconBefore>,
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
    pub icon_before_content: Option<super::raw::IconBefore>,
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
    pub behavior: Arc<dyn SegmentBehavior>,
}

pub struct CompiledLayout {
    pub left: Vec<Vec<CompiledItem>>,
    pub right: Vec<Vec<CompiledItem>>,
    pub input: Option<CompiledInput>,
    pub prompt_add_newline: u32,
    pub show_ruler: bool,
    pub right_indent: u32,
}

pub struct CompiledInput {
    pub left: Option<Vec<CompiledItem>>,
    pub right: Option<Vec<CompiledItem>>,
}

/// A segment definition after validation.
pub struct CompiledSegment {
    pub presentation: CompiledPresentation,
    pub behavior: Arc<dyn SegmentBehavior>,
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

struct Metadata {
    states: BTreeSet<String>,
    roles: BTreeSet<String>,
    variables: Vec<&'static str>,
    input_row: InputRow,
}

struct CompileContext<'a> {
    metadata: &'a BTreeMap<String, Metadata>,
    icons: &'a BTreeSet<String>,
    segments: &'a BTreeMap<String, CompiledSegment>,
    behaviors: &'a BTreeMap<String, Option<serde_json::Value>>,
}

impl ThemeFile {
    pub fn compile(self) -> Result<CompiledTheme> {
        self.validate()?;
        let registry = segments::registry();
        let metadata = build_metadata(&self.dir_classes, registry)?;
        let icons = known_icons(&self.icons)?;
        validate_dir_classes(&self.dir_classes, &icons)?;
        validate_vcs_icons(&self.vcs_remote_icons, &icons)?;
        let definition_behaviors: BTreeMap<String, Option<serde_json::Value>> = self
            .segments
            .iter()
            .map(|(name, presentation)| (name.clone(), presentation.behavior.clone()))
            .collect();

        let mut compiled = BTreeMap::new();
        for (name, raw_presentation) in &self.segments {
            let segment = resolve_segment(name, registry)?;
            let meta = metadata.get(name.as_str()).expect("metadata");
            let path = format!("segments.{name}");
            let presentation = compile_presentation(name, &path, raw_presentation, meta, &icons)?;
            let behavior = compile_behavior(segment, raw_presentation.behavior.as_ref(), &path)?;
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
            let meta = metadata.get(name.as_str()).expect("metadata");
            let path = format!("segments.{name}");
            let presentation =
                compile_presentation(&name, &path, &Presentation::default(), meta, &icons)?;
            let behavior = compile_behavior(segment, None, &path)?;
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
            vcs_remote_icons: self.vcs_remote_icons,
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

fn compile_behavior(
    segment: &dyn Segment,
    behavior: Option<&serde_json::Value>,
    path: &str,
) -> Result<Arc<dyn SegmentBehavior>> {
    segment
        .parse_behavior(behavior)
        .map_err(|error| behavior_error(segment.name(), error))
        .map(Arc::from)
        .with_context(|| format!("{path}.behavior"))
}

fn merged_behavior(
    definition: Option<&serde_json::Value>,
    instance: Option<&serde_json::Value>,
) -> Option<serde_json::Value> {
    match (definition, instance) {
        (None, None) => None,
        (Some(value), None) | (None, Some(value)) => Some(value.clone()),
        (Some(definition), Some(instance)) => {
            let (Some(definition), Some(instance)) = (definition.as_object(), instance.as_object())
            else {
                return Some(instance.clone());
            };
            let mut merged = definition.clone();
            for (key, value) in instance {
                merged.insert(key.clone(), value.clone());
            }
            Some(serde_json::Value::Object(merged))
        }
    }
}

fn is_empty_behavior(value: Option<&serde_json::Value>) -> bool {
    matches!(value, Some(serde_json::Value::Object(object)) if object.is_empty())
}

fn compile_layout(layout: &LayoutFile, context: &CompileContext<'_>) -> Result<CompiledLayout> {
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
    input: &super::raw::InputFile,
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

fn compile_item(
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

fn compile_text_presentation(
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

fn compile_presentation(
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
    parts: &super::raw::Parts,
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

fn validate_segment_use(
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

fn validate_states(name: &str, states: &BTreeMap<String, State>, meta: &Metadata) -> Result<()> {
    for state in states.keys() {
        ensure!(
            valid_state_name(state),
            "{}",
            i18n::t_args("config-state-name-invalid", &[("state", state.as_str())])
        );
        ensure!(
            meta.states.contains(state),
            "{}",
            i18n::t_args(
                "config-unknown-state",
                &[("segment", name), ("state", state.as_str())]
            )
        );
    }
    Ok(())
}

fn validate_roles(name: &str, roles: &BTreeMap<String, Role>, meta: &Metadata) -> Result<()> {
    for role in roles.keys() {
        ensure!(
            valid_role_name(role),
            "{}",
            i18n::t_args("config-role-name-invalid", &[("role", role.as_str())])
        );
        ensure!(
            meta.roles.contains(role),
            "{}",
            i18n::t_args(
                "config-unknown-role",
                &[("segment", name), ("role", role.as_str())]
            )
        );
    }
    Ok(())
}

fn validate_icon(icon: &IconSpec, known: &BTreeSet<String>) -> Result<()> {
    if let IconSpec::Name(name) = icon
        && !name.is_empty()
    {
        ensure!(
            valid_icon_name(name),
            "{}",
            i18n::t_args("config-icon-name-invalid", &[("icon", name)])
        );
        ensure!(
            known.contains(name),
            "{}",
            i18n::t_args("config-icon-unknown", &[("icon", name)])
        );
    }
    Ok(())
}

fn build_metadata(
    dir_classes: &Option<Vec<DirClass>>,
    registry: &BTreeMap<&'static str, &'static dyn Segment>,
) -> Result<BTreeMap<String, Metadata>> {
    let mut metadata = BTreeMap::new();
    for (name, segment) in registry {
        let mut states: BTreeSet<String> = segment.states().iter().map(|s| (*s).into()).collect();
        if *name == "dir" {
            add_dir_states(&mut states, dir_classes)?;
        }
        metadata.insert(
            (*name).to_owned(),
            Metadata {
                states,
                roles: segment.roles().iter().map(|r| (*r).into()).collect(),
                variables: segment.variables().to_vec(),
                input_row: segment.input_row(),
            },
        );
    }
    Ok(metadata)
}

fn add_dir_states(states: &mut BTreeSet<String>, classes: &Option<Vec<DirClass>>) -> Result<()> {
    let mut named = BTreeSet::new();
    match classes {
        Some(classes) => {
            for (class_index, class) in classes.iter().enumerate() {
                validate_dir_class(class).with_context(|| format!("dir-classes[{class_index}]"))?;
                if !named.insert(class.state.clone()) {
                    bail!(
                        "dir-classes[{class_index}]: {}",
                        i18n::t_args("config-duplicate-dir-class", &[("state", &class.state)])
                    );
                }
            }
        }
        None => {
            for state in BUILTIN_DIR_CLASSES {
                named.insert((*state).to_owned());
            }
        }
    }
    for class in named {
        states.insert(format!("{class}_NOT_WRITABLE"));
        states.insert(format!("{class}_NON_EXISTENT"));
        states.insert(class);
    }
    Ok(())
}

fn validate_dir_class(class: &DirClass) -> Result<()> {
    ensure!(
        !class.pattern.is_empty(),
        "{}",
        i18n::t("config-pattern-empty")
    );
    validate_glob(&class.pattern)?;
    ensure!(
        valid_state_name(&class.state),
        "{}",
        i18n::t_args("config-state-name-invalid", &[("state", &class.state)])
    );
    Ok(())
}

fn known_icons(icons: &BTreeMap<String, Icon>) -> Result<BTreeSet<String>> {
    let mut known: BTreeSet<String> = BUILTIN_ICONS.iter().map(|name| (*name).into()).collect();
    for name in icons.keys() {
        ensure!(
            valid_icon_name(name),
            "{}",
            i18n::t_args("config-icon-name-invalid", &[("icon", name)])
        );
        known.insert(name.clone());
    }
    Ok(known)
}

fn validate_dir_classes(classes: &Option<Vec<DirClass>>, icons: &BTreeSet<String>) -> Result<()> {
    for (index, class) in classes.iter().flatten().enumerate() {
        validate_dir_class_icon(class, icons)
            .with_context(|| format!("dir-classes[{index}].icon"))?;
    }
    Ok(())
}

fn validate_dir_class_icon(class: &DirClass, icons: &BTreeSet<String>) -> Result<()> {
    if let Some(icon) = &class.icon
        && !icon.is_empty()
    {
        ensure!(
            valid_icon_name(icon),
            "{}",
            i18n::t_args("config-icon-name-invalid", &[("icon", icon)])
        );
        ensure!(
            icons.contains(icon),
            "{}",
            i18n::t_args("config-icon-unknown", &[("icon", icon)])
        );
    }
    Ok(())
}

fn validate_vcs_icons(icons: &[VcsRemoteIcon], known: &BTreeSet<String>) -> Result<()> {
    for (index, entry) in icons.iter().enumerate() {
        validate_vcs_icon(entry, known).with_context(|| format!("vcs-remote-icons[{index}]"))?;
    }
    Ok(())
}

fn validate_vcs_icon(entry: &VcsRemoteIcon, known: &BTreeSet<String>) -> Result<()> {
    ensure!(
        !entry.pattern.is_empty(),
        "{}",
        i18n::t("config-pattern-empty")
    );
    if let Some(icon) = &entry.icon
        && !icon.is_empty()
    {
        ensure!(
            valid_icon_name(icon),
            "{}",
            i18n::t_args("config-icon-name-invalid", &[("icon", icon)])
        );
        ensure!(
            known.contains(icon),
            "{}",
            i18n::t_args("config-icon-unknown", &[("icon", icon)])
        );
    }
    Ok(())
}

fn validate_glob(pattern: &str) -> Result<()> {
    super::pattern::validate(pattern)
}

fn layout_segment_names(layout: &LayoutFile) -> BTreeSet<String> {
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

fn unknown_segment(name: &str) -> String {
    i18n::t_args("config-unknown-segment", &[("segment", name)])
}

fn behavior_error(name: &str, error: anyhow::Error) -> anyhow::Error {
    anyhow::anyhow!(i18n::t_args(
        "config-behavior-invalid",
        &[("segment", name), ("error", &error.to_string())]
    ))
}

fn valid_state_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_uppercase())
        && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

fn valid_role_name(name: &str) -> bool {
    valid_state_name(name)
}

fn valid_icon_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(source: &str) -> ThemeFile {
        toml::from_str(source).expect("fixture parses")
    }

    fn compile_error(theme: ThemeFile) -> anyhow::Error {
        match theme.compile() {
            Ok(_) => panic!("theme must not compile"),
            Err(error) => error,
        }
    }

    #[test]
    fn compiles_dir_and_text() {
        let theme = parse(
            r#"
                version = 1
                [layout]
                left = [["dir", { text = "> " }]]
                right = []
            "#,
        );
        let compiled = theme.compile().expect("fixture compiles");
        assert!(compiled.segments.contains_key("dir"));
        assert!(compiled.segments.contains_key("text"));
        assert_eq!(compiled.layout.left[0].len(), 2);
        assert_eq!(compiled.layout.left[0][1].segment, "text");
        let content = compiled.layout.left[0][1]
            .presentation
            .content
            .as_ref()
            .expect("text content is compiled");
        assert_eq!(
            content.tokens(),
            &[crate::config::template::Token::Literal("> ".into())]
        );
    }

    #[test]
    fn merges_behavior_tables_shallowly() {
        let definition = serde_json::json!({
            "content": "definition",
            "suffix": "!",
            "nested": { "left": true }
        });
        let instance = serde_json::json!({
            "content": "instance",
            "nested": { "right": true }
        });
        let merged = merged_behavior(Some(&definition), Some(&instance)).expect("merged");
        assert_eq!(merged["content"], "instance");
        assert_eq!(merged["suffix"], "!");
        assert_eq!(merged["nested"], serde_json::json!({ "right": true }));
    }

    #[test]
    fn keeps_defaults_in_the_compiled_theme() {
        let theme = parse(
            r#"
                version = 1
                [defaults]
                fg = 42
                [layout]
                left = [["dir"]]
                right = []
            "#,
        );
        let compiled = theme.compile().expect("fixture compiles");
        assert_eq!(compiled.defaults.fg, Some(super::super::Color::Ansi(42)));
    }

    #[test]
    fn absent_dir_classes_include_builtins() {
        let theme = parse(
            r#"
                version = 1
                [layout]
                left = [["dir"]]
                right = []
            "#,
        );
        let compiled = theme.compile().expect("fixture compiles");
        let states = &compiled.segments["dir"].states;
        assert!(states.contains("DEFAULT"));
        assert!(states.contains("HOME"));
        assert!(states.contains("DEFAULT_NOT_WRITABLE"));
    }

    #[test]
    fn empty_dir_classes_disable_builtins() {
        let theme = parse(
            r#"
                version = 1
                dir-classes = []
                [layout]
                left = [["dir"]]
                right = []
            "#,
        );
        let compiled = theme.compile().expect("fixture compiles");
        let states = &compiled.segments["dir"].states;
        assert!(!states.contains("DEFAULT"));
        assert!(states.contains("NOT_WRITABLE"));
    }

    #[test]
    fn rejects_an_invalid_dir_pattern() {
        let theme = parse(
            r#"
                version = 1
                [layout]
                left = [["dir"]]
                right = []
                [[dir-classes]]
                pattern = "["
                state = "WORK"
            "#,
        );
        assert!(theme.compile().is_err());
    }

    #[test]
    fn rejects_an_invalid_icon_name() {
        let theme = parse(
            r#"
                version = 1
                [layout]
                left = [["dir"]]
                right = []
                [icons."Git"]
                nf = "x"
            "#,
        );
        assert!(theme.compile().is_err());
    }

    #[test]
    fn rejects_an_invalid_state_name() {
        let theme = parse(
            r#"
                version = 1
                [layout]
                left = [["dir"]]
                right = []
                [[dir-classes]]
                pattern = "**"
                state = "work"
            "#,
        );
        assert!(theme.compile().is_err());
    }

    #[test]
    fn rejects_invalid_role_names_and_keeps_the_roles_path() {
        let theme = parse(
            r#"
                version = 1
                [layout]
                left = [["dir"]]
                right = []
                [segments.dir.roles.anchor]
                fg = 1
            "#,
        );
        let error = compile_error(theme);
        let message = format!("{error:#}");
        assert!(message.contains("segments.dir.roles"), "{message}");
        assert!(message.contains("invalid role name"), "{message}");
    }

    #[test]
    fn rejects_invalid_state_roles() {
        let theme = parse(
            r#"
                version = 1
                [layout]
                left = [["dir"]]
                right = []
                [segments.dir.states.NOT_WRITABLE.roles.anchor]
                fg = 1
            "#,
        );
        let error = compile_error(theme);
        assert!(format!("{error:#}").contains("invalid role name"));
    }

    #[test]
    fn rejects_an_icon_with_invalid_syntax() {
        let theme = parse(
            r#"
                version = 1
                [layout]
                left = [["dir"]]
                right = []
                [segments.dir]
                icon = "Git"
            "#,
        );
        assert!(theme.compile().is_err());
    }

    #[test]
    fn instance_template_errors_use_the_instance_path() {
        let theme = parse(
            r#"
                version = 1
                [layout]
                left = [[{ segment = "dir", content = "{nope}" }]]
                right = []
            "#,
        );
        let error = compile_error(theme);
        let message = format!("{error:#}");
        assert!(message.contains("layout.left[0][0].content"), "{message}");
    }

    #[test]
    fn rejects_unknown_state() {
        let theme = parse(
            r#"
                version = 1
                [layout]
                left = [["dir"]]
                right = []
                [segments.dir.states.NOPE]
                fg = 1
            "#,
        );
        assert!(theme.compile().is_err());
    }

    #[test]
    fn rejects_unknown_template_variable() {
        let theme = parse(
            r#"
                version = 1
                [layout]
                left = [["dir"]]
                right = []
                [segments.dir]
                content = "{nope}"
            "#,
        );
        assert!(theme.compile().is_err());
    }

    #[test]
    fn rejects_unknown_icon() {
        let theme = parse(
            r#"
                version = 1
                [layout]
                left = [["dir"]]
                right = []
                [segments.dir]
                icon = "missing"
            "#,
        );
        assert!(theme.compile().is_err());
    }

    #[test]
    fn compiles_instances_classes_and_input_rows() {
        let theme = parse(
            r#"
                version = 1
                [layout]
                left = [["dir", { text = "> " }]]
                right = []
                [layout.input]
                left = [["dir"]]
                [[dir-classes]]
                pattern = "~/work/**"
                state = "WORK"
                [segments.dir.behavior]
                shorten-dir-length = 2
                [segments.dir.states.WORK.roles.ANCHOR]
                fg = 2
            "#,
        );
        let compiled = theme.compile().expect("valid theme compiles");
        let dir = compiled.segments.get("dir").expect("dir");
        assert!(dir.states.contains("WORK"));
        assert!(dir.states.contains("WORK_NOT_WRITABLE"));
        assert!(compiled.layout.input.is_some());
    }

    #[test]
    fn rejects_a_segment_that_cannot_render_in_the_input_row() {
        let mut metadata = BTreeMap::new();
        metadata.insert(
            "blocked".to_owned(),
            Metadata {
                states: BTreeSet::new(),
                roles: BTreeSet::new(),
                variables: Vec::new(),
                input_row: InputRow::No,
            },
        );
        let icons = BTreeSet::new();
        let segments = BTreeMap::new();
        let behaviors = BTreeMap::new();
        let context = CompileContext {
            metadata: &metadata,
            icons: &icons,
            segments: &segments,
            behaviors: &behaviors,
        };
        assert!(
            compile_item(
                &Item::Segment("blocked".into()),
                "layout.input.left[0][0]",
                &context,
                true,
            )
            .is_err()
        );
    }
}
