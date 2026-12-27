// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Every model of the game, of the chosen mods and of our own plant library, for the model browser and the placing of
//! objects.
//!
//! The work is that of the catalogue of dayzmake-core ([`dayzmake_core::index::catalogue`]): the files and
//! shapes of each source, its config and its stringtables, joined by the rules of the game. The shapes and
//! configs are cached per source in the given folder, keyed on the stamps of the PBOs. This module groups the
//! entries of the core by model and adds the category.
//!
//! The game is read without the mod folders inside it, so that a Workshop item in an install or a server folder
//! does not count as vanilla.

mod categories;
mod mods;
mod notes;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use dayzmake_core::error::printable;
use dayzmake_core::index::cache::{CacheOptions, dir_hash};
use dayzmake_core::index::catalogue::{
    Catalogue, CatalogueEntry, ShapeIndex, ShapeOptions, model_key,
};
use dayzmake_core::index::config::{
    ConfigLayer, ConfigSource, build_source, merge_sources, vanilla_config_pbos_with_warnings,
};
use dayzmake_core::index::files::{FileEntry, FileIndexOptions, FileLookup, files, pbo_files_with};
use dayzmake_core::index::find::{Query, find};
use dayzmake_core::index::mods::{ModSpec, resolve_mod};
use dayzmake_core::index::steam::Branch;
use dayzmake_core::index::stringtable::{self, Stringtable};
use dayzmake_core::measure::{Bounds, reversed_point};

use crate::catalog_read::{CatalogReadError, core, io};
use crate::game_files::GameFiles;
use crate::plant_library::keep_archive;
use notes::{Notes, cached_with_notes};

pub use mods::{Installed, MissingMod, ModPlaces, WhyMissing, installed, resolve_mods};

/// The build name that the config layers are made for.
const BUILD: &str = "stable";
/// The source name of the game.
pub(crate) const VANILLA: &str = "vanilla";
/// The source name of our plant library and the folder of its archive in the cache. No mod has it: those are named by
/// a number or a hash.
const LIBRARY_KEY: &str = "naves-plants";
/// The characters of a search query that count.
const MAX_QUERY_CHARS: usize = 256;
/// The class that holds the placeable classes of the game.
const CFG_VEHICLES: &str = "cfgvehicles";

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

/// A chosen mod that was found but gives the catalog no models.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnusableMod {
    /// The mod folder, as in [`ResolvedMod::dir`].
    pub dir: PathBuf,
    /// The name of the mod.
    pub name: String,
    /// What is wrong with it.
    pub why: Unusable,
}

/// Why a mod gives no models.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unusable {
    /// Its `addons` folder is not there or holds no PBO, as while Steam still downloads it.
    NoPbo,
    /// It cannot be read.
    Unreadable(String),
}

impl std::fmt::Display for Unusable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoPbo => f.write_str("no PBO in its addons folder"),
            Self::Unreadable(why) => write!(f, "it cannot be read: {why}"),
        }
    }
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
    /// Our own plant models ([`crate::plant_library`]), which come with the program. A build ships them with a world
    /// that uses one.
    Library,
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
    /// The visible box of an object of a world file, in model space: around the bounding centre, for an ODOL and
    /// an MLOD model alike; see [`ModelCatalog::map_entry`].
    pub bounds: Bounds,
    /// The bounding centre, the point of the model that a world file positions, in the coordinates of its author:
    /// add it to a point of `bounds` to measure it from the author's zero. An ODOL model stores it; for an MLOD
    /// model it is the one that `binarize` computes. Zero for a model without one.
    pub centre: [f32; 3],
    /// The classes that use the model, the placeable ones first.
    pub classes: Vec<String>,
    /// The in-game name; [`None`] when no class has one that resolves, then the file name stands in.
    pub display_name: Option<String>,
    /// The in-game description.
    pub description: Option<String>,
}

