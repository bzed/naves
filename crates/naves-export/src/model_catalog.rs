// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Every model of the game and of the chosen mods, for the model browser and the placing of objects.
//!
//! The work is that of the catalogue of dayzmake-core ([`dayzmake_core::index::catalogue`]): the files and
//! shapes of each source, its config and its stringtables, joined by the rules of the game. The shapes and
//! configs are cached per source in the given folder, keyed on the stamps of the PBOs. This module groups the
//! entries of the core by model and adds the category.
//!
//! The game is read without the mod folders inside it, so that a Workshop item in an install or a server folder
//! does not count as vanilla.

mod categories;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use dayzmake_core::index::cache::{CacheOptions, cached, dir_hash};
use dayzmake_core::index::catalogue::{
    Catalogue, CatalogueEntry, ShapeIndex, ShapeOptions, model_key,
};
use dayzmake_core::index::config::{
    build_source, merge_sources, vanilla_config_pbos_with_warnings,
};
use dayzmake_core::index::files::{FileIndexOptions, FileLookup, files, pbo_files_with};
use dayzmake_core::index::mods::{ModSpec, resolve_mod};
use dayzmake_core::index::steam::Branch;
use dayzmake_core::index::stringtable::{self, Stringtable};
use dayzmake_core::measure::Bounds;
use dayzmake_core::warning::Warnings;

use crate::catalog_read::{CatalogReadError, io};
use crate::game_files::GameFiles;

/// The build name that the config layers are made for.
const BUILD: &str = "stable";
/// The source name of the game.
const VANILLA: &str = "vanilla";

/// A mod that the models may come from, with the folder it is installed in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedMod {
    /// The Workshop id, when the mod has one.
    pub workshop_id: Option<u64>,
    /// The name shown to the user.
    pub name: String,
    /// The mod folder, the one that holds `addons`.
    pub dir: PathBuf,
}

/// Where a model comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelSource {
    /// The game.
    Game,
    /// A chosen mod.
    Mod {
        /// The Workshop id, when the mod has one.
        workshop_id: Option<u64>,
        /// The name of the mod.
        name: String,
    },
}

/// The group of a model in the browser.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Category {
    /// Road pieces, bridges and panels.
    Roads,
    /// Houses, industry, ruins and other buildings.
    Buildings,
    /// Trees, bushes and clutter.
    Plants,
    /// Everything else.
    Props,
    /// Military structures.
    Military,
    /// Ponds, rivers and ice.
    Water,
    /// Railway structures.
    Rail,
    /// A model of the mod with this name.
    Mod(String),
}

/// A model that can be placed.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelInfo {
    /// The path of the model, lower case and `\`-separated.
    pub path: String,
    /// Where the file comes from.
    pub source: ModelSource,
    /// The group it belongs to.
    pub category: Category,
    /// The visible box of an object of a world file, in model space; see [`ModelCatalog::map_entry`].
    pub bounds: Bounds,
    /// The classes that use the model, the placeable ones first.
    pub classes: Vec<String>,
    /// The in-game name; [`None`] when no class has one that resolves, then the file name stands in.
    pub display_name: Option<String>,
    /// The in-game description.
    pub description: Option<String>,
}

/// The models of the game and of the chosen mods.
pub struct ModelCatalog {
    catalogue: Catalogue,
    files: GameFiles,
    /// The classes of `CfgVehicles` by lower-case name, as indexes into the entries of the catalogue.
    classes: BTreeMap<String, usize>,
    /// The entries of the models without a class, by their keys, as indexes into the entries.
    bare: BTreeMap<String, usize>,
    /// Sorted by path.
    models: Vec<ModelInfo>,
    warnings: Vec<String>,
}

/// One source: the game or a mod.
struct Source {
    /// `vanilla`, the Workshop id or a hash of the folder. It names the cache files.
    key: String,
    root: PathBuf,
    origin: ModelSource,
    /// The PBOs with a config or a stringtable, in load order, with their names relative to `root`.
    pbos: Vec<(PathBuf, String)>,
    /// Leave out the mod folders below `root`.
    skip_mod_folders: bool,
}

/// An error of dayzmake-core about `path`.
fn core<'a>(
    what: &'static str,
    path: &'a Path,
) -> impl FnOnce(std::io::Error) -> CatalogReadError + 'a {
    move |source| CatalogReadError::Dayzmake {
        what,
        path: path.to_path_buf(),
        source,
    }
}

