use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result, bail, ensure};

use super::super::raw::{DirClass, Icon, IconSpec, Role, State, VcsRemoteIcon};
use super::types::Metadata;
use crate::i18n;
use crate::segments::Segment;

const BUILTIN_DIR_CLASSES: &[&str] = &["HOME", "HOME_SUBFOLDER", "ETC", "DEFAULT"];

pub(super) fn validate_states(
    name: &str,
    states: &BTreeMap<String, State>,
    meta: &Metadata,
) -> Result<()> {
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

pub(super) fn validate_roles(
    name: &str,
    roles: &BTreeMap<String, Role>,
    meta: &Metadata,
) -> Result<()> {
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

pub(super) fn validate_icon(icon: &IconSpec, known: &BTreeSet<String>) -> Result<()> {
    if let IconSpec::Name(name) = icon
        && !name.is_empty()
    {
        ensure!(
            crate::icons::valid_name(name),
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

pub(super) fn build_metadata(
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

pub(super) fn known_icons(icons: &BTreeMap<String, Icon>) -> Result<BTreeSet<String>> {
    let mut known: BTreeSet<String> = crate::icons::CONFIG_NAMES
        .iter()
        .map(|name| (*name).into())
        .collect();
    for name in icons.keys() {
        ensure!(
            crate::icons::valid_name(name),
            "{}",
            i18n::t_args("config-icon-name-invalid", &[("icon", name)])
        );
        known.insert(name.clone());
    }
    Ok(known)
}

pub(super) fn validate_dir_classes(
    classes: &Option<Vec<DirClass>>,
    icons: &BTreeSet<String>,
) -> Result<()> {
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
            crate::icons::valid_name(icon),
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

pub(super) fn validate_vcs_icons(icons: &[VcsRemoteIcon], known: &BTreeSet<String>) -> Result<()> {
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
            crate::icons::valid_name(icon),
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
    super::super::pattern::validate(pattern)
}

fn valid_state_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_uppercase())
        && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

fn valid_role_name(name: &str) -> bool {
    valid_state_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known() -> BTreeSet<String> {
        ["git", "git-github", "folder"]
            .into_iter()
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn vcs_remote_icons_validate_pattern_and_icon_names() {
        let icons = known();
        let entry = |pattern: &str, icon: Option<&str>| VcsRemoteIcon {
            pattern: pattern.to_owned(),
            icon: icon.map(str::to_owned),
        };
        assert!(validate_vcs_icons(&[entry("github.com", Some("git-github"))], &icons).is_ok());
        assert!(validate_vcs_icons(&[entry("gitlab.com", None)], &icons).is_ok());
        assert!(validate_vcs_icons(&[entry("gitlab.com", Some(""))], &icons).is_ok());

        let empty = validate_vcs_icons(&[entry("", None)], &icons).unwrap_err();
        assert!(empty.to_string().contains("vcs-remote-icons[0]"), "{empty}");
        let bad_name = validate_vcs_icons(&[entry("x", Some("Bad Icon"))], &icons).unwrap_err();
        assert!(
            bad_name.to_string().contains("vcs-remote-icons[0]"),
            "{bad_name}"
        );
        let unknown = validate_vcs_icons(&[entry("x", Some("git-unknown"))], &icons).unwrap_err();
        assert!(
            unknown.to_string().contains("vcs-remote-icons[0]"),
            "{unknown}"
        );
        let second = validate_vcs_icons(
            &[entry("ok", None), entry("x", Some("git-unknown"))],
            &icons,
        )
        .unwrap_err();
        assert!(
            second.to_string().contains("vcs-remote-icons[1]"),
            "{second}"
        );
    }
}