/// The models of the game, of the chosen mods and of our plant library.
pub struct ModelCatalog {
    catalogue: Catalogue,
    /// The game's and the mods' config merged, cut down to what a scene of a model asks for
    /// ([`keep_what_a_scene_needs`]): every class at the top level, and `CfgVehicles` with all its direct classes
    /// and with the direct classes of its own bases. A scene takes the selections, textures and materials of its
    /// class from here ([`crate::model_mesh`]). The whole merge is neither kept, because it is about ten times as
    /// large, nor cached, so it cannot be made again from the catalogue.
    config: ConfigLayer,
    files: GameFiles,
    /// The classes of `CfgVehicles` by lower-case name, as indexes into the entries of the catalogue.
    classes: BTreeMap<String, usize>,
    /// The entries of the models without a class, by their keys, as indexes into the entries.
    bare: BTreeMap<String, usize>,
    /// Sorted by path.
    models: Vec<ModelInfo>,
    warnings: Vec<String>,
    /// The warnings that do not come from the game's own files, and how many they are.
    problems: (Vec<String>, usize),
    languages: Vec<String>,
    unusable: Vec<UnusableMod>,
}

/// One source: the game, a mod or our plant library.
struct Source {
    /// `vanilla`, the Workshop id, a hash of the folder or [`LIBRARY_KEY`]. It names the cache files.
    key: String,
    root: PathBuf,
    /// The folder of a mod as it was given.
    given: PathBuf,
    origin: ModelSource,
    /// The PBOs with a config or a stringtable, in load order, with their names relative to `root`.
    pbos: Vec<(PathBuf, String)>,
    /// Leave out the mod folders below `root`.
    skip_mod_folders: bool,
}

/// How the folder of `source` is walked: the game without the mod folders inside it.
fn walk_of(source: &Source) -> FileIndexOptions {
    if source.skip_mod_folders {
        FileIndexOptions::default().without_mod_folders()
    } else {
        FileIndexOptions::default()
    }
}

/// The files of every PBO of `source`.
fn file_list(source: &Source, notes: &mut Notes) -> Result<Vec<FileEntry>, CatalogReadError> {
    let root = source.root.as_path();
    files(root, &source.key, &walk_of(source), notes)
        .map_err(core("cannot list the files in", root))
}

/// The files, shapes, config and texts of one source.
type ReadSource = (Vec<FileEntry>, ShapeIndex, ConfigSource, Stringtable);

/// Reads `source`, from the caches in `cache` where they are still current.
fn read_source(
    source: &Source,
    cache: &CacheOptions,
    notes: &mut Notes,
) -> Result<ReadSource, CatalogReadError> {
    let root = source.root.as_path();
    let walk = walk_of(source);
    // the warnings about folders come from `file_list`, which is not cached
    let mut read = ShapeOptions::default().without_folder_warnings();
    if source.skip_mod_folders {
        read = read.without_mod_folders();
    }
    let inputs =
        pbo_files_with(root, &walk, notes).map_err(core("cannot list the archives in", root))?;
    let files = file_list(source, notes)?;
    let shapes = cached_with_notes(
        cache,
        &format!("shapes-{}", source.key),
        &inputs,
        notes,
        |w| ShapeIndex::build(root, &source.key, &read, w),
    )
    .map_err(core("cannot index the models in", root))?;
    let config = read_config(source, cache, notes)?;
    let texts = stringtable::read_source(&source.pbos, notes);
    Ok((files, shapes, config, texts))
}

/// The config of `source`, from the cache where it is still current.
fn read_config(
    source: &Source,
    cache: &CacheOptions,
    notes: &mut Notes,
) -> Result<ConfigSource, CatalogReadError> {
    let inputs: Vec<PathBuf> = source.pbos.iter().map(|(path, _)| path.clone()).collect();
    cached_with_notes(
        cache,
        &format!("config-{}", source.key),
        &inputs,
        notes,
        |w| {
            let vanilla = source.origin == ModelSource::Game;
            build_source(&source.key, BUILD, vanilla, &source.pbos, w)
        },
    )
    .map_err(core("cannot index the configs in", &source.root))
}

/// Where the indexes are cached, in the folder `dir` of Náves.
fn cache_options(dir: &Path) -> Result<CacheOptions, CatalogReadError> {
    std::fs::create_dir_all(dir).map_err(io(dir))?;
    Ok(CacheOptions::new(
        dir.to_path_buf(),
        env!("CARGO_PKG_VERSION"),
    ))
}

/// The `CfgPatches` classes that one PBO provides, in lower case.
pub(crate) struct PboPatches {
    /// The source key.
    pub(crate) source: String,
    /// The PBO relative to its source.
    pub(crate) pbo: String,
    pub(crate) provides: Vec<String>,
}