/// The game and the mods as sources. A mod listed twice is read once.
fn sources(
    game: &Path,
    mods: &[ResolvedMod],
    warnings: &mut Warnings,
    notes: &mut Vec<String>,
) -> Result<Vec<Source>, CatalogReadError> {
    let mut sources = vec![Source {
        key: VANILLA.to_string(),
        root: game.to_path_buf(),
        origin: ModelSource::Game,
        pbos: vanilla_config_pbos_with_warnings(game, warnings)
            .map_err(core("cannot read the game in", game))?,
        skip_mod_folders: true,
    }];
    let mut keys = BTreeSet::new();
    for one in mods {
        let resolved = resolve_mod(&ModSpec::Dir(one.dir.clone()), Branch::Stable, &[])
            .map_err(core("cannot read the mod in", &one.dir))?;
        let key = one
            .workshop_id
            .map_or_else(|| dir_hash(&resolved.dir), |id| id.to_string());
        if !keys.insert(key.clone()) {
            notes.push(format!("the mod {} is chosen twice", one.name));
            continue;
        }
        let pbos = resolved
            .pbos
            .into_iter()
            .map(|path| {
                let relative = path.strip_prefix(&resolved.dir).unwrap_or(&path);
                let relative = relative
                    .components()
                    .map(|part| part.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/");
                (path, relative)
            })
            .collect();
        sources.push(Source {
            key,
            root: resolved.dir,
            origin: ModelSource::Mod {
                workshop_id: one.workshop_id,
                name: one.name.clone(),
            },
            pbos,
            skip_mod_folders: false,
        });
    }
    Ok(sources)
}

impl ModelCatalog {
    /// Reads the models of the game in `game` and of `mods`, in load order, with the texts in `language`
    /// (the name of a column of the stringtables, such as `english`). The indexes are cached in `cache_dir`,
    /// a folder of Náves for this (`<cache>/catalog`), which is created when it is missing.
    ///
    /// # Errors
    ///
    /// Fails when the game or a mod cannot be read. A PBO with damaged data is not an error, it is one of
    /// the [`ModelCatalog::warnings`].
    pub fn open(
        game: &Path,
        mods: &[ResolvedMod],
        language: &str,
        cache_dir: &Path,
    ) -> Result<ModelCatalog, CatalogReadError> {
        std::fs::create_dir_all(cache_dir).map_err(io(cache_dir))?;
        let cache = CacheOptions::new(cache_dir.to_path_buf(), env!("CARGO_PKG_VERSION"));
        let mut warnings = Warnings::new();
        let mut notes = Vec::new();
        let sources = sources(game, mods, &mut warnings, &mut notes)?;

        let mut lists = Vec::new();
        let mut shapes = Vec::new();
        let mut configs = Vec::new();
        let mut table = Stringtable::new();
        for source in &sources {
            let root = source.root.as_path();
            let mut walk = FileIndexOptions::default();
            let mut read = ShapeOptions::default();
            if source.skip_mod_folders {
                walk = walk.without_mod_folders();
                read = read.without_mod_folders();
            }
            let inputs = pbo_files_with(root, &walk, &mut warnings)
                .map_err(core("cannot list the archives in", root))?;
            lists.push(
                files(root, &source.key, &walk, &mut warnings)
                    .map_err(core("cannot list the files in", root))?,
            );
            shapes.push(
                cached(
                    &cache,
                    &format!("shapes-{}", source.key),
                    &inputs,
                    false,
                    &mut warnings,
                    |w| ShapeIndex::build(root, &source.key, &read, w),
                )
                .map_err(core("cannot index the models in", root))?,
            );
            let inputs: Vec<PathBuf> = source.pbos.iter().map(|(path, _)| path.clone()).collect();
            configs.push(
                cached(
                    &cache,
                    &format!("config-{}", source.key),
                    &inputs,
                    false,
                    &mut warnings,
                    |w| {
                        let vanilla = source.origin == ModelSource::Game;
                        build_source(&source.key, BUILD, vanilla, &source.pbos, w)
                    },
                )
                .map_err(core("cannot index the configs in", root))?,
            );
            table.merge(stringtable::read_source(&source.pbos, &mut warnings));
        }
        let config = merge_sources(configs, BUILD, &mut warnings);
        let roots = sources
            .iter()
            .map(|source| (source.key.clone(), source.root.clone()))
            .collect();
        let files = GameFiles::new(FileLookup::new(lists), roots);
        let catalogue = Catalogue::new(files.lookup(), shapes, &config, &table, language);

        notes.extend(warnings.warnings().iter().map(ToString::to_string));
        let mut catalog = ModelCatalog {
            catalogue,
            files,
            classes: BTreeMap::new(),
            bare: BTreeMap::new(),
            models: Vec::new(),
            warnings: notes,
        };
        catalog.index(&sources);
        Ok(catalog)
    }

    /// Groups the entries of the catalogue by model and makes the list of models.
    fn index(&mut self, sources: &[Source]) {
        let origins: BTreeMap<&str, &ModelSource> = sources
            .iter()
            .map(|source| (source.key.as_str(), &source.origin))
            .collect();
        let mut groups: BTreeMap<String, Vec<&CatalogueEntry>> = BTreeMap::new();
        for (at, entry) in self.catalogue.entries().iter().enumerate() {
            // a model that is not found has no source
            if entry.model_source.is_empty() {
                continue;
            }
            let key = model_key(&entry.model);
            match &entry.class {
                None => {
                    self.bare.insert(key.clone(), at);
                }
                Some(class) => {
                    if let Some((root, name)) = class.split_once('/')
                        && root.eq_ignore_ascii_case("CfgVehicles")
                    {
                        self.classes.insert(name.to_ascii_lowercase(), at);
                    }
                }
            }
            groups.entry(key).or_default().push(entry);
        }
        let groups: Vec<_> = groups.into_iter().collect();
        // `map_entry` costs about 10 ms for all models of the game, so it needs no threads
        let models = groups
            .iter()
            .filter_map(|(key, entries)| {
                let bounds = self.map_entry(key)?.whole.measurement.visual?;
                let source = entries
                    .first()
                    .and_then(|entry| origins.get(entry.model_source.as_str()))?;
                Some(info(key, (*source).clone(), bounds, entries))
            })
            .collect();
        self.models = models;
    }

    /// The models, sorted by path.
    #[must_use]
    pub fn models(&self) -> &[ModelInfo] {
        &self.models
    }

    /// The model at `path`; case and `/` or `\` do not count.
    #[must_use]
    pub fn model(&self, path: &str) -> Option<&ModelInfo> {
        let key = model_key(path);
        let at = self
            .models
            .binary_search_by(|model| model.path.cmp(&key))
            .ok()?;
        self.models.get(at)
    }

    /// The entry of the core that a world-file object of the model at `path` has.
    ///
    /// The game gives such an object the class `Land_<file name>` when the model has a `class` property and
    /// the config has that class; then it is the entry of the class. Else it is the model file itself. The
    /// box of any other class is not that of the object: a class can turn the model or hide parts of it.
    #[must_use]
    pub fn map_entry(&self, path: &str) -> Option<CatalogueEntry> {
        let key = model_key(path);
        let entries = self.catalogue.entries();
        if let Some(entry) = self.land_class(&key).and_then(|at| entries.get(at))
            && model_key(&entry.model) == key
        {
            return Some(entry.clone());
        }
        match self.bare.get(&key).and_then(|at| entries.get(*at)) {
            Some(entry) => Some(entry.clone()),
            None => self.catalogue.model(&key),
        }
    }

    /// The index of the entry of the `Land_` class that the game gives an object of the model `key`.
    fn land_class(&self, key: &str) -> Option<usize> {
        let shape = self.catalogue.shape(key)?;
        shape
            .properties
            .iter()
            .find(|(name, value)| name == "class" && !value.is_empty())?;
        let file = key.rsplit('\\').next()?;
        let stem = file.strip_suffix(".p3d").unwrap_or(file);
        self.classes.get(&format!("land_{stem}")).copied()
    }

    /// The files of the game and the mods, as the catalog sees them.
    #[must_use]
    pub fn files(&self) -> &GameFiles {
        &self.files
    }

    /// What went wrong while reading, one line each.
    #[must_use]
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }
}

