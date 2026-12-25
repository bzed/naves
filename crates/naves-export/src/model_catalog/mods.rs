// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where the mods of a project are on this machine, and the mods a person can choose from.
//!
//! A Workshop mod is found by its id in the Workshop content folders, a folder mod by its name below the mods
//! folder of the person's settings. The caller finds these places
//! ([`crate::tools::steam_libraries_preferring`], [`ModPlaces::of`]), so that a test gives its own. Names and folders
//! are read with dayzmake-core ([`dayzmake_core::index::mods`]).

use std::collections::BTreeSet;
use std::fmt;
use std::path::{Path, PathBuf};

use dayzmake_core::index::mods::{installed_mods, meta_name};
use dayzmake_core::index::steam::{Branch, workshop_dir};
use dayzmake_core::warning::Warnings;
use naves_core::modref::{ModRef, clean_mod_name, is_folder_name};

use super::ResolvedMod;
use crate::catalog_read::find_path_ci;

/// The most folders of the mods folder that are looked at.
const MAX_FOLDERS: usize = 10_000;

/// Where mods are looked for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModPlaces {
    /// The `steamapps/workshop/content/221100` folders.
    pub workshop: Vec<PathBuf>,
    /// The folder of the mods that are not from the Workshop, from the settings.
    pub mods_path: Option<PathBuf>,
}

impl ModPlaces {
    /// The places of the Steam `libraries` and the mods folder `mods_path`.
    #[must_use]
    pub fn of(libraries: &[PathBuf], mods_path: Option<PathBuf>) -> Self {
        let workshop = libraries
            .iter()
            .filter_map(|library| workshop_dir(Branch::Stable, std::slice::from_ref(library)))
            .collect();
        Self {
            workshop,
            mods_path,
        }
    }
}

/// Why a chosen mod is not there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhyMissing {
    /// No Workshop content folder has the item.
    NotDownloaded,
    /// The settings name no mods folder.
    NoModsFolder,
    /// The mods folder has no folder of this name.
    FolderNotThere,
    /// The mods folder itself is not there or cannot be read.
    ModsFolderUnreadable,
}

/// A chosen mod that is not on this machine. As text it says which mod, why, and where to get it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingMod {
    /// The Workshop id, when the mod has one.
    pub workshop_id: Option<u64>,
    /// The name of the mod in the project.
    pub name: String,
    /// The folder name, for a mod that is not from the Workshop.
    pub folder: Option<String>,
    /// Why it is missing.
    pub why: WhyMissing,
}

impl MissingMod {
    /// The Workshop page of the mod.
    #[must_use]
    pub fn url(&self) -> Option<String> {
        self.workshop_id
            .map(|id| format!("https://steamcommunity.com/sharedfiles/filedetails/?id={id}"))
    }

    /// Why the mod is missing, without its name.
    #[must_use]
    pub fn reason(&self) -> String {
        match self.why {
            WhyMissing::NotDownloaded => "not subscribed or downloaded".to_string(),
            WhyMissing::NoModsFolder => "no mods folder is set in the settings".to_string(),
            WhyMissing::ModsFolderUnreadable => {
                "the mods folder of the settings is not there or cannot be read".to_string()
            }
            WhyMissing::FolderNotThere => format!(
                "there is no folder \"{}\" in the mods folder",
                self.folder.as_deref().unwrap_or_default()
            ),
        }
    }
}

impl fmt::Display for MissingMod {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { name, .. } = self;
        match self.workshop_id {
            Some(id) => write!(f, "the mod {name} (Workshop {id})")?,
            None => write!(f, "the mod {name}")?,
        }
        write!(f, " is missing: {}", self.reason())?;
        match self.url() {
            Some(url) => write!(f, "; get it at {url}"),
            None => Ok(()),
        }
    }
}