/// The config PBOs of the sources `keys` with their `CfgPatches`, in load order: the game, then the mods in their
/// order, the PBOs of each by path. The configs are cached as for the [`ModelCatalog`]. The second value is what
/// went wrong while reading a mod.
pub(crate) fn patches_of(
    game: &Path,
    mods: &[ResolvedMod],
    keys: &BTreeSet<&str>,
    cache_dir: &Path,
) -> Result<(Vec<PboPatches>, Vec<String>), CatalogReadError> {
    let cache = cache_options(cache_dir)?;
    // what is wrong with a source as a whole is told by `files_of`
    let mut listing = Notes::default();
    let mut unusable = Vec::new();
    let mut notes = Notes::default();
    let mut out = Vec::new();
    let mut game_listing = Notes::default();
    for source in sources(game, mods, &mut game_listing, &mut listing, &mut unusable)? {
        if !keys.contains(source.key.as_str()) {
            continue;
        }
        // the game's own config warnings are not about this project
        let mut own = Notes::default();
        let into = match source.origin {
            ModelSource::Game => &mut own,
            ModelSource::Mod { .. } | ModelSource::Library => &mut notes,
        };
        let config = read_config(&source, &cache, into)?;
        out.extend(config.parts.into_iter().map(|part| PboPatches {
            source: source.key.clone(),
            pbo: part.pbo,
            provides: part.patches.provides,
        }));
    }
    Ok((out, notes.into_lines()))
}

/// The [`GameFiles`] of `sources`, whose files are `lists`, in the same order.
fn game_files(sources: &[Source], lists: Vec<Vec<FileEntry>>) -> GameFiles {
    let roots = sources
        .iter()
        .map(|source| (source.key.clone(), source.root.clone()))
        .collect();
    GameFiles::new(FileLookup::new(lists), roots)
}

/// The files of the game and the mods.
pub(crate) struct Listed {
    pub(crate) files: GameFiles,
    /// What went wrong while listing them.
    pub(crate) warnings: Vec<String>,
    /// The mods that give no files.
    pub(crate) unusable: Vec<UnusableMod>,
    /// The mods of which something could not be listed: their folder, as given, and what went wrong.
    pub(crate) damaged: Vec<(PathBuf, String)>,
    /// The folder of each mod that was listed, as it was given, with its source key.
    pub(crate) keys: Vec<(PathBuf, String)>,
}

/// The files of the game in `game` and of `mods`, without the shapes and the configs.
pub(crate) fn files_of(game: &Path, mods: &[ResolvedMod]) -> Result<Listed, CatalogReadError> {
    let mut game_notes = Notes::default();
    let mut notes = Notes::default();
    let mut listed = Vec::new();
    let mut lists = Vec::new();
    let mut unusable = Vec::new();
    let mut damaged = Vec::new();
    for source in sources(game, mods, &mut game_notes, &mut notes, &mut unusable)? {
        let mut own = Notes::default();
        match file_list(&source, &mut own) {
            Ok(list) => {
                let lines = own.into_lines();
                if source.origin != ModelSource::Game && !lines.is_empty() {
                    damaged.push((source.given.clone(), lines.join("; ")));
                }
                for line in lines {
                    notes.add(None, line);
                }
                note_dead(&source, &list, &mut unusable);
                listed.push(source);
                lists.push(list);
            }
            Err(why) => left_out(&source, why, &mut notes, &mut unusable)?,
        }
    }
    let keys = listed
        .iter()
        .filter(|source| source.origin != ModelSource::Game)
        .map(|source| (source.given.clone(), source.key.clone()))
        .collect();
    Ok(Listed {
        files: game_files(&listed, lists),
        warnings: [game_notes.into_lines(), notes.into_lines()].concat(),
        unusable,
        damaged,
        keys,
    })
}

/// A mod that has PBOs and no file in any of them gives no models: they are all damaged.
fn note_dead(source: &Source, files: &[FileEntry], unusable: &mut Vec<UnusableMod>) {
    if let ModelSource::Mod { name, .. } = &source.origin
        && !source.pbos.is_empty()
        && files.is_empty()
    {
        unusable.push(UnusableMod {
            dir: source.given.clone(),
            name: name.clone(),
            why: Unusable::Unreadable("none of its PBOs can be read".to_string()),
        });
    }
}

