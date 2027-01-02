// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a build does with the mods of its project: find them, say which one a model that is nowhere may be of, and
//! declare what the world needs of the archives its models come from (`requiredAddons` and `build/mods.json`).
//!
//! A project without mods and a world without a model from [`crate::staged_models`] read no file of the game here.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use naves_core::catalog::model_key;
use naves_core::crosses::cross_model;
use naves_core::edits::{ObjectAction, ObjectEdits};
use naves_core::forestry::models::forest_model;
use naves_core::heightmap::MapGeo;
use naves_core::modref::ModRef;
use naves_core::objects::{Override, Overrides};
use naves_core::project::Project;
use naves_core::rocks::rock_model;
use serde::Serialize;

use crate::build::{BuildError, LostMod, building_models, world_models};
use crate::catalog_read::{CatalogReadError, ROADS_FOLDER, in_server_archive};
use crate::game_files::GameFiles;
use crate::generate::{Generated, on_map};
use crate::model_catalog::{
    Listed, MissingMod, ResolvedMod, Unusable, UnusableMod, VANILLA, files_of, patches_of,
    resolve_mods,
};
use crate::plant_library::library_model;
use crate::staged_models::ModelError;
use crate::tools::Tools;

/// The longest `CfgPatches` class name that is written into the config.
const MAX_ADDON_CHARS: usize = 128;
/// The most addons that the models of a world add to `requiredAddons`.
const MAX_ADDONS: usize = 1000;

/// The source key and the name of an archive inside its source.
pub(crate) type Archive = (String, String);

/// The mods of the project as they are on this machine.
#[derive(Default)]
pub(crate) struct Chosen {
    mods: Vec<ModRef>,
    resolved: Vec<ResolvedMod>,
    missing: Vec<MissingMod>,
    unusable: Vec<UnusableMod>,
    /// The folder of each mod of which something could not be listed, and what went wrong.
    damaged: Vec<(PathBuf, String)>,
    /// The folder of each mod that was listed, with its source key.
    keys: Vec<(PathBuf, String)>,
    /// The files of the game and the mods, until the staging takes them.
    files: Option<GameFiles>,
    /// What went wrong while listing the files.
    pub(crate) warnings: Vec<String>,
}

/// What the world needs of the archives its models come from.
#[derive(Default)]
pub(crate) struct Declared {
    /// The `CfgPatches` classes of the archives, in load order.
    pub(crate) addons: Vec<String>,
    pub(crate) warnings: Vec<String>,
    /// The content of `build/mods.json`; `None` for a project without mods.
    pub(crate) list: Option<ModList>,
}

/// `build/mods.json`: no path of this machine and no time.
#[derive(Debug, Serialize)]
pub(crate) struct ModList {
    /// The mods players need, in load order.
    mods: Vec<Needed>,
    /// The chosen mods that no model comes from.
    notes: Vec<String>,
}

#[derive(Debug, Serialize)]
struct Needed {
    #[serde(skip_serializing_if = "Option::is_none")]
    workshop_id: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    folder: Option<String>,
    name: String,
}

impl ModList {
    /// The lines the build prints.
    pub(crate) fn lines(&self) -> Vec<String> {
        let needed = self.mods.iter().map(|one| {
            let from = match (one.workshop_id, &one.folder) {
                (Some(id), _) => format!(" (Workshop {id})"),
                (None, Some(folder)) => format!(" (folder {folder})"),
                (None, None) => String::new(),
            };
            format!("players need the mod {}{from}", one.name)
        });
        needed
            .chain(self.notes.iter().map(|note| format!("note: {note}")))
            .collect()
    }
}

/// `the mod`, its name and the Workshop id.
fn called(one: &ModRef) -> String {
    match one.workshop_id {
        Some(id) => format!("the mod {} (Workshop {id})", one.name),
        None => format!("the mod {}", one.name),
    }
}