/// The [`ModelInfo`] of the model `key` with the entries of its classes.
fn info(key: &str, source: ModelSource, bounds: Bounds, entries: &[&CatalogueEntry]) -> ModelInfo {
    let category = match &source {
        ModelSource::Game => categories::of(key),
        ModelSource::Mod { name, .. } => Category::Mod(name.clone()),
    };
    // stable, so both halves stay in the order of the core
    let mut with_class: Vec<&CatalogueEntry> = entries
        .iter()
        .copied()
        .filter(|entry| entry.class.is_some())
        .collect();
    with_class.sort_by_key(|entry| !entry.placeable);
    // a set, because a mod can give one model very many classes
    let mut seen = BTreeSet::new();
    let classes = with_class
        .iter()
        .filter_map(|entry| entry.class.as_deref())
        .map(|class| class.rsplit('/').next().unwrap_or(class))
        .filter(|name| seen.insert(*name))
        .map(str::to_string)
        .collect();
    // a key that no stringtable resolves stays as written and is no name
    let text = |of: fn(&CatalogueEntry) -> &str| {
        with_class
            .iter()
            .map(|entry| of(entry))
            .find(|text| !text.is_empty() && !text.starts_with('$'))
            .map(str::to_string)
    };
    ModelInfo {
        path: key.to_string(),
        source,
        category,
        bounds,
        classes,
        display_name: text(|entry| &entry.display_name),
        description: text(|entry| &entry.description),
    }
}