/// What happens when `source` cannot be read: a mod or our library is left out with a warning, so that it does not take
/// the game's models away; the game is an error.
fn left_out(
    source: &Source,
    why: CatalogReadError,
    notes: &mut Notes,
    unusable: &mut Vec<UnusableMod>,
) -> Result<(), CatalogReadError> {
    match &source.origin {
        ModelSource::Game => Err(why),
        ModelSource::Mod { name, .. } => {
            notes.add(None, format!("the mod {name} is left out: {why}"));
            unusable.push(UnusableMod {
                dir: source.given.clone(),
                name: name.clone(),
                why: Unusable::Unreadable(why.to_string()),
            });
            Ok(())
        }
        ModelSource::Library => {
            note_no_library(&why, notes);
            Ok(())
        }
    }
}

/// Our plant models cannot be read or written: the others stay.
fn note_no_library(why: &CatalogReadError, notes: &mut Notes) {
    notes.add(None, format!("the plants of Náves are left out: {why}"));
}

/// Our plant library as a source, with its archive in the folder `cache_dir`. It has no classes and no texts, so its
/// config is not read.
fn library_source(cache_dir: &Path) -> Result<Source, CatalogReadError> {
    let root = cache_dir.join(LIBRARY_KEY);
    keep_archive(&root).map_err(io(&root))?;
    Ok(Source {
        key: LIBRARY_KEY.to_string(),
        given: root.clone(),
        root,
        origin: ModelSource::Library,
        pbos: Vec::new(),
        skip_mod_folders: false,
    })
}

/// The game and the mods as sources. A mod listed twice is read once.
fn sources(
    game: &Path,
    mods: &[ResolvedMod],
    game_notes: &mut Notes,
    notes: &mut Notes,
    unusable: &mut Vec<UnusableMod>,
) -> Result<Vec<Source>, CatalogReadError> {
    let mut sources = vec![Source {
        key: VANILLA.to_string(),
        root: game.to_path_buf(),
        given: game.to_path_buf(),
        origin: ModelSource::Game,
        pbos: vanilla_config_pbos_with_warnings(game, game_notes)
            .map_err(core("cannot read the game in", game))?,
        skip_mod_folders: true,
    }];
    let mut keys = BTreeSet::new();
    for one in mods {
        let resolved = match resolve_mod(&ModSpec::Dir(one.dir.clone()), Branch::Stable, &[]) {
            Ok(resolved) => resolved,
            Err(why) => {
                notes.add(None, format!("the mod {} is left out: {why}", one.name));
                unusable.push(UnusableMod {
                    dir: one.dir.clone(),
                    name: one.name.clone(),
                    why: Unusable::Unreadable(why.to_string()),
                });
                continue;
            }
        };
        let key = one
            .workshop_id
            .map_or_else(|| dir_hash(&resolved.dir), |id| id.to_string());
        if !keys.insert(key.clone()) {
            notes.add(None, format!("the mod {} is chosen twice", one.name));
            continue;
        }
        if resolved.pbos.is_empty() {
            notes.add(
                None,
                format!("the mod {} has no PBO in its addons folder", one.name),
            );
            unusable.push(UnusableMod {
                dir: one.dir.clone(),
                name: one.name.clone(),
                why: Unusable::NoPbo,
            });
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
            given: one.dir.clone(),
            origin: ModelSource::Mod {
                workshop_id: one.workshop_id,
                name: one.name.clone(),
            },
            pbos,
            skip_mod_folders: false,
        });
    }
    tell_apart(&mut sources);
    Ok(sources)
}

/// Gives mods that share a name a distinct one, with their Workshop id or folder.
fn tell_apart(sources: &mut [Source]) {
    let mut count: BTreeMap<String, usize> = BTreeMap::new();
    for source in sources.iter() {
        if let ModelSource::Mod { name, .. } = &source.origin {
            *count.entry(name.to_lowercase()).or_default() += 1;
        }
    }
    for source in sources.iter_mut() {
        let root = source.root.file_name();
        if let ModelSource::Mod { workshop_id, name } = &mut source.origin
            && count.get(&name.to_lowercase()).is_some_and(|n| *n > 1)
        {
            let tail = workshop_id.map_or_else(
                || root.map_or_else(String::new, |f| f.to_string_lossy().into_owned()),
                |id| id.to_string(),
            );
            *name = format!("{name} ({tail})");
        }
    }
}