/// Whether `name` can stand in the config as it is.
fn is_class_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_ADDON_CHARS
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// The models that the user chose in the edit files, as [`model_key`] writes them. A file that cannot be read
/// gives none: the generation has read and reported it before.
fn chosen_models(project_dir: &Path) -> BTreeSet<String> {
    let mut chosen = BTreeSet::new();
    if let Ok(edits) = ObjectEdits::load(project_dir) {
        let placed = edits.models.iter().map(|m| m.model.as_str());
        let replaced = edits.objects.iter().filter_map(|o| match &o.edit {
            ObjectAction::Replaced { model } => Some(model.as_str()),
            ObjectAction::Moved { .. } | ObjectAction::Deleted => None,
        });
        let bridges = edits.bridges.iter().map(|b| b.model.as_str());
        chosen.extend(placed.chain(replaced).chain(bridges).map(model_key));
    }
    if let Ok(old) = Overrides::load(project_dir) {
        chosen.extend(old.edits.iter().filter_map(|pinned| match &pinned.edit {
            Override::Replaced { model } => Some(model_key(model)),
            _ => None,
        }));
    }
    chosen
}

impl Chosen {
    /// Finds the mods of `project` and lists their files and the game's; nothing is read without mods.
    ///
    /// # Errors
    ///
    /// The game's files cannot be listed.
    pub(crate) fn open(project: &Project, tools: &Tools) -> Result<Self, CatalogReadError> {
        if project.mods.is_empty() {
            return Ok(Self::default());
        }
        let (resolved, missing) = resolve_mods(&project.mods, &tools.mods);
        let Listed {
            files,
            warnings,
            unusable,
            damaged,
            keys,
        } = files_of(&tools.binarize.dayz, &resolved)?;
        Ok(Self {
            mods: project.mods.clone(),
            resolved,
            missing,
            unusable,
            damaged,
            keys,
            files: Some(files),
            warnings,
        })
    }

    /// The files of the game and the mods; without mods they are listed now.
    ///
    /// # Errors
    ///
    /// The game's files cannot be listed.
    pub(crate) fn take_files(
        &mut self,
        tools: &Tools,
    ) -> Result<(GameFiles, Vec<String>), CatalogReadError> {
        match self.files.take() {
            // their warnings are in `self.warnings`
            Some(files) => Ok((files, Vec::new())),
            None => GameFiles::open(&tools.binarize.dayz, &[]),
        }
    }

    /// Why the chosen mod `one` is not on this machine.
    fn missing_of(&self, one: &ModRef) -> Option<&MissingMod> {
        self.missing
            .iter()
            .find(|m| m.workshop_id == one.workshop_id && m.folder == one.folder)
    }

    /// The folder of the chosen mod `one`, when it is there.
    fn dir_of(&self, one: &ModRef) -> Option<&Path> {
        // the resolved mods are the chosen ones without the missing ones, in order
        let found = self.mods.iter().filter(|m| self.missing_of(m).is_none());
        found
            .zip(&self.resolved)
            .find(|(m, _)| *m == one)
            .map(|(_, resolved)| resolved.dir.as_path())
    }

    fn unusable_of(&self, one: &ModRef) -> Option<&Unusable> {
        let dir = self.dir_of(one)?;
        self.unusable.iter().find(|u| u.dir == dir).map(|u| &u.why)
    }

    /// The chosen mods that give no models, or not all of theirs.
    pub(crate) fn lost(&self) -> Vec<LostMod> {
        self.mods
            .iter()
            .filter_map(|one| {
                let get = one.workshop_id.map_or_else(String::new, |id| {
                    format!(
                        "; get it at https://steamcommunity.com/sharedfiles/filedetails/?id={id}"
                    )
                });
                let text = if let Some(missing) = self.missing_of(one) {
                    missing.to_string()
                } else if let Some(why) = self.unusable_of(one) {
                    format!("{} gives no models: {why}{get}", called(one))
                } else {
                    let why = self.damaged_of(one)?;
                    format!("{} cannot be read completely: {why}{get}", called(one))
                };
                Some(LostMod {
                    name: one.name.clone(),
                    workshop_id: one.workshop_id,
                    text,
                })
            })
            .collect()
    }

    fn damaged_of(&self, one: &ModRef) -> Option<&str> {
        let dir = self.dir_of(one)?;
        self.damaged
            .iter()
            .find(|(folder, _)| folder == dir)
            .map(|(_, why)| why.as_str())
    }