/// The folders of `mods`, in their order, and the mods that are not found.
#[must_use]
pub fn resolve_mods(mods: &[ModRef], places: &ModPlaces) -> (Vec<ResolvedMod>, Vec<MissingMod>) {
    let mut found = Vec::new();
    let mut missing = Vec::new();
    for one in mods {
        match dir_of(one, places) {
            Ok(dir) => found.push(ResolvedMod {
                workshop_id: one.workshop_id,
                name: one.name.clone(),
                dir,
            }),
            Err(why) => missing.push(MissingMod {
                workshop_id: one.workshop_id,
                name: one.name.clone(),
                folder: one.folder.clone(),
                why,
            }),
        }
    }
    (found, missing)
}

fn dir_of(one: &ModRef, places: &ModPlaces) -> Result<PathBuf, WhyMissing> {
    if let Some(id) = one.workshop_id {
        return places
            .workshop
            .iter()
            .map(|content| content.join(id.to_string()))
            .find(|dir| dir.is_dir())
            .ok_or(WhyMissing::NotDownloaded);
    }
    let base = places.mods_path.as_ref().ok_or(WhyMissing::NoModsFolder)?;
    one.folder
        .as_deref()
        .filter(|folder| is_folder_name(folder))
        .and_then(|folder| find_path_ci(base, &[folder]))
        .filter(|dir| dir.is_dir())
        .ok_or_else(|| {
            if std::fs::read_dir(base).is_ok() {
                WhyMissing::FolderNotThere
            } else {
                WhyMissing::ModsFolderUnreadable
            }
        })
}

/// The mods that can be chosen, see [`installed`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Installed {
    /// Ordered by name.
    pub mods: Vec<ModRef>,
    /// What could not be read of the Workshop items.
    pub warnings: Vec<String>,
    /// Why the mods folder cannot be read.
    pub folder_error: Option<String>,
}

/// Every mod that can be chosen, ordered by name: the Workshop items of the Steam `libraries` and the folders of
/// `mods_path` that have an `addons` folder. Also what could not be read, the mods folder apart. This reads the
/// headers of the PBOs of every Workshop item, so it takes a while and belongs on a thread of its own.
#[must_use]
pub fn installed(libraries: &[PathBuf], mods_path: Option<&Path>) -> Installed {
    let mut warnings = Warnings::new();
    let mut ids = BTreeSet::new();
    let mut found = Vec::new();
    for library in libraries {
        let one = std::slice::from_ref(library);
        for installed in installed_mods(Branch::Stable, one, None, &mut warnings) {
            // an item that links out of the content folder has no id, and a project could not find it again
            let Some(id) = installed.id.filter(|id| *id > 0 && ids.insert(*id)) else {
                continue;
            };
            found.push(ModRef {
                workshop_id: Some(id),
                name: clean_mod_name(&installed.name, &id.to_string()),
                folder: None,
            });
        }
    }
    let mut folder_error = None;
    if let Some(base) = mods_path {
        match std::fs::read_dir(base) {
            Ok(entries) => found.extend(
                entries
                    .take(MAX_FOLDERS)
                    .filter_map(Result::ok)
                    .filter_map(|entry| folder_mod(&entry.path())),
            ),
            Err(why) => {
                folder_error = Some(format!(
                    "cannot read the mods folder {}: {why}",
                    base.display()
                ));
            }
        }
    }
    found.sort_by_cached_key(|one| (one.name.to_lowercase(), one.workshop_id, one.folder.clone()));
    Installed {
        mods: found,
        warnings: warnings
            .warnings()
            .iter()
            .map(|w| w.message.clone())
            .collect(),
        folder_error,
    }
}

/// The mod in `dir`, when it is one that a project can name.
fn folder_mod(dir: &Path) -> Option<ModRef> {
    let folder = dir.file_name()?.to_str()?;
    if !is_folder_name(folder) || !find_path_ci(dir, &["addons"]).is_some_and(|a| a.is_dir()) {
        return None;
    }
    Some(ModRef {
        workshop_id: None,
        name: clean_mod_name(&meta_name(dir).unwrap_or_default(), folder),
        folder: Some(folder.to_string()),
    })
}