/// The kind of the core's warning for a key that a stringtable has more than once.
const REPEATED_TEXT: &str = "api-stringtable-row";

impl ModelCatalog {
    /// Reads the models of the game in `game`, of `mods`, in load order, and of our plant library, with the texts in
    /// `language` (the name of a column of the stringtables, such as `english`). The indexes are cached in `cache_dir`,
    /// a folder of Náves for this (`<cache>/catalog`), which is created when it is missing.
    ///
    /// # Errors
    ///
    /// Fails when the game cannot be read. A mod that cannot be read is left out and is in
    /// [`ModelCatalog::unusable`]; a PBO with damaged data is not an error, it is one of the
    /// [`ModelCatalog::warnings`].
    pub fn open(
        game: &Path,
        mods: &[ResolvedMod],
        language: &str,
        cache_dir: &Path,
    ) -> Result<ModelCatalog, CatalogReadError> {
        let cache = cache_options(cache_dir)?;
        let mut game_notes = Notes::default();
        let mut notes = Notes::default();
        let mut listed = Vec::new();
        let mut lists = Vec::new();
        let mut shapes = Vec::new();
        let mut configs = Vec::new();
        let mut table = Stringtable::new();
        let mut unusable = Vec::new();
        let mut sources = sources(game, mods, &mut game_notes, &mut notes, &mut unusable)?;
        // last, so that ours count and not a copy in the mod of another world
        match library_source(cache_dir) {
            Ok(library) => sources.push(library),
            Err(why) => note_no_library(&why, &mut notes),
        }
        for source in sources {
            let into = if source.origin == ModelSource::Game {
                &mut game_notes
            } else {
                &mut notes
            };
            match read_source(&source, &cache, into) {
                Ok((files, shape, config, texts)) => {
                    note_dead(&source, &files, &mut unusable);
                    lists.push(files);
                    shapes.push(shape);
                    configs.push(config);
                    table.merge(texts);
                    listed.push(source);
                }
                Err(why) => left_out(&source, why, &mut notes, &mut unusable)?,
            }
        }
        let sources = listed;
        // without mods there is only the game to merge
        let of_a_mod = |source: &Source| matches!(source.origin, ModelSource::Mod { .. });
        let into = if sources.iter().any(of_a_mod) {
            &mut notes
        } else {
            &mut game_notes
        };
        let mut config = merge_sources(configs, BUILD, into);
        let files = game_files(&sources, lists);
        let catalogue = Catalogue::new(files.lookup(), shapes, &config, &table, language);
        keep_what_a_scene_needs(&mut config);

        let mut catalog = ModelCatalog {
            catalogue,
            config,
            files,
            classes: BTreeMap::new(),
            bare: BTreeMap::new(),
            models: Vec::new(),
            warnings: Vec::new(),
            problems: (Vec::new(), 0),
            languages: table.languages().to_vec(),
            unusable,
        };
        catalog.index(&sources, &mut game_notes, &mut notes);
        catalog.warnings = game_notes.take(REPEATED_TEXT).into_lines();
        game_notes.merge(notes);
        catalog.problems = game_notes.into_told();
        catalog.warnings.extend(catalog.problems.0.iter().cloned());
        for line in &catalog.warnings {
            tracing::warn!("reading the models: {line}");
        }
        Ok(catalog)
    }