    /// Fails early for a placed model that no archive holds, in a project with mods. Only the placed
    /// models on the map are looked at: they are built whatever the generation finds, unlike a replacement, whose
    /// object or bridge may be gone. The staging catches the others.
    ///
    /// # Errors
    ///
    /// [`BuildError::MissingMod`] while a chosen mod gives no models, else the error of the staging.
    pub(crate) fn check_edits(
        &self,
        project: &Project,
        project_dir: &Path,
    ) -> Result<(), BuildError> {
        let lost = self.lost();
        let Some(files) = &self.files else {
            return Ok(());
        };
        // a file or a map that cannot be used is reported by the generation
        let (Ok(edits), Ok(frame)) = (ObjectEdits::load(project_dir), MapGeo::new(project)) else {
            return Ok(());
        };
        let on_the_map = edits
            .models
            .iter()
            .filter(|entry| on_map(entry.at, &frame, project.map_size_m()).is_some());
        let nowhere = on_the_map.map(|entry| entry.model.as_str()).find(|model| {
            // some models are taken from the server install, and our plants come with the program
            files.get(model).is_none()
                && !in_server_archive(&model_key(model))
                && library_model(model).is_none()
        });
        match nowhere {
            Some(model) if lost.is_empty() => Err(ModelError::NotFound {
                model: model.to_string(),
            }
            .into()),
            Some(model) => Err(BuildError::MissingMod {
                model: model.to_string(),
                mods: lost,
            }),
            None => Ok(()),
        }
    }

    /// The archives that hold the general models of `generated`: those the user chose in the edit files, the buildings
    /// of the map and the forest objects and rocks, apart from the road parts of the game and our own plants, which come
    /// with the program even when a mod has them too. What the other stages generate is not among them. The files of
    /// the game are listed only when there is such a model, and the second value is what went wrong then.
    ///
    /// # Errors
    ///
    /// The game's files cannot be listed.
    pub(crate) fn general_archives(
        &mut self,
        project_dir: &Path,
        generated: &Generated,
        tools: &Tools,
    ) -> Result<(BTreeSet<Archive>, Vec<String>), CatalogReadError> {
        let chosen = chosen_models(project_dir);
        let buildings = building_models(generated);
        let world = world_models(generated);
        let mut archives = BTreeSet::new();
        let mut warnings = Vec::new();
        // without mods a road part is the game's, and the road parts alone open nothing
        let no_mods = self.mods.is_empty();
        let general: BTreeSet<String> = world
            .map(model_key)
            // the forest objects, rocks and crosses are the build's own, of addons that no world requires otherwise
            .filter(|key| {
                chosen.contains(key)
                    || buildings.contains(key)
                    || forest_model(key).is_some()
                    || rock_model(key).is_some()
                    || cross_model(key).is_some()
            })
            .filter(|key| !(no_mods && key.starts_with(ROADS_FOLDER)))
            .filter(|key| library_model(key).is_none())
            .collect();
        if general.is_empty() {
            return Ok((archives, warnings));
        }
        let files = self.files(tools, &mut warnings)?;
        for key in &general {
            let Some(entry) = files.get(key) else {
                continue;
            };
            if entry.pbo.source == VANILLA && key.starts_with(ROADS_FOLDER) {
                continue;
            }
            archives.insert((entry.pbo.source.clone(), entry.pbo.pbo.clone()));
        }
        Ok((archives, warnings))
    }

    /// The files of the game and the mods, listed now unless they are already; what was wrong goes to `warnings`.
    ///
    /// # Errors
    ///
    /// The game's files cannot be listed.
    pub(crate) fn files(
        &mut self,
        tools: &Tools,
        warnings: &mut Vec<String>,
    ) -> Result<&GameFiles, CatalogReadError> {
        if self.files.is_none() {
            let (files, found) = GameFiles::open(&tools.binarize.dayz, &[])?;
            warnings.extend(found);
            self.files = Some(files);
        }
        // just set
        self.files.as_ref().ok_or_else(|| CatalogReadError::Io {
            path: tools.binarize.dayz.clone(),
            source: std::io::Error::other("the game's files are not listed"),
        })
    }

