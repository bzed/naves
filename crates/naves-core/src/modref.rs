// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The mods a project takes models from (`[[mods]]` in `naves.toml`), in load order.
//!
//! A mod is stored by what finds it on any machine: its Workshop id, or the name of its folder below the mods
//! folder of the person's settings. No absolute path goes into the project file.

use serde::{Deserialize, Serialize};

use crate::project::{ProjectError, invalid};

/// The most mods a project can choose.
pub const MAX_MODS: usize = 256;
/// The longest name of a mod, in characters.
pub const MAX_MOD_NAME_CHARS: usize = 200;
/// The longest folder name, in bytes.
pub const MAX_FOLDER_BYTES: usize = 255;

/// A mod the project takes models from: exactly one of `workshop_id` and `folder` is set.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ModRef {
    /// The Steam Workshop id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workshop_id: Option<u64>,
    /// The name of the mod, shown also when it is not found.
    pub name: String,
    /// The folder of a mod that is not from the Workshop, below the mods folder of the settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
}

/// `name` as a mod name can be stored: without control characters, not longer than [`MAX_MOD_NAME_CHARS`];
/// `fallback` when nothing is left.
#[must_use]
pub fn clean_mod_name(name: &str, fallback: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_MOD_NAME_CHARS)
        .collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        fallback.chars().take(MAX_MOD_NAME_CHARS).collect()
    } else {
        cleaned.to_string()
    }
}

/// Whether `name` is one plain folder name: no separator, no drive letter, not `.` or `..`, no control character,
/// at most [`MAX_FOLDER_BYTES`] bytes.
#[must_use]
pub fn is_folder_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_FOLDER_BYTES
        && name != "."
        && name != ".."
        && !name
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\' | ':'))
}

/// Why a mod cannot be put into a list of chosen ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CannotAdd {
    /// The list holds [`MAX_MODS`] already.
    Full,
    /// The mod is in the list.
    Chosen,
    /// Another chosen mod has a folder of this name, apart from upper and lower case.
    FolderNameTaken,
    /// The project file cannot take this name or folder.
    Unstorable,
}

/// Whether `one` can be added to `chosen` so that the project stays valid, and if not, why.
#[must_use]
pub fn why_not_add(chosen: &[ModRef], one: &ModRef) -> Option<CannotAdd> {
    if chosen
        .iter()
        .any(|m| m.workshop_id == one.workshop_id && m.folder == one.folder)
    {
        return Some(CannotAdd::Chosen);
    }
    if let Some(folder) = &one.folder {
        let folder = folder.to_lowercase();
        if chosen.iter().any(|m| {
            m.folder
                .as_ref()
                .is_some_and(|f| f.to_lowercase() == folder)
        }) {
            return Some(CannotAdd::FolderNameTaken);
        }
    }
    // the rules of `validate_mods`, for this entry alone
    if validate_mods(std::slice::from_ref(one)).is_err() {
        return Some(CannotAdd::Unstorable);
    }
    (chosen.len() >= MAX_MODS).then_some(CannotAdd::Full)
}

/// Checks `[[mods]]`; the message names the entry.
pub(crate) fn validate_mods(mods: &[ModRef]) -> Result<(), ProjectError> {
    if mods.len() > MAX_MODS {
        return invalid(format!("mods: at most {MAX_MODS} mods"));
    }
    let mut ids = std::collections::BTreeSet::new();
    let mut folders = std::collections::BTreeSet::new();
    for (index, one) in mods.iter().enumerate() {
        let number = index.saturating_add(1);
        let bad = |why: &str| invalid(format!("mods {number} ({:?}): {why}", one.name));
        if one.name.trim().is_empty()
            || one.name.chars().count() > MAX_MOD_NAME_CHARS
            || one.name.chars().any(char::is_control)
        {
            return bad(&format!(
                "name must be 1 to {MAX_MOD_NAME_CHARS} characters without control characters"
            ));
        }
        match (one.workshop_id, &one.folder) {
            (Some(id), None) => {
                // TOML integers are signed
                if id == 0 || i64::try_from(id).is_err() {
                    return bad("workshop_id must be above 0");
                }
                if !ids.insert(id) {
                    return bad("the mod is listed twice");
                }
            }
            (None, Some(folder)) => {
                if !is_folder_name(folder) {
                    return bad("folder must be the name of one folder, not a path");
                }
                if !folders.insert(folder.to_lowercase()) {
                    return bad("the mod is listed twice");
                }
            }
            _ => return bad("needs exactly one of workshop_id and folder"),
        }
    }
    Ok(())
}