    /// Groups the entries of the catalogue by model and makes the list of models.
    fn index(&mut self, sources: &[Source], game_notes: &mut Notes, notes: &mut Notes) {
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
        // `map_entry` costs about 10 ms for all models of the game, so it needs no threads
        let mut models = Vec::new();
        for (key, entries) in &groups {
            let Some(entry) = self.map_entry(key) else {
                continue;
            };
            if let Err(why) = &entry.measurement {
                let text = format!("the model {} cannot be read: {why}", printable(key));
                let of_game = entries.first().is_some_and(|entry| {
                    origins.get(entry.model_source.as_str()) == Some(&&ModelSource::Game)
                });
                let into = if of_game {
                    &mut *game_notes
                } else {
                    &mut *notes
                };
                into.add(Some("naves-model-unread"), text);
                continue;
            }
            // a helper model has no visual mesh
            let Some(bounds) = entry.whole.measurement.visual else {
                continue;
            };
            let Some(source) = entries
                .first()
                .and_then(|entry| origins.get(entry.model_source.as_str()))
            else {
                continue;
            };
            let shape = self.catalogue.shape(key);
            let stored = shape.and_then(|shape| shape.center);
            let computed = shape.and_then(|shape| shape.binarized_center);
            // an ODOL box is around the stored centre already, an MLOD box is in the author's coordinates
            let bounds = match (stored, computed) {
                (None, Some(centre)) => around(bounds, centre, entry.reversed),
                _ => bounds,
            };
            let centre = stored.or(computed).unwrap_or_default();
            models.push(info(key, (*source).clone(), bounds, centre, entries));
        }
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

    /// The models that match the words of `query`, the best first, at most `limit` of them.
    ///
    /// The rules and the order are those of [`dayzmake_core::index::find`], over all classes of a model, also
    /// those that are not placeable: each word must match, case does not count, and a match in the class or file
    /// name comes before one in the in-game name, the folder names and the description. A model has the place
    /// of its best class. Only the first 256 characters of `query` count. A query without a word finds nothing.
    #[must_use]
    pub fn search(&self, query: &str, limit: usize) -> Vec<&ModelInfo> {
        let cut = query
            .char_indices()
            .nth(MAX_QUERY_CHARS)
            .map_or(query.len(), |(at, _)| at);
        let mut words = Query::default();
        words.words = query
            .get(..cut)
            .unwrap_or_default()
            .split_whitespace()
            .map(str::to_string)
            .collect();
        if words.words.is_empty() {
            return Vec::new();
        }
        words.all = true;
        let hits = match find(self.catalogue.entries(), &words) {
            Ok(found) => found.hits,
            // the core refuses only an empty query, a bad regular expression and bad size limits
            Err(why) => {
                tracing::warn!("cannot search the models: {why}");
                return Vec::new();
            }
        };
        let mut seen = BTreeSet::new();
        hits.into_iter()
            .filter_map(|hit| self.model(&hit.model))
            .filter(|model| seen.insert(model.path.as_str()))
            .take(limit)
            .collect()
    }

    /// The entry of the core that a world-file object of the model at `path` has. Its boxes are those of the
    /// file: for an MLOD model they are in the author's coordinates, not around the centre as
    /// [`ModelInfo::bounds`].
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

    /// The languages of the stringtables that were read, lower case, in the order of the files.
    #[must_use]
    pub fn languages(&self) -> &[String] {
        &self.languages
    }

    /// The mods that are on this machine but give no models, in load order.
    #[must_use]
    pub fn unusable(&self) -> &[UnusableMod] {
        &self.unusable
    }

    /// The files of the game and the mods, as the catalog sees them.
    #[must_use]
    pub fn files(&self) -> &GameFiles {
        &self.files
    }

    /// The catalogue of the core that the entries, the shapes and the texts come from.
    pub(crate) fn catalogue(&self) -> &Catalogue {
        &self.catalogue
    }

    /// The part of the merged config that a scene needs, for [`crate::model_mesh`]: what
    /// [`keep_what_a_scene_needs`] kept of it.
    pub(crate) fn config(&self) -> &ConfigLayer {
        &self.config
    }

    /// What went wrong while reading, one message each, the same on every start. Of one kind at most ten are
    /// told and the others counted.
    #[must_use]
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// The [`ModelCatalog::warnings`] a person can do something about, and how many warnings they stand for: a
    /// line that counts others stands for that many. Left out are the keys the game's own stringtables repeat, which
    /// every install has.
    #[must_use]
    pub fn problems(&self) -> (&[String], usize) {
        (&self.problems.0, self.problems.1)
    }
}

/// Cuts `config` down to what a scene of a model asks for, so that the catalog does not hold the whole merged
/// config.
///
/// A scene reads `hiddenSelections`, `hiddenSelectionsTextures` and `hiddenSelectionsMaterials` of the class of
/// its model and nothing else of the config ([`dayzmake_core::render::entry_scene_options`]), and `ClassView` of
/// the core follows the base classes of that class. So what stays is every class at the top level, and
/// `CfgVehicles` with all its direct classes and with the direct classes of the bases that it inherits from: a
/// base class is looked for among the classes of the scope of a class and else at the top level
/// ([`dayzmake_core::index::config_query`]). The properties of a class that stays are kept whole, which is about
/// a tenth of the merge; [`ConfigLayer::prop_count`] stays the count of the whole merge, which nothing reads
/// once the catalogue is made.
fn keep_what_a_scene_needs(config: &mut ConfigLayer) {
    let mut scopes = BTreeSet::from([String::new(), CFG_VEHICLES.to_string()]);
    let mut base = config
        .nodes
        .get(CFG_VEHICLES)
        .and_then(|node| node.parent.clone());
    // a chain that returns to a class it has seen ends here
    while let Some(name) = base {
        let key = name.to_ascii_lowercase();
        if !scopes.insert(key.clone()) {
            break;
        }
        base = config.nodes.get(&key).and_then(|node| node.parent.clone());
    }
    config.nodes.retain(|key, _| match key.split_once('/') {
        None => true,
        Some((scope, name)) => !name.contains('/') && scopes.contains(scope),
    });
}

/// `bounds`, in the author's coordinates, around the bounding centre `centre`. The box of a class with
/// `reversed` is turned about the author's zero already; the game turns the binarized model about its centre.
fn around(bounds: Bounds, centre: [f32; 3], reversed: bool) -> Bounds {
    let [x, y, z] = if reversed {
        reversed_point(centre)
    } else {
        centre
    };
    let moved = |[px, py, pz]: [f32; 3]| [px - x, py - y, pz - z];
    Bounds::new(moved(bounds.min), moved(bounds.max))
}

/// The [`ModelInfo`] of the model `key` with the entries of its classes.
fn info(
    key: &str,
    source: ModelSource,
    bounds: Bounds,
    centre: [f32; 3],
    entries: &[&CatalogueEntry],
) -> ModelInfo {
    let category = match &source {
        ModelSource::Game => categories::of(key),
        ModelSource::Mod { name, .. } => Category::Mod(name.clone()),
        ModelSource::Library => Category::Plants,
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
        centre,
        classes,
        display_name: text(|entry| &entry.display_name),
        description: text(|entry| &entry.description),
    }
}

#[cfg(test)]
mod tests {
    //! What the catalog keeps of the config: a scene of a model asks a class of `CfgVehicles` for three
    //! properties, and the kept config must answer as the whole one does.