    /// What the world declares for the `archives` its models were taken from.
    ///
    /// # Errors
    ///
    /// The game's files cannot be listed.
    pub(crate) fn declare(
        &self,
        archives: &BTreeSet<Archive>,
        tools: &Tools,
    ) -> Result<Declared, CatalogReadError> {
        let mut declared = Declared::default();
        if !archives.is_empty() {
            self.addons(archives, tools, &mut declared)?;
        }
        if !self.mods.is_empty() {
            declared.list = Some(self.list(archives));
        }
        Ok(declared)
    }

    fn addons(
        &self,
        archives: &BTreeSet<Archive>,
        tools: &Tools,
        declared: &mut Declared,
    ) -> Result<(), CatalogReadError> {
        let sources: BTreeSet<&str> = archives.iter().map(|(source, _)| source.as_str()).collect();
        let (parts, warnings) = patches_of(
            &tools.binarize.dayz,
            &self.resolved,
            &sources,
            &tools.cache_dir.join("catalog"),
        )?;
        declared.warnings.extend(warnings);
        let mut without: BTreeSet<&Archive> = archives.iter().collect();
        let mut seen = BTreeSet::new();
        let mut past = BTreeSet::new();
        let mut refused = BTreeSet::new();
        for part in parts {
            let Some(archive) = archives.iter().find(|(source, pbo)| {
                *source == part.source && pbo.eq_ignore_ascii_case(&part.pbo)
            }) else {
                continue;
            };
            for name in part.provides {
                if !is_class_name(&name) {
                    refused.insert(archive);
                    continue;
                }
                without.remove(archive);
                let key = name.to_ascii_lowercase();
                if seen.contains(&key) {
                    continue;
                }
                if seen.len() < MAX_ADDONS {
                    seen.insert(key);
                    declared.addons.push(name);
                } else {
                    past.insert(key);
                }
            }
        }
        if !past.is_empty() {
            declared.warnings.push(format!(
                "{} CfgPatches classes are not in the config's requiredAddons, which names at most {MAX_ADDONS} of \
                 them for the models",
                past.len()
            ));
        }
        // the game loads its own addons anyway, so only those of a mod are worth telling
        for archive in without {
            let (source, pbo) = archive;
            if let Some(one) = self
                .mods
                .iter()
                .find(|one| self.key_of(one) == Some(source))
            {
                let what = if refused.contains(&archive) {
                    "has only CfgPatches classes with names that cannot be written into the config"
                } else {
                    "has no CfgPatches"
                };
                declared.warnings.push(format!(
                    "{}: {pbo} {what}, so the config's requiredAddons cannot name it",
                    called(one)
                ));
            }
        }
        Ok(())
    }

    fn key_of(&self, one: &ModRef) -> Option<&String> {
        let dir = self.dir_of(one)?;
        self.keys
            .iter()
            .find(|(folder, _)| folder == dir)
            .map(|(_, key)| key)
    }

    fn list(&self, archives: &BTreeSet<Archive>) -> ModList {
        let mut list = ModList {
            mods: Vec::new(),
            notes: Vec::new(),
        };
        let mut told = BTreeSet::new();
        for one in &self.mods {
            // a mod that is chosen twice is told once
            if !told.insert((one.workshop_id, one.folder.clone())) {
                continue;
            }
            let used = self
                .key_of(one)
                .is_some_and(|key| archives.iter().any(|(source, _)| source == key));
            if used {
                list.mods.push(Needed {
                    workshop_id: one.workshop_id,
                    folder: one.folder.clone(),
                    name: one.name.clone(),
                });
                continue;
            }
            let why = if let Some(missing) = self.missing_of(one) {
                format!("; it is missing: {}", missing.reason())
            } else {
                match self.unusable_of(one) {
                    Some(Unusable::NoPbo) => format!("; {}", Unusable::NoPbo),
                    // the reason has paths of this machine: it is among the build's warnings
                    Some(Unusable::Unreadable(_)) => "; it cannot be read".to_string(),
                    None => String::new(),
                }
            };
            list.notes.push(format!(
                "{} is chosen but no model of it is used{why}",
                called(one)
            ));
        }
        list
    }
}