    use dayzmake_core::index::config_query::ClassView;
    use dayzmake_core::pbo::{PBO, PackOptions};
    use dayzmake_core::warning::Warnings;

    use super::*;

    /// The properties of a class that a scene of a model asks for: the names of its selections and their textures
    /// and materials ([`dayzmake_core::render::entry_scene_options`]).
    const SCENE_PROPS: [&str; 3] = [
        "hiddenselections",
        "hiddenselectionstextures",
        "hiddenselectionsmaterials",
    ];

    /// A config of classes of `CfgVehicles` with a base two steps up, a base at the top level, a base inside a
    /// class that `CfgVehicles` itself inherits from, and a class outside `CfgVehicles` with the same properties.
    const TEXT: &str = "\
class VehiclesBase { class InBase { hiddenSelections[] = {\"shed\"}; }; };
class CfgVehicles: VehiclesBase {
    class HouseBase { hiddenSelections[] = {\"body\"}; hiddenSelectionsTextures[] = {\"a_co.paa\"}; hiddenSelectionsMaterials[] = {\"a.rvmat\"}; };
    class Middle: HouseBase { };
    class Land_House: Middle { scope = 2; model = \"\\dz\\house.p3d\"; };
    class Land_Barn: TopBase { scope = 2; model = \"\\dz\\barn.p3d\"; };
    class Land_Shed: InBase { scope = 2; model = \"\\dz\\shed.p3d\"; };
};
class TopBase { hiddenSelections[] = {\"door\"}; hiddenSelectionsMaterials[] = {\"a.rvmat\"}; };
class CfgWeapons { class Rifle { hiddenSelectionsTextures[] = {\"b_co.paa\"}; }; };
";

    /// The classes of the config `text`, as the merge of one source gives them.
    fn layer(text: &str) -> ConfigLayer {
        let dir = tempfile::tempdir().unwrap();
        let tree = dir.path().join("tree");
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(tree.join("$PBOPREFIX$"), "dz\\test").unwrap();
        std::fs::write(tree.join("config.cpp"), text).unwrap();
        let mut warnings = Warnings::new();
        let packed = PBO::from_directory(&tree, &PackOptions::pack(), None, &mut warnings).unwrap();
        let mut bytes = Vec::new();
        packed.write(&mut bytes).unwrap();
        let pbo = dir.path().join("test.pbo");
        std::fs::write(&pbo, bytes).unwrap();
        let parts = vec![(pbo, "test.pbo".to_string())];
        let source = build_source("test", BUILD, false, &parts, &mut warnings).unwrap();
        merge_sources(vec![source], BUILD, &mut warnings)
    }

    /// Whether a scene of a model may ask about the class at `key`: it is a class directly below `CfgVehicles`,
    /// which is where the classes live that a world file places.
    fn is_a_class_of_a_model(key: &str) -> bool {
        key.strip_prefix(CFG_VEHICLES)
            .and_then(|rest| rest.strip_prefix('/'))
            .is_some_and(|name| !name.contains('/'))
    }

    /// Compares what `other` answers with what `full` answers for every class that a scene can ask about: the
    /// number of answers compared.
    ///
    /// A name that no class of `full` answers fails: a misspelt one is answered with `None` by both sides for every
    /// class, which would compare as equal and stay unnoticed.
    fn compare_answers(full: &ConfigLayer, other: &ConfigLayer) -> usize {
        let mut whole = ClassView::new(full);
        let mut kept = ClassView::new(other);
        let mut compared = 0;
        let mut answered: BTreeMap<&str, usize> = BTreeMap::new();
        for key in full.nodes.keys().filter(|key| is_a_class_of_a_model(key)) {
            for name in SCENE_PROPS {
                let answer = whole.property(key, name);
                assert_eq!(answer, kept.property(key, name), "{key}: {name}");
                if answer.is_some() {
                    *answered.entry(name).or_default() += 1;
                }
                compared += 1;
            }
        }
        for name in SCENE_PROPS {
            assert!(
                answered.get(name).copied().unwrap_or(0) > 0,
                "no class answers {name}"
            );
        }
        compared
    }

    #[test]
    fn the_kept_config_answers_like_the_whole_one() {
        let full = layer(TEXT);
        let mut kept = full.clone();
        keep_what_a_scene_needs(&mut kept);

        // the five classes of `CfgVehicles`, each with the three names
        assert_eq!(compare_answers(&full, &kept), 5 * SCENE_PROPS.len());
        // what a scene does not ask about is gone, with the classes below it
        assert!(!kept.nodes.contains_key("cfgweapons/rifle"));
        // the classes at the top level stay: a base class of a model is looked for there too
        assert!(kept.nodes.contains_key("cfgweapons"));
        assert!(kept.nodes.contains_key("topbase"));
        // and so does the base of a class of `CfgVehicles`
        assert!(kept.nodes.contains_key("cfgvehicles/housebase"));
        // and the class inside a base of `CfgVehicles`, which is a base of `Land_Shed` too
        assert!(kept.nodes.contains_key("vehiclesbase/inbase"));
    }

    #[test]
    #[ignore = "needs DayZ"]
    #[expect(
        clippy::print_stdout,
        reason = "a measurement on the real install, run by hand"
    )]
    fn the_kept_config_of_the_game_answers_like_the_whole_one() {
        let game = crate::tools::Tools::locate().unwrap().binarize.dayz;
        let dir = tempfile::tempdir().unwrap();
        let cache = cache_options(dir.path()).unwrap();
        let mut notes = Notes::default();
        let mut game_notes = Notes::default();
        let mut unusable = Vec::new();
        let sources = sources(&game, &[], &mut game_notes, &mut notes, &mut unusable).unwrap();
        let mut warnings = Warnings::new();
        let mut configs = Vec::new();
        for source in &sources {
            configs.push(read_config(source, &cache, &mut notes).unwrap());
        }
        let full = merge_sources(configs, BUILD, &mut warnings);
        let catalog = ModelCatalog::open(&game, &[], "english", dir.path()).unwrap();

        let answers = compare_answers(&full, catalog.config());
        let model_classes = full
            .nodes
            .keys()
            .filter(|key| is_a_class_of_a_model(key))
            .count();
        println!("{model_classes} classes of CfgVehicles");
        println!("{answers} answers compared");
        assert_eq!(answers, model_classes * SCENE_PROPS.len());
    }
}
