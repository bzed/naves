// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The build pipeline: project, DEM and tools in; a signed mod and a server mission out.
//!
//! Layout below `<project>/build/`:
//!
//! ```text
//! staging/P/naves/worlds/<world>/   what binarize reads (8WVR, config.cpp, .paa, .rvmat)
//! staging/P/naves/plants/           our own plant models, when the world has one: binarize only looks at them
//! staging/binarize/                 what binarize wrote (<world>.wrp, binarize.log)
//! staging/pack/naves/worlds/<world>/ what is packed (OPRW world replaces the 8WVR)
//! staging/pack/naves/plants/        our own plant models, packed as an archive of their own
//! @naves_<world>/{addons,keys}/     the mod
//! missions/dayzOffline.<world>/     the server mission
//! logs/                             tool logs
//! ```
//!
//! `staging`, the mod folder and `missions` are removed before every build, so nothing of an earlier
//! build (a different grid size, an old PBO) ends up in the new mod. `<project>/secrets/` is never removed.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::path::{Path, PathBuf};

use dayzmake_core::paa::{Paa, PaaFormat};
use dayzmake_core::pbo::{PBO, PackOptions};
use dayzmake_core::sign::{BIPrivateKey, BISignVersion, signature_path};
use dayzmake_core::warning::Warnings;
use naves_core::bridgekind::{BridgeFit, BridgeKind};
use naves_core::buildings::BUILDING_PRESET;
use naves_core::buildings::network::ChangedRoad;
use naves_core::catalog::{
    PARTS_PREFIX, PieceCatalog, SAKHAL_PARTS_PREFIX, model_key, rail, water,
};
use naves_core::conform::ConformError;
use naves_core::culvert::PIPE_PRESET;
use naves_core::dem::DemError;
use naves_core::heightmap::{Heightmap, HeightmapError};
use naves_core::imagery::{ImageryError, TileImagery, load_imagery};
use naves_core::lot::{LotReport, SurfaceSource, centre};
use naves_core::netclean::CleanReport;
use naves_core::objects::{OverridesError, PlacedObject};
use naves_core::profile::ProfileError;
use naves_core::project::{ImageryFile, Project, ProjectError, TreeCoverFile};
use naves_core::reroute::{Candidate, RerouteReport, ZoneOutcome};
use naves_core::roadplace::PlaceError;
use naves_core::smooth::SmoothReport;
use naves_core::stop::Stop;
use naves_core::surface::{SurfaceClass, SurfaceError};
use naves_core::weather::RealWeather;
use naves_formats::paa::{ColourTags, PaaError, with_colour_tags};
use naves_formats::wrp8::{EditableWorld, WorldObject};
use rayon::prelude::*;

use crate::bridge::copy_tree;
use crate::build_mods::{Chosen, ModList};
use crate::catalog_read::check_forest_models;
use crate::catalog_read::{
    CatalogReadError, ROADS_FOLDER, find_ci, in_road_catalog_folder, road_catalog, unpack_roads,
    unpack_used,
};
use crate::config::{navmesh_seed, prefix, world_config_declaring};
use crate::generate::{Generated, Stages, WithoutPlants, generate_in_pool, needed_plants};
use crate::layers::{LayerSet, build_layers, climate_materials, missing_world_pack};
use crate::mission::{MissionError, loot_classes, loot_groups, write_mission};
use crate::osm_report::{OsmSummary, source_notices};
use crate::plant_library::{
    LIBRARY_ADDON, LIBRARY_PBO, LIBRARY_PREFIX, library_model, write_library,
};
use crate::scripts::{MISSION_SCRIPT_DIR, MISSION_SCRIPT_FILE, mission_script};
use crate::staged_models::{
    ModelError, StagedModels, bounding_centre, check_model_paths, model_file,
};
use crate::tools::{ToolError, Tools};
use crate::transform::{Orientation, object_transform, orientation_of};
use crate::tree_catalog::{plant_archives_of, unpack_plants};
use crate::vegetation_stage::{Tilt, unreadable_tree_cover};
use crate::weather_fetch::SOURCE as WEATHER_SOURCE;
use naves_core::crosses::{CROSS_PRESET, cross_model};
use naves_core::edits::{EditIssue, TerrainIssue};
use naves_core::forestry::FOREST_PRESET;
use naves_core::forestry::models::forest_model;
use naves_core::objects::Leaning;
use naves_core::osmkind::PlaceName;
use naves_core::power::POWER_PRESET;
use naves_core::power::models::{HV_TOWER, pole_model};
use naves_core::power::wires::WirePiece;
use naves_core::rocks::{ROCK_PRESET, rock_model};
use naves_core::validate::sort_violations;
use naves_core::vegetation::TREE_PRESET;

/// The length of the generated signing keys in bits (what the game and Arma 3 use).
const KEY_BITS: u32 = 1024;

/// What a successful build produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildOutput {
    /// The mod folder (`build/@naves_<world>`), to be loaded with `-mod=`.
    pub mod_dir: PathBuf,
    /// The server mission (`build/missions/dayzOffline.<world>`).
    pub mission_dir: PathBuf,
    /// Things worth knowing that did not stop the build.
    pub warnings: Vec<String>,
    /// What every OpenStreetMap bridge was built from, one line each, in the order of their stretches.
    pub bridges: Vec<String>,
    /// One line on what the smoothing of the road graph did; `None` when the stage is off or there are no roads.
    pub smoothing: Option<String>,
    /// One line on what road planning did; `None` when the stage is off or there are no roads.
    pub planning: Option<String>,
    /// One line on what the lot stage did; `None` when the stage is off, `Some` with its own line ("Lots: none"
    /// included) whenever the stage is on.
    pub lots: Option<String>,
    /// One line on what the hand-made road edits did; `None` when there is nothing to say (no edits, no findings).
    pub edits: Option<String>,
    /// The mods players need, one line each, then a `note:` line for every chosen mod that no model comes from;
    /// empty for a project without mods.
    pub mods: Vec<String>,
    /// One line on whose temperatures a map without `[weather.real]` has, and the command that fetches the real
    /// ones of its place; `None` when the project has the table.
    pub weather: Option<String>,
}

/// A chosen mod that gives the build no models, although a model of the world may be its.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LostMod {
    /// The name of the mod in the project.
    pub name: String,
    /// The Workshop id, when the mod has one.
    pub workshop_id: Option<u64>,
    /// The mod, why it gives no models and where to get it, as one sentence.
    pub text: String,
}

/// Errors from the build.
#[derive(Debug, thiserror::Error)]
pub enum BuildError {
    /// The project file cannot be loaded.
    #[error(transparent)]
    Project(#[from] ProjectError),
    /// The map was not wanted any more ([`naves_core::stop::Stop`]).
    #[error(transparent)]
    Stopped(#[from] naves_core::stop::Stopped),
    /// There is no elevation data to build from.
    #[error("the project has no elevation data: add DEM files to sources.dem in naves.toml")]
    NoDem,
    /// The plant archive the vegetation is read from is not in the DayZ Server install.
    #[error(
        "{} not found; the vegetation is read from the plant archives of the DayZ Server install (set DAYZ_SERVER or \
         Settings, External tools)",
        .0.display()
    )]
    NoPlants(PathBuf),
    /// A DEM file cannot be read.
    #[error(transparent)]
    Dem(#[from] DemError),
    /// The DEM does not cover the area.
    #[error(transparent)]
    Heightmap(#[from] HeightmapError),
    /// The ground cannot be decided.
    #[error(transparent)]
    Surface(#[from] SurfaceError),
    /// The project's copy of the OpenStreetMap data is missing, does not cover the map or cannot be read.
    #[error(transparent)]
    OsmCopy(#[from] naves_core::osmcopy::CopyError),
    /// The road pieces of the game cannot be read.
    #[error(transparent)]
    Catalog(#[from] CatalogReadError),
    /// The building models of the game cannot be read.
    #[error(transparent)]
    Buildings(#[from] crate::building_catalog::BuildingCatalogError),
    /// A model is in no archive, and a chosen mod is missing or gives no models, so it may be that mod's.
    #[error(
        "the model {model} is in no archive of the game or of the chosen mods that can be read; {}",
        mods.iter().map(|m| m.text.as_str()).collect::<Vec<_>>().join("; ")
    )]
    MissingMod {
        /// The path of the model.
        model: String,
        /// The chosen mods that give no models.
        mods: Vec<LostMod>,
    },
    /// A model of the world cannot be given to binarize.
    #[error(transparent)]
    Model(#[from] ModelError),
    /// The project's vegetation tag file is not valid.
    #[error(transparent)]
    Vegetation(#[from] naves_core::vegetation::tags::TagsError),
    /// A tree cover file of the project is missing or cannot be read.
    #[error(transparent)]
    TreeCover(#[from] naves_core::treecover::TreeCoverError),
    /// The roads cannot be placed.
    #[error(transparent)]
    Place(#[from] PlaceError),
    /// The heights of the roads cannot be solved.
    #[error(transparent)]
    Profile(#[from] ProfileError),
    /// The terrain cannot be shaped to the roads.
    #[error(transparent)]
    Conform(#[from] ConformError),
    /// The terrain around the roads cannot be solved as one problem (`[roads] height_solve = "grid"`).
    #[error(transparent)]
    GridSolve(#[from] naves_core::gridsolve::GridSolveError),
    /// The edits cannot be read.
    #[error(transparent)]
    Overrides(#[from] OverridesError),
    /// The hand-made road edits cannot be read.
    #[error("{}: {source}", path.display())]
    Edits {
        /// The edit file.
        path: PathBuf,
        /// The cause.
        source: naves_core::edits::EditsError,
    },
    /// An imagery file cannot be read or merged.
    #[error(transparent)]
    Imagery(#[from] ImageryError),
    /// An external tool is missing or failed.
    #[error(transparent)]
    Tool(#[from] ToolError),
    /// The mission could not be assembled.
    #[error(transparent)]
    Mission(#[from] MissionError),
    /// The editable world could not be written.
    #[error("cannot write the editable world: {0}")]
    World(std::io::Error),
    /// `binarize` could not open road models, so the world would show no roads.
    #[error(
        "binarize could not open {} road model(s) ({}); the roads would not be drawn. See {}",
        models.len(), models.join(", "), log.display()
    )]
    RoadModelsMissing {
        /// The model paths from the log.
        models: Vec<String>,
        /// The binarize log.
        log: PathBuf,
    },
    /// `binarize` made no road network from a world with roads.
    #[error(
        "binarize found no road directions in a world with roads (every \"Road N dirs\" line is 0); see {}",
        log.display()
    )]
    NoRoadNetwork {
        /// The binarize log.
        log: PathBuf,
    },
    /// The private key exists but its public key does not.
    #[error(
        "{} exists but {} does not; restore the public key or delete the private key to create a new pair",
        private.display(), public.display()
    )]
    MissingPublicKey {
        /// The private key.
        private: PathBuf,
        /// The expected public key.
        public: PathBuf,
    },
    /// The world's own archive has the file name of the archive of our plant models.
    #[error(
        "the world {world} needs the archive {LIBRARY_PBO} for the plants of Náves, but a world of that name is \
         {LIBRARY_PBO} itself; give the world another name in naves.toml"
    )]
    WorldNameTaken {
        /// The name of the world.
        world: String,
    },
    /// A `dayzmake-core` operation failed.
    #[error("{what} {}: {source}", path.display())]
    DayzmakeCore {
        /// What was attempted.
        what: &'static str,
        /// The file concerned.
        path: PathBuf,
        /// Why it failed.
        source: std::io::Error,
    },
    /// A texture cannot be completed for the game.
    #[error("{}: {source}", path.display())]
    Paa {
        /// The PAA file.
        path: PathBuf,
        /// What is wrong with it.
        source: PaaError,
    },
    /// A file operation failed.
    #[error("{}: {source}", path.display())]
    Io {
        /// The file or folder concerned.
        path: PathBuf,
        /// The underlying error.
        source: std::io::Error,
    },
    /// The thread count (`--threads` or `NAVES_THREADS`) is invalid.
    #[error("{0}")]
    Threads(String),
    /// The build thread pool could not be started.
    #[error("cannot start the build thread pool: {0}")]
    ThreadPool(#[from] rayon::ThreadPoolBuildError),
}

fn io_err(path: &Path) -> impl FnOnce(std::io::Error) -> BuildError + '_ {
    move |source| BuildError::Io {
        path: path.to_path_buf(),
        source,
    }
}

fn narrow(v: f64) -> f32 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "map sizes are far inside the f32 range"
    )]
    let v = v as f32;
    v
}

fn remove_dir(path: &Path) -> Result<(), BuildError> {
    match std::fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(io_err(path)(e)),
    }
}

/// The average colour (red, green, blue, alpha) of the PNG `name`.
fn average_colour(name: &Path, png: &[u8]) -> Result<[u8; 4], BuildError> {
    let img = image::load_from_memory(png).map_err(|e| BuildError::Io {
        path: name.to_path_buf(),
        source: std::io::Error::other(e),
    })?;
    let rgba = img.to_rgba8();
    let mut sum = [0u64; 4];
    for px in rgba.pixels() {
        for (s, c) in sum.iter_mut().zip(px.0) {
            *s += u64::from(c);
        }
    }
    let n = u64::from(rgba.width()) * u64::from(rgba.height());
    Ok(sum.map(|s| u8::try_from(s.checked_div(n).unwrap_or(0)).unwrap_or(u8::MAX)))
}

fn write_file(path: &Path, bytes: &[u8]) -> Result<(), BuildError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(io_err(parent))?;
    }
    std::fs::write(path, bytes).map_err(io_err(path))
}

/// Whether a file written by [`write_atomic`] is for the owner only (a private key) or readable by all.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Access {
    Private,
    Everyone,
}

/// Makes a file readable by the group and others (mode 0644); a temporary file is created 0600, and a
/// dedicated server often runs as another user than the one who builds the mod.
fn make_readable(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

/// Writes `bytes` to `path` through a temporary file in the same folder, so no reader sees half of it.
/// The file is readable by everyone, except for `Access::Private`: that stays 0600.
fn write_atomic(
    path: &Path,
    access: Access,
    what: &'static str,
    write: impl FnOnce(&mut File) -> std::io::Result<()>,
) -> Result<(), BuildError> {
    let core = |source| BuildError::DayzmakeCore {
        what,
        path: path.to_path_buf(),
        source,
    };
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(core)?;
    if access == Access::Everyone {
        make_readable(temp.path()).map_err(core)?;
    }
    write(temp.as_file_mut()).map_err(core)?;
    temp.as_file_mut().sync_all().map_err(core)?;
    temp.persist(path).map_err(|e| core(e.error))?;
    Ok(())
}

/// The signing key pair `secrets/naves_<world>.{biprivatekey,bikey}`; created if missing.
fn ensure_keys(project_dir: &Path, world: &str) -> Result<(PathBuf, PathBuf), BuildError> {
    let secrets = project_dir.join("secrets");
    std::fs::create_dir_all(&secrets).map_err(io_err(&secrets))?;
    let name = format!("naves_{world}");
    let private = secrets.join(format!("{name}.biprivatekey"));
    let public = secrets.join(format!("{name}.bikey"));
    if !private.is_file() {
        let core = |what, path: &Path| {
            let path = path.to_path_buf();
            move |source| BuildError::DayzmakeCore { what, path, source }
        };
        let key =
            BIPrivateKey::generate(KEY_BITS, name).map_err(core("cannot generate", &private))?;
        let public_key = key
            .to_public_key()
            .map_err(core("cannot derive", &public))?;
        // The public key first: a private key without its public key is an error on the next build.
        write_atomic(&public, Access::Everyone, "cannot write", |f| {
            public_key.write(f)
        })?;
        write_atomic(&private, Access::Private, "cannot write", |f| key.write(f))?;
    }
    if !public.is_file() {
        return Err(BuildError::MissingPublicKey { private, public });
    }
    Ok((private, public))
}

/// Packs `pack_dir` into `pbo` (`config.cpp` becomes `config.bin`, nothing is binarized) and signs it with the
/// private key at `private`; returns the `.bisign` path next to the PBO.
fn pack_and_sign(pack_dir: &Path, pbo: &Path, private: &Path) -> Result<PathBuf, BuildError> {
    let core = |what, path: &Path| {
        let path = path.to_path_buf();
        move |source| BuildError::DayzmakeCore { what, path, source }
    };
    let mut warnings = Warnings::new();
    // our plant models are shipped binarized; the packer says so of each and takes it as it is
    warnings.mute("prebinarized-file");
    let packed = PBO::from_directory(pack_dir, &PackOptions::build(), None, &mut warnings)
        .map_err(core("cannot pack", pack_dir))?;
    for warning in warnings.warnings() {
        tracing::warn!("packing the mod: {warning}");
    }
    write_atomic(pbo, Access::Everyone, "cannot write", |f| packed.write(f))?;
    let key = BIPrivateKey::read(&mut File::open(private).map_err(io_err(private))?)
        .map_err(core("cannot read the key", private))?;
    let sign = key
        .sign(&packed, BISignVersion::V3)
        .map_err(core("cannot sign", pbo))?;
    let sign_path =
        signature_path(pbo, key.name()).map_err(core("cannot name the signature of", pbo))?;
    write_atomic(&sign_path, Access::Everyone, "cannot write", |f| {
        sign.write(f)
    })?;
    Ok(sign_path)
}

/// Paths of one build below `<project>/build/`.
struct Layout {
    project_dir: PathBuf,
    world: String,
    prefix: String,
    staging: PathBuf,
    world_dir: PathBuf,
    mod_dir: PathBuf,
    missions: PathBuf,
    /// The mod and the missions while they are built.
    new_mod: PathBuf,
    new_missions: PathBuf,
    logs: PathBuf,
}

impl Layout {
    fn new(project_dir: &Path, world: &str) -> Layout {
        let build_dir = project_dir.join("build");
        let staging = build_dir.join("staging");
        let rel = Path::new("naves").join("worlds").join(world);
        Layout {
            project_dir: project_dir.to_path_buf(),
            world: world.to_string(),
            prefix: prefix(world),
            world_dir: staging.join("P").join(rel),
            new_mod: staging.join("mod"),
            new_missions: staging.join("missions"),
            staging,
            mod_dir: build_dir.join(format!("@naves_{world}")),
            missions: build_dir.join("missions"),
            logs: build_dir.join("logs"),
        }
    }

    /// Removes the staging folder of an earlier build. Its mod and mission stay until a new build has finished.
    fn clean(&self) -> Result<(), BuildError> {
        remove_dir(&self.staging)?;
        std::fs::create_dir_all(&self.logs).map_err(io_err(&self.logs))
    }

    /// Replaces the mod and the missions of an earlier build with the finished ones from staging.
    fn install(&self) -> Result<(), BuildError> {
        for (new, old) in [
            (&self.new_mod, &self.mod_dir),
            (&self.new_missions, &self.missions),
        ] {
            remove_dir(old)?;
            std::fs::rename(new, old).map_err(io_err(old))?;
        }
        Ok(())
    }
}

fn has_extension(name: &str, extension: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(extension))
}

/// Writes the 8WVR, the config, the tile materials and the converted images below `P:`.
#[expect(
    clippy::too_many_arguments,
    reason = "what the world is made of; the road flag and the other addons are not part of the objects"
)]
fn stage_world(
    layout: &Layout,
    project: &Project,
    heightmap: &Heightmap,
    layers: &LayerSet,
    objects: Vec<WorldObject>,
    road_models: bool,
    extra_addons: &[&str],
    model_addons: &[String],
    names: &[PlaceName],
) -> Result<(), BuildError> {
    let world_dir = &layout.world_dir;
    let editable = EditableWorld {
        land_range_x: project.grid.land_size,
        land_range_y: project.grid.land_size,
        terrain_range_x: heightmap.size,
        terrain_range_y: heightmap.size,
        cell_size: narrow(project.map_size_m() / f64::from(project.grid.land_size)),
        elevation: heightmap.h.clone(),
        material_index: layers.material_index.clone(),
        materials: layers.materials.clone(),
        objects,
    };
    let mut wrp = Vec::new();
    editable.write(&mut wrp).map_err(BuildError::World)?;
    write_file(&world_dir.join(format!("{}.wrp", layout.world)), &wrp)?;
    write_file(
        &world_dir.join("config.cpp"),
        world_config_declaring(
            project,
            heightmap,
            road_models,
            names,
            &layers
                .addons
                .iter()
                .copied()
                .chain(extra_addons.iter().copied())
                .collect::<Vec<_>>(),
            model_addons,
        )
        .as_bytes(),
    )?;

    for (name, bytes) in &layers.files {
        if has_extension(name, "rvmat") {
            write_file(&world_dir.join(name), bytes)?;
        }
    }
    let pngs: Vec<&(String, Vec<u8>)> = layers
        .files
        .iter()
        .filter(|(n, _)| has_extension(n, "png"))
        .collect();
    pngs.par_iter()
        .map(|(name, png)| {
            let kind = if name.contains("/s_") {
                PaaKind::Dxt1
            } else {
                PaaKind::Dxt5
            };
            let target = world_dir.join(name.replace(".png", ".paa"));
            let paa = png_to_paa(Path::new(name), png, kind)?;
            write_file(&target, &paa)
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(())
}

/// The compression of a terrain image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PaaKind {
    /// Satellite images: no alpha.
    Dxt1,
    /// Masks: the four layer colours.
    Dxt5,
}

/// Converts a PNG to a PAA the game can use: DXT mipmaps (LZO where that helps), Livonia's colour tags
/// (`AVGC`, `MAXC`, and `FLAG` on masks).
fn png_to_paa(name: &Path, png: &[u8], kind: PaaKind) -> Result<Vec<u8>, BuildError> {
    let core = |what: &'static str| {
        move |source: std::io::Error| BuildError::DayzmakeCore {
            what,
            path: name.to_path_buf(),
            source,
        }
    };
    let img = image::load_from_memory(png).map_err(|e| BuildError::Io {
        path: name.to_path_buf(),
        source: std::io::Error::other(e),
    })?;
    let format = match kind {
        PaaKind::Dxt1 => PaaFormat::Dxt1,
        PaaKind::Dxt5 => PaaFormat::Dxt5,
    };
    let mut paa = Paa::from_dynamic_image(&img, format).map_err(core("cannot encode"))?;
    paa.lzo_compress().map_err(core("cannot compress"))?;
    let mut bytes = Vec::new();
    paa.write(&mut bytes).map_err(core("cannot write"))?;
    let tags = ColourTags {
        average: average_colour(name, png)?,
        // Livonia's masks carry FLAG 1, its satellite images no FLAG
        flag: (kind == PaaKind::Dxt5).then_some(1),
    };
    with_colour_tags(&bytes, &tags).map_err(|source| BuildError::Paa {
        path: name.to_path_buf(),
        source,
    })
}

/// Packs the binarized world with its config, images and mission script and signs the PBO, and with `library` the
/// archive of our plant models beside it ([`pack_library`]); returns nothing but writes the mod.
fn pack_mod(
    layout: &Layout,
    project: &Project,
    binarized_world: &Path,
    mission_dir: &Path,
    library: bool,
) -> Result<(), BuildError> {
    let pack_dir = layout
        .staging
        .join("pack")
        .join("naves")
        .join("worlds")
        .join(&layout.world);
    copy_tree(&layout.world_dir.join("data"), &pack_dir.join("data"))?;
    // The client reads the environment config from the world's ceFiles folder; it comes from the
    // installed server mission (read at build time, never committed).
    let ce_dir = pack_dir.join("ce");
    std::fs::create_dir_all(&ce_dir).map_err(io_err(&ce_dir))?;
    let env_file = mission_dir.join("cfgenvironment.xml");
    std::fs::copy(&env_file, ce_dir.join("cfgenvironment.xml")).map_err(io_err(&env_file))?;
    copy_tree(&mission_dir.join("env"), &ce_dir.join("env"))?;
    std::fs::copy(
        layout.world_dir.join("config.cpp"),
        pack_dir.join("config.cpp"),
    )
    .map_err(io_err(&pack_dir))?;
    std::fs::copy(
        binarized_world,
        pack_dir.join(format!("{}.wrp", layout.world)),
    )
    .map_err(io_err(&pack_dir))?;
    write_file(&pack_dir.join("$PBOPREFIX$"), layout.prefix.as_bytes())?;
    // The map's own climate: the game reads the weather and the temperatures of a world from the mission's
    // WorldData, which `config.cpp` does not fill in for a world of our own (see `crate::scripts`).
    let script = pack_dir.join(MISSION_SCRIPT_DIR).join(MISSION_SCRIPT_FILE);
    write_file(&script, mission_script(project).as_bytes())?;
    // A navmesh made with DayZDiag (see the manual) goes where the config's navmeshName points.
    let navmesh = layout
        .project_dir
        .join("navmesh")
        .join(format!("{}.nm", layout.world));
    if navmesh.is_file() {
        let target = pack_dir
            .join("navmesh")
            .join(format!("{}.nm", layout.world));
        if let Some(dir) = target.parent() {
            std::fs::create_dir_all(dir).map_err(io_err(dir))?;
        }
        std::fs::copy(&navmesh, &target).map_err(io_err(&navmesh))?;
    }

    let (private, public) = ensure_keys(&layout.project_dir, &layout.world)?;
    let addons = layout.new_mod.join("addons");
    let keys = layout.new_mod.join("keys");
    for dir in [&addons, &keys] {
        std::fs::create_dir_all(dir).map_err(io_err(dir))?;
    }
    let pbo = addons.join(format!("naves_{}.pbo", layout.world));
    pack_and_sign(&pack_dir, &pbo, &private)?;
    if library {
        pack_library(layout, &addons, &private)?;
    }
    let bikey = keys.join(format!("naves_{}.bikey", layout.world));
    std::fs::copy(&public, &bikey).map_err(io_err(&bikey))?;
    // a public key made by an earlier version may be 0600; the copy must be readable by the server's user
    make_readable(&bikey).map_err(io_err(&bikey))?;
    Ok(())
}

/// Packs our plant models as an archive of their own into `addons` and signs it with the key of the world at `private`.
/// The files are those of the program, not those that `binarize` had on its drive.
fn pack_library(layout: &Layout, addons: &Path, private: &Path) -> Result<(), BuildError> {
    let pack_dir = layout.staging.join("pack").join("naves").join("plants");
    write_library(&pack_dir).map_err(io_err(&pack_dir))?;
    write_file(&pack_dir.join("$PBOPREFIX$"), LIBRARY_PREFIX.as_bytes())?;
    pack_and_sign(&pack_dir, &addons.join(LIBRARY_PBO), private)?;
    Ok(())
}

/// The notice that opens `ATTRIBUTION.txt` when a used source does not allow commercial use; `what` names the data.
fn non_commercial_notice(what: &str) -> String {
    format!(
        "NON-COMMERCIAL USE ONLY\n\
         The {what} of this map come from sources that do not allow commercial use (marked below).\n\
         Do not use this map commercially without a licence from those sources.\n"
    )
}

/// A licence as the credits name it: CC BY 4.0 with the link to its text, which it asks for.
fn linked_licence(licence: &str) -> Cow<'_, str> {
    // (written with hyphens or in another case it is the same licence)
    if licence.replace('-', " ").eq_ignore_ascii_case("CC BY 4.0") {
        Cow::Owned(format!(
            "{licence} (https://creativecommons.org/licenses/by/4.0/)"
        ))
    } else {
        Cow::Borrowed(licence)
    }
}

/// Appends a block `<heading>: <credit>` with its licence for every distinct entry of `(credit, licence,
/// non-commercial)`: five scenes of one year are one block.
fn credit_blocks<'a>(
    text: &mut String,
    heading: &str,
    entries: impl Iterator<Item = (&'a str, Cow<'a, str>, bool)>,
) {
    let mut seen = Vec::new();
    for entry in entries {
        if seen.contains(&entry) {
            continue;
        }
        let (attribution, licence, non_commercial) = &entry;
        let mark = if *non_commercial {
            " (non-commercial)"
        } else {
            ""
        };
        for part in [
            "\n",
            heading,
            ": ",
            attribution,
            "\nLicence: ",
            licence,
            mark,
            "\n",
        ] {
            text.push_str(part);
        }
        seen.push(entry);
    }
}

/// Added under the notice when a used licence is share-alike.
const SHARE_ALIKE_LINE: &str =
    "Images derived from a share-alike source stay under that licence (marked below).\n";

/// Whether the licence text contains the word `token` (case does not matter).
fn licence_has(licence: &str, token: &str) -> bool {
    licence
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| word.eq_ignore_ascii_case(token))
}

/// The text of `ATTRIBUTION.txt`: only the sources this build used. `weather` is the real weather of the map,
/// `None` for a map without one.
fn attribution(
    land_cover: bool,
    osm: bool,
    osm_dates: Option<&(String, String)>,
    imagery: &[ImageryFile],
    tree_cover: &[TreeCoverFile],
    weather: Option<&RealWeather>,
) -> String {
    use std::fmt::Write as _;
    let mut text = String::new();
    let images = imagery.iter().any(|f| f.non_commercial);
    let what = match (images, tree_cover.iter().any(|f| f.non_commercial)) {
        (true, true) => Some("satellite images and tree cover data"),
        (true, false) => Some("satellite images"),
        (false, true) => Some("tree cover data"),
        (false, false) => None,
    };
    if let Some(what) = what {
        text.push_str(&non_commercial_notice(what));
        if images && imagery.iter().any(|f| licence_has(&f.licence, "SA")) {
            text.push_str(SHARE_ALIKE_LINE);
        }
        text.push('\n');
    }
    text.push_str(
        "This map was made with Náves from the following data. Keep this attribution with the map.\n\n\
         Elevation: Copernicus DEM GLO-30\n\
         (c) DLR e.V. 2010-2014 and (c) Airbus Defence and Space GmbH 2014-2018 provided under COPERNICUS by the\n\
         European Union and ESA; all rights reserved\n",
    );
    if land_cover {
        text.push_str("\nLand cover: ESA WorldCover, ");
        text.push_str(&linked_licence("CC BY 4.0"));
        text.push_str(
            "\n\
             © ESA WorldCover project 2021 / Contains modified Copernicus Sentinel data (2021) processed by ESA\n\
             WorldCover consortium\n",
        );
    }
    if osm {
        let when = match osm_dates {
            Some((from, to)) if from == to => format!(" (data of {from})"),
            Some((from, to)) => format!(" (data of {from} to {to})"),
            None => String::new(),
        };
        text.push_str("\nMap data: © OpenStreetMap contributors, ODbL 1.0, https://www.openstreetmap.org/copyright");
        text.push_str(&when);
        text.push('\n');
        text.push_str(
            "This map contains OSM-derived data. The Open Database Licence requires that the derived database is\n\
             shared alike.\n",
        );
    }
    credit_blocks(
        &mut text,
        "Satellite images",
        imagery.iter().map(|f| {
            (
                f.attribution.as_str(),
                Cow::Borrowed(f.licence.as_str()),
                f.non_commercial,
            )
        }),
    );
    credit_blocks(
        &mut text,
        "Tree cover",
        tree_cover.iter().map(|f| {
            (
                f.attribution.as_str(),
                linked_licence(&f.licence),
                f.non_commercial,
            )
        }),
    );
    if let Some(real) = weather {
        if real.source == WEATHER_SOURCE {
            // the table of the fetch: the credits its licence asks for
            // writing to a String cannot fail
            let _ = write!(
                text,
                "\nWeather data by Open-Meteo.com (https://open-meteo.com/), CC BY 4.0\n\
                 Generated using Copernicus Climate Change Service information {}\n",
                real.fetched_year,
            );
        } else {
            // a table from anywhere else: one line, naming the source as the project does
            // writing to a String cannot fail
            let _ = write!(text, "\nWeather data: {}\n", real.source);
        }
    }
    text
}

/// `mod.cpp`: the name and the overview that the launcher shows.
fn mod_cpp(project: &Project, imagery: &[ImageryFile], tree_cover: &[TreeCoverFile]) -> String {
    let name: String = project
        .name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let non_commercial =
        imagery.iter().any(|f| f.non_commercial) || tree_cover.iter().any(|f| f.non_commercial);
    let restriction = if non_commercial {
        " Non-commercial use only: see ATTRIBUTION.txt."
    } else {
        ""
    };
    format!(
        "name = \"{}\";\noverview = \"Made with Náves.{restriction}\";\n",
        name.replace('"', "\"\"")
    )
}

/// Writes the credits of the map: `ATTRIBUTION.txt` into the mod and into the mission, and `mod.cpp` for the
/// launcher.
fn write_credits(
    layout: &Layout,
    project: &Project,
    generated: &Generated,
    imagery: &[ImageryFile],
    mission_dir: &Path,
) -> Result<(), BuildError> {
    let osm_dates = generated.osm.as_ref().and_then(OsmSummary::dates);
    let weather = project
        .weather
        .as_ref()
        .and_then(|settings| settings.real.as_ref());
    let credits = attribution(
        generated.used_land_cover,
        generated.used_osm,
        osm_dates.as_ref(),
        imagery,
        &generated.used_tree_cover,
        weather,
    );
    write_file(&layout.new_mod.join("ATTRIBUTION.txt"), credits.as_bytes())?;
    // server owners install the mission separately from the mod
    write_file(&mission_dir.join("ATTRIBUTION.txt"), credits.as_bytes())?;
    write_file(
        &layout.new_mod.join("mod.cpp"),
        mod_cpp(project, imagery, &generated.used_tree_cover).as_bytes(),
    )
}

/// Imagery coverage of the map below this gets no warning.
const IMAGERY_UNCOVERED_WARN_SHARE: f64 = 0.01;

/// The warning that `what` comes from sources (their credits) that do not allow commercial use, if there are any.
fn non_commercial_warning<'a>(
    what: &str,
    credits: impl Iterator<Item = &'a str>,
) -> Option<String> {
    let credits: Vec<&str> = credits.collect();
    (!credits.is_empty()).then(|| {
        format!(
            "the {what} use non-commercial sources ({}): the map may only be used non-commercially, \
             see ATTRIBUTION.txt",
            credits.join("; ")
        )
    })
}

/// A navigation mesh made before the build placed its objects (and shaped the terrain for the roads) is out of date.
fn navmesh_warning(layout: &Layout, generated: &Generated) -> Option<String> {
    let navmesh = layout
        .project_dir
        .join("navmesh")
        .join(format!("{}.nm", layout.world));
    let objects = !generated.objects.is_empty()
        || !generated.forestry.objects.is_empty()
        || !generated.rocks.objects.is_empty()
        || !generated.crosses.objects.is_empty();
    (objects && navmesh.is_file()).then(|| {
        "the world has objects the navigation mesh of the project may not know (roads and their earthworks, \
         bridges, placed models, poles, forest objects, rocks): run `naves navmesh <project>` and then `naves build` again"
            .to_string()
    })
}

/// The plant models of the world and the addons of the game it has to require for them.
fn plants_of(generated: &Generated) -> (BTreeSet<String>, Vec<&'static str>) {
    let plants: BTreeSet<String> = generated
        .vegetation
        .iter()
        .map(|o| o.model.clone())
        .collect();
    let addons = plant_archives_of(plants.iter().map(String::as_str))
        .iter()
        .map(|a| a.addon)
        .collect();
    (plants, addons)
}

/// The addon of the game's wooden poles and wires.
const POWER_ADDON: &str = "DZ_Structures_Bliss_Industrial";

/// The addon of the game's tower.
const TOWER_ADDON: &str = "DZ_Structures_Industrial";

/// Whether `object` is a pole of the power line stage with its own model (one the user put in its place is an object
/// like any other).
fn is_pole(object: &PlacedObject) -> bool {
    object
        .id
        .as_ref()
        .is_some_and(|id| id.preset == POWER_PRESET)
        && pole_model(&object.model).is_some()
}

/// Whether `object` is a tower, of the power line stage or one the user put somewhere.
fn is_tower(object: &PlacedObject) -> bool {
    pole_model(&object.model).is_some_and(|m| m.path == HV_TOWER.path)
}

/// The addon of the archive with the grey road pieces.
const SAKHAL_ADDON: &str = "DZ_Structures_Sakhal";

/// The folders of the road pieces: those of the road archive and the grey ones of the Sakhal archive.
const ROAD_PARTS: [&str; 2] = [PARTS_PREFIX, SAKHAL_PARTS_PREFIX];

/// The preset of the objects of the rail stage.
pub(crate) const RAIL_PRESET: &str = "rail";

/// Whether `preset` is one of the water stage: `water` for the planes and the first row of a river's pieces,
/// `water-1` and on for the rows beside it, `water-stones` for the stones.
pub(crate) fn is_water_preset(preset: &str) -> bool {
    preset
        .strip_prefix("water")
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
}

/// Whether `preset` generates the pieces of a line, the ones [`crate::generate::Generated::pieces`] checks: road,
/// track and water.
#[must_use]
pub fn is_piece_preset(preset: &str) -> bool {
    is_road_preset(preset) || preset == RAIL_PRESET || is_water_preset(preset)
}

/// Whether `preset` is one of the road objects: `road`, and `road-1` and on for the other rows of a panel grid.
#[must_use]
pub fn is_road_preset(preset: &str) -> bool {
    preset.strip_prefix("road").is_some_and(|rest| {
        rest.is_empty()
            || rest
                .strip_prefix('-')
                .is_some_and(|row| row.parse::<u32>().is_ok())
    })
}

/// Whether `preset` is one whose objects stand on the height of their author's zero and may lean with the ground,
/// whatever model they have: the plants, the forest objects and the rocks. They are never made upright, and the build
/// adds the bounding centre of every one.
#[must_use]
pub fn leans(preset: Option<&str>) -> bool {
    preset.is_some_and(|p| {
        p == TREE_PRESET || p == FOREST_PRESET || p == ROCK_PRESET || p == CROSS_PRESET
    })
}

/// Whether the build positions a `model` it generated with `preset` ([`None`]: the user placed it) itself, so that its
/// position, the one of its bounding centre, stays: a road part, a junction, a bridge or a panel of the road catalogue,
/// however it got there, and a pole, tower, culvert pipe, rail part or piece of water that the build generated at its
/// own height. The places and heights of the rail and water stages are those of the
/// models' bounding centres, as their catalogue has the models. The same model that the user placed, or put in the
/// place of a road object, is positioned like any other: track is a rigid model in the game and is not draped. The
/// plants, the forest objects and the rocks never have an origin of their own, whatever model they have (see [`leans`]):
/// the build adds the bounding centre of every one.
#[must_use]
pub fn has_own_origin(catalog: Option<&PieceCatalog>, preset: Option<&str>, model: &str) -> bool {
    if leans(preset) {
        return false;
    }
    let key = model_key(model);
    // `classify` looks at the file name only, and a mod may use any
    let stage_part = in_road_catalog_folder(&key)
        && ((preset == Some(RAIL_PRESET) && rail::classify(&key).is_some())
            || (preset.is_some_and(is_water_preset) && water::classify(&key).is_some()));
    stage_part
        || (preset == Some(POWER_PRESET) && pole_model(&key).is_some())
        || catalog.is_some_and(|catalog| {
            catalog.is_road_part(&key)
                || catalog.bridges().iter().any(|b| b.model == key)
                || (preset == Some(PIPE_PRESET)
                    && catalog.pipe().is_some_and(|pipe| pipe.model == key))
        })
}

/// The preset that generated `object`.
pub(crate) fn preset_of(object: &PlacedObject) -> Option<&str> {
    object.id.as_ref().map(|id| id.preset.as_str())
}

/// The bounding centre of `model`, read from its file on the `P:` drive; [`None`] when it is the author's zero.
fn model_centre(drive: &Path, model: &str) -> Result<Option<[f32; 3]>, BuildError> {
    let file = model_file(drive, model).ok_or_else(|| ModelError::NotFound {
        model: model.to_string(),
    })?;
    let bytes = std::fs::read(&file).map_err(io_err(&file))?;
    let centre = bounding_centre(&bytes).map_err(|why| ModelError::Unreadable {
        model: model.to_string(),
        why,
    })?;
    Ok(centre.iter().any(|c| c.abs() > 0.0).then_some(centre))
}

/// The centres of the models of `plants` (see [`model_centre`]), one per model and not one per plant: a world has a
/// million plants of a few hundred models.
fn plant_centres(
    drive: &Path,
    plants: &BTreeSet<String>,
) -> Result<BTreeMap<String, Option<[f32; 3]>>, BuildError> {
    plants
        .iter()
        .map(|model| Ok((model.clone(), model_centre(drive, model)?)))
        .collect()
}

/// The road catalogue, where an object lies in its folders, and the bounding centre of every object's model.
type Centres = (Option<PieceCatalog>, Vec<Option<[f32; 3]>>);

/// For every object of `objects`, in their order, the bounding centre of its model that the build has to add,
/// turned and scaled like the model, because the world file positions that centre: read from the files on the `P:`
/// drive, and [`None`] for an object with an origin rule of its own (see [`has_own_origin`]) and for a model whose
/// centre is its author's zero. The catalogue read for that comes with them.
fn centres_of(
    drive: &Path,
    tools: &Tools,
    objects: &[PlacedObject],
) -> Result<Centres, BuildError> {
    let catalog = if objects
        .iter()
        .any(|o| in_road_catalog_folder(&model_key(&o.model)))
    {
        Some(road_catalog(tools, &tools.cache_dir)?)
    } else {
        None
    };
    let mut read: BTreeMap<&str, Option<[f32; 3]>> = BTreeMap::new();
    let mut centres = Vec::with_capacity(objects.len());
    for object in objects {
        if has_own_origin(catalog.as_ref(), preset_of(object), &object.model) {
            centres.push(None);
            continue;
        }
        let model = object.model.as_str();
        if let Some(centre) = read.get(model) {
            centres.push(*centre);
            continue;
        }
        let centre = model_centre(drive, model)?;
        read.insert(model, centre);
        centres.push(centre);
    }
    Ok((catalog, centres))
}

/// What the world is made of, for the addons it requires and the models binarize needs.
struct WorldParts {
    /// The world has a road network, which binarize's log has to show. The plants are no road objects, nor are the
    /// poles, the rails, the water and its pipes, nor the models the user placed, except road pieces.
    has_roads: bool,
    /// The world uses models of the road archive, which it has to require.
    road_models: bool,
    /// The models of the build's own objects and of the wires.
    models: BTreeSet<String>,
    plants: BTreeSet<String>,
    /// An object of any kind has a model of our plant library.
    library: bool,
    /// The addons the world requires for plants, poles and wires, and for grey road pieces.
    addons: Vec<&'static str>,
}

/// Whether an object of the world, planted, placed or put in the place of another, has a model of our plant library.
fn uses_library(generated: &Generated) -> bool {
    world_models(generated).any(|model| library_model(model).is_some())
}

/// Fails when the world needs the archive of our plant models and its own archive has the same name.
fn check_world_name(world: &str, generated: &Generated) -> Result<(), BuildError> {
    if format!("naves_{world}.pbo").eq_ignore_ascii_case(LIBRARY_PBO) && uses_library(generated) {
        return Err(BuildError::WorldNameTaken {
            world: world.to_string(),
        });
    }
    Ok(())
}

fn world_parts(generated: &Generated) -> WorldParts {
    let (plants, mut addons) = plants_of(generated);
    let library = uses_library(generated);
    if library {
        addons.push(LIBRARY_ADDON);
    }
    if !generated.wires.is_empty() || generated.objects.iter().any(is_pole) {
        addons.push(POWER_ADDON);
    }
    // with the stage off, a tower placed by hand is an object like any other
    if generated.power_report.is_some() && generated.objects.iter().any(is_tower) {
        addons.push(TOWER_ADDON);
    }
    // the road addon does not have the grey pieces, and those of the small streets are in no edit file
    // (`Chosen::general_archives` names the archives of the models that are)
    let is_grey = |o: &PlacedObject| model_key(&o.model).starts_with(SAKHAL_PARTS_PREFIX);
    if generated.objects.iter().any(is_grey) {
        addons.push(SAKHAL_ADDON);
    }
    // by the preset, not the model: a pole the user replaced is still of the power line stage
    let is_road_piece = |model: &str| {
        let key = model_key(model);
        ROAD_PARTS.iter().any(|folder| key.starts_with(folder))
    };
    let has_roads = generated.objects.iter().any(|o| {
        o.id.as_ref().is_some_and(|id| {
            // a building is no road object, and neither are the poles, the rails, the water and the pipes it goes through
            id.preset != POWER_PRESET
                && id.preset != PIPE_PRESET
                && id.preset != RAIL_PRESET
                && id.preset != BUILDING_PRESET
                && !is_water_preset(&id.preset)
        }) || is_road_piece(&o.model)
    });
    let models: BTreeSet<String> = generated
        .objects
        .iter()
        .map(|o| o.model.clone())
        .chain(generated.forestry.objects.iter().map(|o| o.model.clone()))
        .chain(generated.rocks.objects.iter().map(|o| o.model.clone()))
        .chain(generated.crosses.objects.iter().map(|o| o.model.clone()))
        .chain(generated.wires.iter().map(|w| w.model.to_string()))
        .collect();
    WorldParts {
        has_roads,
        road_models: has_roads
            || models
                .iter()
                .any(|m| model_key(m).starts_with(ROADS_FOLDER)),
        models,
        plants,
        library,
        addons,
    }
}

/// The objects of the world file, numbered from 1: the build's `objects` with their `heights` (of their author's
/// zero, and of their position for the models with an origin rule of their own) in the order of their
/// ids, then the forest objects, the rocks and the plants of the vegetation stage in theirs, moved to the centres of their
/// models (`plant_centres`), then the wires with their own transforms. The plants are consumed, so that their model
/// names are not held twice while the world is written.
fn world_objects(
    (objects, forestry, rocks, crosses): (&[PlacedObject], &Leaning, &Leaning, &Leaning),
    heights: &[f32],
    (pitches, rolls): (&[f64], &[f64]),
    (catalog, centres): (Option<&PieceCatalog>, &[Option<[f32; 3]>]),
    (trees, tree_heights, tilts): (Vec<PlacedObject>, Vec<f32>, Vec<Tilt>),
    plant_centres: &BTreeMap<String, Option<[f32; 3]>>,
    wires: &[WirePiece],
) -> Vec<WorldObject> {
    let roads = objects
        .iter()
        .zip(heights)
        .zip(pitches.iter().zip(rolls))
        .zip(centres)
        .map(|(((object, height), (&pitch_rad, &roll_rad)), centre)| {
            // most objects are not tilted: the search in the catalogue would say the same for them
            let orientation = if pitch_rad.abs() > 0.0 || roll_rad.abs() > 0.0 {
                orientation_of(
                    preset_of(object),
                    &object.model,
                    catalog,
                    pitch_rad,
                    roll_rad,
                )
            } else {
                Orientation::Upright
            };
            let transform = object_transform(object, *height, orientation, *centre);
            (object.model.clone(), transform)
        });
    let standing = |object: &PlacedObject, zero: f32, tilt: Tilt| {
        let centre = plant_centres.get(&object.model).copied().flatten();
        object_transform(object, zero, Orientation::Leaning(tilt), centre)
    };
    let forest = [forestry, rocks, crosses].into_iter().flat_map(|leaning| {
        (leaning.objects.iter())
            .zip(&leaning.zeros_m)
            .zip(&leaning.tilts)
            .map(|((object, &zero), &tilt)| (object.model.clone(), standing(object, zero, tilt)))
    });
    let plants = trees
        .into_iter()
        .zip(tree_heights)
        .zip(tilts)
        .map(|((object, height), tilt)| {
            let transform = standing(&object, height, tilt);
            (object.model, transform)
        });
    roads
        .chain(forest)
        .chain(plants)
        .chain(wires.iter().map(|w| (w.model.to_string(), w.transform)))
        .enumerate()
        .map(|(index, (model, transform))| WorldObject {
            transform,
            id: i32::try_from(index + 1).unwrap_or(i32::MAX),
            model,
        })
        .collect()
}

/// How many violations go into the warnings, one line each; the rest is in the report.
const MAX_VIOLATION_LINES: usize = 50;

/// The violations as warnings, one line each, and a last line for what does not fit.
fn violation_warnings(generated: &Generated) -> Vec<String> {
    let mut lines: Vec<String> = generated
        .violations
        .iter()
        .take(MAX_VIOLATION_LINES)
        .map(|v| {
            format!(
                "{}: {} (at {:.0}, {:.0})",
                v.rule.id(),
                v.message,
                v.at.0,
                v.at.1
            )
        })
        .collect();
    let more = generated
        .violations
        .len()
        .saturating_sub(MAX_VIOLATION_LINES);
    if more > 0 {
        lines.push(format!("... and {more} more, see build/report.json"));
    }
    lines
}

/// `ground` of `build/report.json`: the climate, and `ground_class_merged` — one entry per ground class that a tile
/// had no slot for, with the share of the map's mask pixels that a tile draws with another class's slot instead
/// (design 5.2). `pixels` is how many mask pixels the map writes.
fn ground_json(
    climate: naves_core::climate::Climate,
    merged: &BTreeMap<SurfaceClass, u64>,
    pixels: u64,
    edit_merged: usize,
) -> serde_json::Value {
    // a map of any size has pixels, and a merged class has at least one of them
    #[expect(
        clippy::cast_precision_loss,
        reason = "pixel counts are far below 2^52"
    )]
    let share = |count: u64| count as f64 / pixels.max(1) as f64;
    let entries: Vec<serde_json::Value> = merged
        .iter()
        .map(|(class, count)| {
            serde_json::json!({
                "rule": "ground_class_merged",
                "class": class.id(),
                "share": share(*count),
            })
        })
        .collect();
    serde_json::json!({
        "climate": climate.id(),
        "merged": entries,
        // tiles where a class that ground edits painted had no slot (the `ground_edit_merged` warning)
        "ground_edit_merged": edit_merged,
    })
}

/// What a bridge is built from, for `build/report.json`.
fn bridge_kind_json(kind: &BridgeKind) -> serde_json::Value {
    match kind {
        BridgeKind::Fill => serde_json::json!({ "type": "fill" }),
        BridgeKind::Embankment => serde_json::json!({ "type": "embankment" }),
        BridgeKind::Culvert { crossings, pipe } => serde_json::json!({
            "type": "culvert",
            "pipe": pipe.model,
            "crossings": crossings
                .iter()
                .map(|c| serde_json::json!({
                    "water": c.kind.name(),
                    "at": [c.at.0, c.at.1],
                    "heading": [c.heading.0, c.heading.1],
                    "ground": c.ground,
                    "height": c.height,
                    "scale": c.scale,
                    "bottom": c.bottom,
                    "pipes": c.count,
                }))
                .collect::<Vec<_>>(),
        }),
        BridgeKind::Panels {
            count,
            abreast,
            scale,
        } => serde_json::json!({
            "type": "panels",
            "count": count,
            "abreast": abreast,
            "scale": scale,
        }),
        BridgeKind::Model { model, count } => {
            serde_json::json!({ "type": "model", "model": model, "count": count })
        }
        BridgeKind::Curve { model, count } => {
            serde_json::json!({ "type": "curve", "model": model, "count": count })
        }
    }
}

/// `roads.planning` of `build/report.json`: what road planning did to the road graph, or that it is off.
#[must_use]
pub fn planning_json(reroute: Option<&RerouteReport>) -> serde_json::Value {
    let Some(r) = reroute else {
        return serde_json::json!({ "enabled": false });
    };
    let zones: Vec<serde_json::Value> = r
        .zones
        .iter()
        .map(|z| {
            let (outcome, reason) = match &z.outcome {
                ZoneOutcome::Planned => ("planned", None),
                ZoneOutcome::Kept { reason, .. } => ("kept", Some(reason.id())),
            };
            // the kept reason's detail: what exactly stopped it (`anchors_close`, `route_of <zone>`, ...)
            let detail = match &z.outcome {
                ZoneOutcome::Planned => None,
                ZoneOutcome::Kept { detail, .. } => Some(detail.as_str()),
            };
            serde_json::json!({
                "id": z.id,
                "at": [z.at.0, z.at.1],
                "stretches": z.stretches,
                "legs": z.legs,
                "anchors": [z.anchors.0.id(), z.anchors.1.id()],
                "junction": z.junction,
                "partner": z.partner,
                "outcome": outcome,
                "reason": reason,
                "detail": detail,
                "candidate": z.candidate.map(Candidate::id),
                "radius_before_m": z.radius_before_m,
                "radius_wanted_m": z.radius_wanted_m,
                "radius_after_m": z.radius_after_m,
                "length_before_m": z.length_before_m,
                "length_after_m": z.length_after_m,
                "max_stray_m": z.max_stray_m,
                "drawn_grade": z.drawn_grade,
                "drawn_grade_window": z.drawn_grade_window,
                "planned_grade": z.planned_grade,
                "grade_limit": z.grade_limit,
                "relax_steps": z.relax_steps,
                "climb_m": z.climb_m,
                "earthwork_m2": z.earthwork_m2,
                "cut_max_m": z.cut_max_m,
                "fill_max_m": z.fill_max_m,
                "states": z.states,
                "weight": z.weight,
                "budget_exhausted": z.budget_exhausted,
                "original_feasible": z.original_feasible,
            })
        })
        .collect();
    let skipped: Vec<serde_json::Value> = r
        .skipped
        .iter()
        .map(|(subject, reason)| serde_json::json!({ "subject": subject, "reason": reason }))
        .collect();
    let kept: Vec<serde_json::Value> = r
        .kept_zones
        .iter()
        .map(|(zone, reason)| serde_json::json!({ "zone": zone, "reason": reason }))
        .collect();
    serde_json::json!({
        "enabled": true,
        "zones": zones,
        "skipped": skipped,
        "kept": kept,
        "tight_before_m": r.tight_before_m,
        "tight_after_m": r.tight_after_m,
        "max_stray_m": r.max_stray_m,
        "steeper_than_drawn": r.steeper_than_drawn,
        "reverted": r.reverted,
        "states": r.states,
    })
}

/// `roads.smoothing` of `build/report.json`: what the smoothing of the road graph did, or that it is off.
fn smoothing_json(smooth: Option<&SmoothReport>) -> serde_json::Value {
    let Some(s) = smooth else {
        return serde_json::json!({ "enabled": false });
    };
    let zones: Vec<serde_json::Value> = s
        .zones
        .iter()
        .map(|z| {
            serde_json::json!({
                "at": [z.at.0, z.at.1],
                "stretches": z.stretches,
                "radius_before_m": z.radius_before_m,
                "radius_after_m": z.radius_after_m,
                "radius_wanted_m": z.radius_wanted_m,
                "max_outward_m": z.max_outward_m,
                "max_inward_m": z.max_inward_m,
                "reached": z.reached,
                "plate_candidate": z.plate_candidate,
                "blocked_by_water": z.blocked_by_water,
            })
        })
        .collect();
    let kept: Vec<serde_json::Value> = s
        .kept
        .iter()
        .map(|(stretch, reason)| serde_json::json!({ "stretch": stretch, "reason": reason }))
        .collect();
    let widen_failed: Vec<serde_json::Value> = s
        .widen_failed
        .iter()
        .map(|(stretch, reason)| serde_json::json!({ "stretch": stretch, "reason": reason }))
        .collect();
    serde_json::json!({
        "enabled": true,
        "chains": s.chains,
        "max_move_m": s.max_move_m,
        "max_outward_m": s.max_outward_m,
        "tight_before_m": s.tight_before_m,
        "tight_after_m": s.tight_after_m,
        "skipped_short": s.skipped_short,
        "points_before": s.points_before,
        "points_fitted": s.points_fitted,
        "points_after": s.points_after,
        "kept": kept,
        "widen_failed": widen_failed,
        "zones": zones,
    })
}

/// The counts of the hand-made road edits: `(applied, broken, changed, outside)`. `changed` is the edits whose OSM
/// original changed or is gone.
fn edit_counts(generated: &Generated) -> (usize, usize, usize, usize) {
    let (mut broken, mut changed) = (0, 0);
    for (issue, _) in &generated.edits.issues {
        match issue {
            EditIssue::Broken { .. } => broken += 1,
            EditIssue::OriginalChanged { .. } | EditIssue::OriginalGone { .. } => changed += 1,
        }
    }
    (
        generated.edits.applied,
        broken,
        changed,
        generated.edits_outside.len(),
    )
}

/// The counts of the terrain edits: `(applied, broken, outside)`.
fn terrain_counts(generated: &Generated) -> (usize, usize, usize) {
    let (mut broken, mut outside) = (0, 0);
    for (issue, _) in &generated.terrain.issues {
        match issue {
            TerrainIssue::Detached { .. } => broken += 1,
            TerrainIssue::Outside { .. } => outside += 1,
        }
    }
    (generated.terrain.applied, broken, outside)
}

/// The counts of the ground edits: `(applied, off the map, cannot be placed)`.
fn ground_counts(generated: &Generated) -> (usize, usize, usize) {
    let ground = &generated.ground;
    (
        ground.applied,
        ground.off_map.len(),
        ground.unprojected.len(),
    )
}

/// `edits` of `build/report.json`: what the hand-made edits did. The counts after the terrain ones are the ground
/// edits of `edits/ground.toml`: the strokes and areas that changed a cell, the ones that cover no cell of this map
/// (kept in the file) and the ones a position of which cannot be projected. The last five are the models, object
/// edits and bridges of `edits/objects.toml`: the placed models that are in the world file, the bridges a model
/// replaced, the object edits the build applied to a generated object, and the entries that lie outside the map or
/// found no bridge (kept in the file, not built).
fn edits_json(generated: &Generated) -> serde_json::Value {
    let (applied, broken, changed, outside) = edit_counts(generated);
    let (terrain_applied, terrain_broken, terrain_outside) = terrain_counts(generated);
    let (ground_applied, ground_off_map, ground_unprojected) = ground_counts(generated);
    let objects = &generated.objects_report;
    serde_json::json!({
        "applied": applied,
        "broken": broken,
        "changed": changed,
        "outside": outside,
        "terrain_applied": terrain_applied,
        "terrain_broken": terrain_broken,
        "terrain_outside": terrain_outside,
        "ground_applied": ground_applied,
        "ground_off_map": ground_off_map,
        "ground_unprojected": ground_unprojected,
        "models_placed": objects.placed,
        "bridges_replaced": objects.replaced_bridges,
        "objects_edited": objects.edited,
        "objects_broken": objects.broken.len(),
        "objects_outside": objects.outside.len(),
    })
}

/// The one line the build prints about the hand-made road edits; `None` when all counts are zero.
fn edits_summary(generated: &Generated) -> Option<String> {
    let (applied, broken, changed, outside) = edit_counts(generated);
    let (t_applied, t_broken, t_outside) = terrain_counts(generated);
    let (g_applied, g_off_map, g_unprojected) = ground_counts(generated);
    let objects = &generated.objects_report;
    let (o_placed, o_replaced) = (objects.placed, objects.replaced_bridges);
    let (o_edited, o_broken) = (objects.edited, objects.broken.len());
    let o_outside = objects.outside.len();
    (applied + broken + changed + outside + t_applied + t_broken + t_outside + o_placed + o_replaced
        + o_edited
        + o_broken
        + o_outside
        + g_applied
        + g_off_map
        + g_unprojected
        > 0)
        .then(|| {
            let terrain = if t_applied + t_broken + t_outside > 0 {
                format!("; {t_applied} terrain edits applied, {t_broken} broken, {t_outside} outside the map")
            } else {
                String::new()
            };
            let ground = if g_applied + g_off_map + g_unprojected > 0 {
                format!(
                    "; {g_applied} ground edits applied, {g_off_map} off the map, {g_unprojected} not placeable"
                )
            } else {
                String::new()
            };
            let objects = if o_placed + o_replaced + o_edited + o_broken + o_outside > 0 {
                format!(
                    "; {o_placed} models placed, {o_replaced} bridges replaced, {o_edited} object edits applied, {o_broken} broken, {o_outside} outside the map"
                )
            } else {
                String::new()
            };
            format!(
                "Edits: {applied} applied, {broken} broken, {changed} changed since the edit, {outside} outside the map{terrain}{ground}{objects}"
            )
        })
}

/// `roads.simplify` of `build/report.json`: what the road simplification steps of the clean-up did.
fn simplify_json(clean: &CleanReport) -> serde_json::Value {
    serde_json::json!({
        "carriageways_merged": clean.carriageways.len(),
        "carriageways_kept": clean.carriageways_kept.len(),
        "islands_collapsed": clean.islands.len(),
        "islands_kept": clean.islands_kept.len(),
        "bypasses_dropped": clean.bypasses.len(),
        "bypasses_kept": clean.bypasses_kept.len(),
        "joins_squared": clean.squared.len(),
        "joins_not_squared": clean.not_squared.len(),
    })
}

/// `roads.streets` of `build/report.json`: how many roads each rule of the buildings changed and over what length, and
/// every road that changed.
fn streets_json(changed: &[ChangedRoad]) -> serde_json::Value {
    let mut totals: BTreeMap<&str, (usize, f64)> = BTreeMap::new();
    for (rule, metres) in changed.iter().flat_map(|road| &road.rules) {
        let entry = totals.entry(rule).or_default();
        entry.0 += 1;
        entry.1 += metres;
    }
    let tenth = |metres: f64| (metres * 10.0).round() / 10.0;
    let list: Vec<serde_json::Value> = changed
        .iter()
        .map(|road| {
            let metres: BTreeMap<&str, f64> = road
                .rules
                .iter()
                .map(|(rule, metres)| (*rule, tenth(*metres)))
                .collect();
            let mut entry = serde_json::json!({ "road": road.road, "metres_by_rule": metres });
            if let (Some(name), Some(object)) = (&road.name, entry.as_object_mut()) {
                object.insert("name".to_string(), name.clone().into());
            }
            entry
        })
        .collect();
    let rules: BTreeMap<&str, serde_json::Value> = totals
        .into_iter()
        .map(|(rule, (roads, metres))| {
            (
                rule,
                serde_json::json!({ "roads": roads, "metres": tenth(metres) }),
            )
        })
        .collect();
    serde_json::json!({ "rules": rules, "changed": list })
}

/// `roads.lots` of `build/report.json`: what the lot stage did, or that it is off. `clean` is the clean-up of the
/// same graph: it holds the roads the lot step removed, the access roads it cut and the stretches that stay as through
/// roads. Figures that need a surface are `null` for a lot that has none.
fn lots_json(lots: Option<&LotReport>, clean: &CleanReport) -> serde_json::Value {
    let Some(report) = lots else {
        return serde_json::json!({ "enabled": false });
    };
    let counts = report.counts();
    let by_kind: serde_json::Map<String, serde_json::Value> = counts
        .kinds
        .iter()
        .map(|(kind, number)| (kind.id().to_string(), serde_json::json!(number)))
        .collect();
    let by_reason: serde_json::Map<String, serde_json::Value> = counts
        .reasons
        .iter()
        .map(|(reason, number)| ((*reason).to_string(), serde_json::json!(number)))
        .collect();
    let by_form: serde_json::Map<String, serde_json::Value> = counts
        .forms
        .iter()
        .map(|(form, number)| (form.id().to_string(), serde_json::json!(number)))
        .collect();
    let entries: Vec<serde_json::Value> = report
        .assessed
        .iter()
        .map(|lot| {
            let at = centre(&lot.area);
            serde_json::json!({
                "id": lot.area.id,
                "kind": lot.area.kind.id(),
                "x": at.0,
                "y": at.1,
                "area_m2": lot.area.area_m2,
                "outcome": lot.outcome.id(),
                "reason": lot.outcome.reason(),
                "form": match lot.outcome {
                    naves_core::lot::Outcome::Smoothed { form } => Some(form.id()),
                    _ => None,
                },
                "surface": report.class_of(&lot.area.id).map(naves_core::surface::SurfaceClass::id),
                "surface_source": report.source_of(&lot.area.id).map(SurfaceSource::id),
                "move_p95_m": lot.move_p95_m,
                "move_max_m": lot.move_max_m,
                "lambda": report.surface_of(lot).map(|surface| surface.surface.lambda),
                "slope_p95": lot.slope_p95,
                "relief_before_m": lot.relief_before_m,
                "relief_after_m": lot.relief_after_m,
                "range_before": [lot.range_before.0, lot.range_before.1],
                "range_after": [lot.range_after.0, lot.range_after.1],
            })
        })
        .collect();
    let holes_dropped: usize = report
        .assessed
        .iter()
        .map(|lot| lot.area.holes_dropped)
        .sum();
    serde_json::json!({
        "enabled": true,
        "kinds": by_kind,
        "smoothed": counts.smoothed,
        "surface_only": counts.surface_only,
        "excluded": counts.excluded,
        "forms": by_form,
        "reasons": by_reason,
        "paved": counts.paved,
        "grass": counts.grass,
        "steep": counts.steep,
        "move_limited": counts.move_limited,
        "roads_removed": clean.lot_roads.len(),
        "roads_removed_m": clean.lot_roads.iter().map(|d| d.length_m).sum::<f64>(),
        "access_cut": clean.lot_access.len(),
        "junctions_removed": clean.junctions_in_lots,
        "through": clean.lot_through_kept,
        "through_stretches": clean.lot_through,
        "holes_dropped": holes_dropped,
        "entries_lost": clean.lot_entries_lost,
        "lots": entries,
    })
}

/// The warnings of the terrain layers: a missing surface pack, and one per tile where a class that ground edits
/// painted had no slot.
fn layer_warnings(materials: &crate::layers::ClimateMaterials, layers: &LayerSet) -> Vec<String> {
    let mut warnings = materials.warnings(&layers.classes);
    for ((tx, ty), classes) in &layers.edit_merged {
        let ids: Vec<&str> = classes.iter().map(|class| class.id()).collect();
        warnings.push(format!(
            "ground edits in tile {tx},{ty} use more ground classes than a tile can draw: {} are drawn as the \
             nearest class",
            ids.join(", ")
        ));
    }
    warnings
}

/// Adds `section` to the report as `name`, if there is one.
fn add_section(
    layout: &Layout,
    report: &mut serde_json::Value,
    name: &str,
    section: Option<&impl serde::Serialize>,
) -> Result<(), BuildError> {
    if let (Some(section), Some(object)) = (section, report.as_object_mut()) {
        let value = serde_json::to_value(section).map_err(|e| BuildError::Io {
            path: layout.project_dir.join("build/report.json"),
            source: std::io::Error::other(e),
        })?;
        object.insert(name.to_string(), value);
    }
    Ok(())
}

/// `build/report.json`: the numbers, what every OpenStreetMap bridge was built from, the seed of the navigation
/// mesh, every violation, and which height solve the terrain was fitted with (`"joints"` or `"grid"`).
fn write_report(
    layout: &Layout,
    generated: &Generated,
    project: &Project,
    layers: &LayerSet,
) -> Result<(), BuildError> {
    let violations: Vec<serde_json::Value> = generated
        .violations
        .iter()
        .map(|v| {
            serde_json::json!({
                "rule": v.rule.id(),
                "x": v.at.0,
                "y": v.at.1,
                "message": v.message,
            })
        })
        .collect();
    let bridges: Vec<serde_json::Value> = generated
        .bridges
        .iter()
        .map(|b| {
            serde_json::json!({
                "stretch": b.stretch,
                "stretches": b.stretches,
                "x": b.at.0,
                "y": b.at.1,
                "family": format!("{:?}", b.family),
                "length_m": b.length,
                "built_from": b.kind.to_string(),
                "kind": bridge_kind_json(&b.kind),
                "part_length_m": b.part_length,
                "grown_m": [b.grown.0, b.grown.1],
                "part_start_m": b.part_start,
                "slid_m": b.slid,
                "below": b.below.iter().map(|r| serde_json::json!({
                    "lower": r.lower,
                    "x": r.at.0,
                    "y": r.at.1,
                    "station_m": r.station,
                    "needs_m": [r.interval.0, r.interval.1],
                    "missing_m": r.missing,
                    "placed": r.placed,
                })).collect::<Vec<_>>(),
                "on_embankment": b.on_embankment,
                "lead": [b.lead.0.to_string(), b.lead.1.to_string()],
                "fallback": b.fallback.iter().map(ToString::to_string).collect::<Vec<_>>(),
            })
        })
        .collect();
    let mut roads = serde_json::to_value(&generated.stats).map_err(|e| BuildError::Io {
        path: layout.project_dir.join("build/report.json"),
        source: std::io::Error::other(e),
    })?;
    if let Some(object) = roads.as_object_mut() {
        object.insert(
            "smoothing".to_string(),
            smoothing_json(generated.smooth.as_ref()),
        );
        object.insert(
            "planning".to_string(),
            planning_json(generated.reroute.as_ref()),
        );
        object.insert("simplify".to_string(), simplify_json(&generated.clean));
        object.insert(
            "lots".to_string(),
            lots_json(generated.lots.as_ref(), &generated.clean),
        );
    }
    if let (Some(object), Some(changed)) =
        (roads.as_object_mut(), generated.changed_roads.as_deref())
    {
        object.insert("streets".to_string(), streets_json(changed));
    }
    let mut report = serde_json::json!({
        "height_solve": project.roads.height_solve.as_str(),
        "ground": ground_json(
            project.climate,
            &layers.merged,
            layers.pixels,
            layers.edit_merged.len(),
        ),
        "roads": roads,
        "bridges": bridges,
        "edits": edits_json(generated),
        // the seed of the world's config, which `naves navmesh` has to pass to the generator
        "navmesh": { "seed": navmesh_seed(project, &generated.heightmap) },
        "osm": generated.osm.as_ref().map(OsmSummary::json),
        "violations": violations,
    });
    add_stage_sections(&mut report, generated, layout)?;
    let text = serde_json::to_string_pretty(&sorted_keys(report)).map_err(|e| BuildError::Io {
        path: layout.project_dir.join("build/report.json"),
        source: std::io::Error::other(e),
    })?;
    write_file(
        &layout.project_dir.join("build/report.json"),
        text.as_bytes(),
    )
}

/// The sections of `build/report.json` that only a build with their stage has: without the stage the report is the
/// one of a build without it.
fn add_stage_sections(
    report: &mut serde_json::Value,
    generated: &Generated,
    layout: &Layout,
) -> Result<(), BuildError> {
    // the corridor section is there only for a build in which two members run side by side: a build without any such
    // pair has the report it had before the corridor step existed
    if let (Some(corridor), Some(object)) = (generated.corridor.as_ref(), report.as_object_mut()) {
        object.insert("corridor".to_string(), corridor.json());
    }
    add_section(layout, report, "rail", generated.rail.as_ref())?;
    add_section(layout, report, "water", generated.water_report.as_ref())?;
    add_section(
        layout,
        report,
        "vegetation",
        generated.vegetation_report.as_ref(),
    )?;
    add_section(layout, report, "power", generated.power_report.as_ref())?;
    add_section(
        layout,
        report,
        "forest_objects",
        generated.forestry_report.as_ref(),
    )?;
    add_section(
        layout,
        report,
        "buildings",
        generated.building_report.as_ref(),
    )?;
    add_section(layout, report, "rocks", generated.rock_report.as_ref())?;
    add_section(layout, report, "crosses", generated.cross_report.as_ref())
}

/// `value` with the keys of every object in sorted order. The report keeps its byte layout whether or
/// not another crate in the build turns on `serde_json/preserve_order` (the ACP client does).
fn sorted_keys(value: serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    match value {
        Value::Object(map) => {
            let mut entries: Vec<(String, Value)> = map.into_iter().collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(
                entries
                    .into_iter()
                    .map(|(key, child)| (key, sorted_keys(child)))
                    .collect(),
            )
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sorted_keys).collect()),
        other => other,
    }
}

/// Checks the log of `binarize` for road models it could not open and for a missing road network.
///
/// Every build logs one "Cannot open object" line with an empty name; that line is ignored. The message can start
/// in the middle of a progress line, because `binarize` writes the two through different buffers. `log_path` is the
/// file `log` was read from; the errors name it.
///
/// # Errors
/// [`BuildError::RoadModelsMissing`] naming the models, [`BuildError::NoRoadNetwork`] when the world has
/// roads and no "Road N dirs" line is above 0.
pub fn check_binarize_log(
    log: &str,
    log_path: &Path,
    world_has_roads: bool,
) -> Result<(), BuildError> {
    let mut models: Vec<String> = log
        .lines()
        .filter_map(|l| l.split_once("Cannot open object"))
        .map(|(_, name)| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .collect();
    models.sort();
    models.dedup();
    if !models.is_empty() {
        return Err(BuildError::RoadModelsMissing {
            models,
            log: log_path.to_path_buf(),
        });
    }
    if world_has_roads {
        let any_dirs = log.lines().any(|l| {
            l.trim()
                .strip_prefix("Road ")
                .and_then(|r| r.split_once(" dirs:"))
                .and_then(|(_, n)| n.trim().parse::<u64>().ok())
                .is_some_and(|n| n > 0)
        });
        if !any_dirs {
            return Err(BuildError::NoRoadNetwork {
                log: log_path.to_path_buf(),
            });
        }
    }
    Ok(())
}

/// The models on binarize's `P:` drive. They are the game's, so [`GameModels::remove`] takes them away again, and
/// dropping does so on the way out of a failed build.
struct GameModels {
    /// The unpacked archives.
    dz: PathBuf,
    staged: StagedModels,
}

impl GameModels {
    fn remove(mut self) -> Result<(), BuildError> {
        // the single files first: some are below `dz`
        std::mem::take(&mut self.staged).remove()?;
        remove_dir(&self.dz)
    }
}

impl Drop for GameModels {
    fn drop(&mut self) {
        drop(std::mem::take(&mut self.staged));
        // the error that ends the build is the one to report; the next build removes the whole staging folder
        let _ = remove_dir(&self.dz);
    }
}

/// Puts on the `P:` drive what `binarize` opens: the road archive (when the world uses road models), the archives of
/// [`unpack_used`] and of the plants, our own plant models (`library`), and every other model of the world, from the
/// game of the client install. The second value is what was worth telling while doing so.
fn put_models(
    layout: &Layout,
    tools: &Tools,
    (road_models, library): (bool, bool),
    models: &BTreeSet<String>,
    plants: &BTreeSet<String>,
    chosen: &mut Chosen,
) -> Result<(GameModels, Vec<String>), BuildError> {
    let drive = layout.staging.join("P");
    let mut on_drive = GameModels {
        dz: drive.join("dz"),
        staged: StagedModels::default(),
    };
    check_model_paths(models.iter().map(String::as_str))?;
    if models.is_empty() && plants.is_empty() {
        return Ok((on_drive, Vec::new()));
    }
    if road_models {
        // in any case, as the catalog finds it; the plain path names the file in the error
        let roads = find_ci(&tools.dayz_server, &["addons", "structures_roads.pbo"])
            .unwrap_or_else(|| tools.dayz_server.join("addons/structures_roads.pbo"));
        unpack_roads(&roads, &drive)?;
    }
    // the archives besides the road one that hold models the world uses (the Sakhal bridges, the poles and wires)
    unpack_used(
        &tools.dayz_server,
        models.iter().map(String::as_str),
        &drive,
    )?;
    // the plant archives of the trees: binarize needs their models
    let plants: Vec<&str> = plants.iter().map(String::as_str).collect();
    unpack_plants(&tools.dayz_server, &plants, &drive)?;
    // ours may stay there: they are no files of the game. Binarize converts the folder of the world only, so it does
    // not binarize them again
    if library {
        let folder = drive.join("naves").join("plants");
        write_library(&folder).map_err(io_err(&folder))?;
    }
    // every other model of the world, from whichever archive holds it
    let lost = chosen.lost();
    let (staged, warnings) = StagedModels::write(&drive, models.iter().map(String::as_str), || {
        chosen.take_files(tools)
    })
    .map_err(|why| match why {
        ModelError::NotFound { model } if !lost.is_empty() => {
            BuildError::MissingMod { model, mods: lost }
        }
        why => why.into(),
    })?;
    on_drive.staged = staged;
    Ok((on_drive, warnings))
}

/// The objects of the world file with their models on the `P:` drive, and what the staging and `binarize` need to know
/// of them.
struct ReadyWorld {
    /// See [`WorldParts::has_roads`].
    has_roads: bool,
    /// See [`WorldParts::road_models`].
    road_models: bool,
    /// See [`WorldParts::library`].
    library: bool,
    /// The addons the world requires for plants, poles and wires, and for grey road pieces.
    addons: Vec<&'static str>,
    objects: Vec<WorldObject>,
    on_drive: GameModels,
    /// What was worth telling while the models were put on the drive.
    warnings: Vec<String>,
}

/// Puts the models of the world on the `P:` drive and works out where the world file has its objects. The plants are
/// taken out of `generated`.
fn ready_world(
    layout: &Layout,
    tools: &Tools,
    generated: &mut Generated,
    chosen: &mut Chosen,
) -> Result<ReadyWorld, BuildError> {
    let WorldParts {
        has_roads,
        road_models,
        models,
        plants,
        library,
        addons,
    } = world_parts(generated);
    let trees = (
        std::mem::take(&mut generated.vegetation),
        std::mem::take(&mut generated.vegetation_heights),
        std::mem::take(&mut generated.vegetation_tilts),
    );
    let needs = (road_models, library);
    let (on_drive, warnings) = put_models(layout, tools, needs, &models, &plants, chosen)?;
    let drive = layout.staging.join("P");
    let (catalog, centres) = centres_of(&drive, tools, &generated.objects)?;
    let zeroed: BTreeSet<String> = generated
        .forestry
        .objects
        .iter()
        .chain(&generated.rocks.objects)
        .chain(&generated.crosses.objects)
        .map(|o| o.model.clone())
        .chain(plants.iter().cloned())
        .collect();
    let plant_centres = plant_centres(&drive, &zeroed)?;
    let objects = world_objects(
        (
            &generated.objects,
            &generated.forestry,
            &generated.rocks,
            &generated.crosses,
        ),
        &generated.heights,
        (&generated.pitches, &generated.rolls),
        (catalog.as_ref(), &centres),
        trees,
        &plant_centres,
        &generated.wires,
    );
    Ok(ReadyWorld {
        has_roads,
        road_models,
        library,
        addons,
        objects,
        on_drive,
        warnings,
    })
}

/// Runs `binarize` on the staged world, removes the game's models from its `P:` drive again, and checks the log.
fn binarize(
    layout: &Layout,
    tools: &Tools,
    has_roads: bool,
    on_drive: GameModels,
    binarized: &Path,
) -> Result<PathBuf, BuildError> {
    let binarized_world = tools.binarize.binarize_world(
        &layout.staging.join("P"),
        &layout.prefix,
        &layout.world,
        binarized,
    );
    let cleaned = on_drive.remove();
    // a binarize failure wins over a cleanup failure
    let oprw = match binarized_world {
        Ok(oprw) => {
            cleaned?;
            oprw
        }
        Err(e) => {
            // the binarize error is the one to report; the next build removes the whole staging folder
            drop(cleaned);
            return Err(e.into());
        }
    };
    let log = layout.logs.join("binarize.log");
    std::fs::copy(binarized.join("binarize.log"), &log).map_err(io_err(&log))?;
    // Wine and cmd may write another encoding; the lines that matter are ASCII
    let log_bytes = std::fs::read(&log).map_err(io_err(&log))?;
    check_binarize_log(&String::from_utf8_lossy(&log_bytes), &log, has_roads)?;
    Ok(oprw)
}

/// Builds the mod and the mission of the project in `project_dir`.
///
/// `progress` is called with a short line before every step.
///
/// # Errors
///
/// Any [`BuildError`]; a DEM that does not cover the area gives [`BuildError::Heightmap`] naming the
/// first uncovered position, and no output is written in that case.
pub fn build(
    project_dir: &Path,
    tools: &Tools,
    progress: &dyn Fn(&str),
) -> Result<BuildOutput, BuildError> {
    build_with(project_dir, tools, Stages::DEFAULT, progress)
}

/// `build/mods.json`, the mods players need; the file of an earlier build goes when the project has no mods.
fn write_mod_list(project_dir: &Path, list: Option<&ModList>) -> Result<(), BuildError> {
    let path = project_dir.join("build/mods.json");
    let Some(list) = list else {
        return match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(io_err(&path)(e)),
        };
    };
    let text =
        serde_json::to_vec_pretty(list).map_err(|e| io_err(&path)(std::io::Error::other(e)))?;
    write_atomic(&path, Access::Everyone, "cannot write", |f| {
        std::io::Write::write_all(f, &text)
    })
}

/// Adds the notices about changed OSM extracts to the violations. Only a build does this: it hashes every listed
/// extract (seconds per gigabyte), which the GUI and the MCP tools do not.
fn add_source_notices(project_dir: &Path, project: &Project, generated: &mut Generated) {
    let Some(osm) = generated.osm.as_ref() else {
        return;
    };
    let notices = source_notices(project_dir, project, &osm.imports);
    if !notices.is_empty() {
        generated.violations.extend(notices);
        sort_violations(&mut generated.violations);
    }
}

/// Collects the warnings reported by a build.
fn collect_build_warnings(
    project: &Project,
    tools: &Tools,
    layout: &Layout,
    generated: &Generated,
    climate_materials: &crate::layers::ClimateMaterials,
    layers: &LayerSet,
    imagery: Option<&naves_core::imagery::LoadedImagery>,
) -> Vec<String> {
    let used_imagery: &[ImageryFile] = imagery.map_or(&[], |i| i.used.as_slice());
    let mut warnings = generated.warnings.clone();
    warnings.extend(layer_warnings(climate_materials, layers));
    warnings.extend(missing_world_pack(project.climate, &tools.binarize.dayz));
    warnings.extend(violation_warnings(generated));
    warnings.extend(navmesh_warning(layout, generated));
    if let Some(imagery) = imagery {
        warnings.extend(imagery.warnings.iter().cloned());
        if !imagery.used.is_empty() && 1.0 - layers.imagery_share > IMAGERY_UNCOVERED_WARN_SHARE {
            warnings.push(format!(
                "{:.0} % of the map has no satellite imagery; the class colours are drawn there",
                (1.0 - layers.imagery_share) * 100.0
            ));
        }
    }
    warnings.extend(non_commercial_warning(
        "satellite images",
        used_imagery
            .iter()
            .filter(|f| f.non_commercial)
            .map(|f| f.attribution.as_str()),
    ));
    warnings.extend(non_commercial_warning(
        "tree cover data",
        generated
            .used_tree_cover
            .iter()
            .filter(|f| f.non_commercial)
            .map(|f| f.attribution.as_str()),
    ));
    warnings
}

/// [`build`] with the stages of the generation switched on or off: the CLI, the GUI and MCP build with
/// [`Stages::DEFAULT`]; the tests of a stage that is off in this release build with it on.
///
/// # Errors
/// As [`build`].
pub fn build_with(
    project_dir: &Path,
    tools: &Tools,
    stages: Stages,
    progress: &dyn Fn(&str),
) -> Result<BuildOutput, BuildError> {
    build_until(project_dir, tools, stages, &Stop::NEVER, progress)
}

/// [`build_with`] that ends early once `stop` is asked, as long as the map is generated and nothing is written: from there on it
/// runs to its end, so that the build folder is never left half made.
///
/// # Errors
/// As [`build`], and [`BuildError::Stopped`].
pub fn build_until(
    project_dir: &Path,
    tools: &Tools,
    stages: Stages,
    stop: &Stop,
    progress: &dyn Fn(&str),
) -> Result<BuildOutput, BuildError> {
    let thread_count = crate::threads::threads(stages.threads, &|key| std::env::var_os(key))?;
    progress("Loading the project");
    // External tools run in other working directories, so every path they get must be absolute.
    let load_span = tracing::debug_span!("stage.load_project").entered();
    let project_dir = &std::path::absolute(project_dir).map_err(io_err(project_dir))?;
    let project = Project::load(project_dir)?;
    drop(load_span);
    let stages = Stages {
        threads: Some(thread_count),
        ..stages
    };
    crate::threads::in_pool_with_progress(thread_count, progress, |report| {
        build_with_in_pool(project_dir, &project, tools, stages, stop, report)
    })?
}

/// A build that plants something needs the plant archive of the game and every listed tree cover file. The editor makes
/// the map without the plants instead ([`crate::generate::generate`]).
fn check_plants(
    project_dir: &Path,
    project: &Project,
    stages: Stages,
    tools: &Tools,
) -> Result<(), BuildError> {
    if !stages.vegetation {
        return Ok(());
    }
    if let Some(plants) = needed_plants(project_dir, project, tools)? {
        return Err(BuildError::NoPlants(plants));
    }
    if !project.plants_nothing()
        && let Some(error) = unreadable_tree_cover(project_dir, project)?
    {
        return Err(error.into());
    }
    Ok(())
}

/// The map with the notices of its sources. A file of the plants that went after [`check_plants`] stops the build here.
fn generate_for_build(
    project_dir: &Path,
    project: &Project,
    tools: &Tools,
    stages: Stages,
    stop: &Stop,
    progress: &dyn Fn(&str),
) -> Result<Generated, BuildError> {
    let without = WithoutPlants::Refuse;
    let mut generated = generate_in_pool(
        project_dir,
        project,
        tools,
        stages,
        None,
        None,
        without,
        stop,
        progress,
    )?;
    add_source_notices(project_dir, project, &mut generated);
    Ok(generated)
}

fn build_with_in_pool(
    project_dir: &Path,
    project: &Project,
    tools: &Tools,
    stages: Stages,
    stop: &Stop,
    progress: &dyn Fn(&str),
) -> Result<BuildOutput, BuildError> {
    check_plants(project_dir, project, stages, tools)?;
    // All sources are read before anything is cleaned or any tool runs, so a bad file costs nothing.
    let mut chosen = Chosen::open(project, tools)?;
    chosen.check_edits(project, project_dir)?;
    let mpmissions = tools.dayz_server.join("mpmissions");
    let with_loot = loot_classes(&mpmissions)?;
    let mut generated = generate_for_build(project_dir, project, tools, stages, stop, progress)?;
    let heightmap = &generated.heightmap;

    let imagery = tracing::debug_span!("stage.load_imagery")
        .in_scope(|| load_imagery(project, project_dir, progress))?;

    progress("Painting the surface layers");
    let layout = Layout::new(project_dir, &project.world);
    let layers_span = tracing::debug_span!("stage.build_layers").entered();
    let tile_imagery = imagery.as_ref().map(|i| TileImagery {
        composite: &i.composite,
        project,
    });
    // The surfaces of the climate, unless the install lacks the pack of one: that class is drawn with a material
    // the install has (see `layers::climate_materials`) and the user hears about it, because a missing DLC folder is
    // the usual cause.
    let climate_materials = climate_materials(project.climate, Some(&tools.binarize.dayz));
    let layers = build_layers(
        heightmap,
        project.grid.land_size,
        &layout.prefix,
        &generated.surfaces,
        &climate_materials.materials,
        tile_imagery.as_ref(),
    )?;
    drop(layers_span);
    let used_imagery: &[ImageryFile] = imagery.as_ref().map_or(&[], |i| i.used.as_slice());
    let mut warnings = collect_build_warnings(
        project,
        tools,
        &layout,
        &generated,
        &climate_materials,
        &layers,
        imagery.as_ref(),
    );
    warnings.extend(chosen.warnings.iter().cloned());

    check_models(project, &generated, &mut chosen, tools, &mut warnings)?;
    // the last look: from here on files are written
    stop.check()?;
    layout.clean()?;

    let (general, listing) = chosen.general_archives(project_dir, &generated, tools)?;
    warnings.extend(listing);

    progress("Writing the world and converting the images");
    let stage_span = tracing::debug_span!("stage.stage_world").entered();
    let ReadyWorld {
        has_roads,
        road_models,
        library,
        addons,
        objects,
        on_drive,
        warnings: model_warnings,
    } = ready_world(&layout, tools, &mut generated, &mut chosen)?;
    warnings.extend(model_warnings);
    // the world's objects, placed by hand or generated, whose class has loot
    let loot = loot_groups(&objects, &with_loot);
    let declared = chosen.declare(&general, tools)?;
    warnings.extend(declared.warnings);
    let (heightmap, names) = (&generated.heightmap, &generated.place_names);
    stage_world(
        &layout,
        project,
        heightmap,
        &layers,
        objects,
        road_models,
        &addons,
        &declared.addons,
        names,
    )?;
    drop(stage_span);

    progress("Binarizing the world (this takes a while)");
    let binarized = layout.staging.join("binarize");
    let oprw = tracing::debug_span!("stage.binarize")
        .in_scope(|| binarize(&layout, tools, has_roads, on_drive, &binarized))?;

    progress("Assembling the server mission");
    let half = narrow(project.map_size_m() / 2.0);
    let new_mission = tracing::debug_span!("stage.write_mission").in_scope(|| {
        write_mission(
            &mpmissions,
            &layout.new_missions,
            &layout.world,
            (half, half),
            &loot,
        )
    })?;

    progress("Packing and signing the mod");
    let pack_span = tracing::debug_span!("stage.pack_mod").entered();
    pack_mod(&layout, project, &oprw, &new_mission, library)?;
    write_credits(&layout, project, &generated, used_imagery, &new_mission)?;
    layout.install()?;
    write_report(&layout, &generated, project, &layers)?;
    write_mod_list(project_dir, declared.list.as_ref())?;
    drop(pack_span);
    let mut output = output_of(layout, &generated, warnings, declared.list.as_ref());
    output.weather = weather_note(project);
    Ok(output)
}

/// Checks, before anything is written, the installed models of the forest objects and rocks the build placed against
/// their tables (see [`check_forest_models`]), and that the world leaves our plant models their archive
/// ([`check_world_name`]).
fn check_models(
    project: &Project,
    generated: &Generated,
    chosen: &mut Chosen,
    tools: &Tools,
    warnings: &mut Vec<String>,
) -> Result<(), BuildError> {
    check_world_name(&project.world, generated)?;
    let used: BTreeSet<String> = generated
        .forestry
        .objects
        .iter()
        .filter_map(|o| forest_model(&o.model).map(|m| m.path))
        .chain(
            // (a forest object replaced by a rock model is checked too)
            (generated.rocks.objects.iter())
                .chain(&generated.forestry.objects)
                .filter_map(|o| rock_model(&o.model).map(|m| m.path)),
        )
        .chain(
            // the crosses and the stones at their feet, which the build stands on the ground by their tables (and what
            // the user put in their place)
            generated.crosses.objects.iter().filter_map(|o| {
                cross_model(&o.model)
                    .map(|m| m.path)
                    .or_else(|| rock_model(&o.model).map(|m| m.path))
                    .or_else(|| forest_model(&o.model).map(|m| m.path))
            }),
        )
        .map(str::to_string)
        .collect();
    if !used.is_empty() {
        check_forest_models(chosen.files(tools, warnings)?, &used)?;
    }
    Ok(())
}

/// The models of the buildings of the map, as [`model_key`] writes them: the archives of their addons are required
/// like those of the models the user chose.
pub(crate) fn building_models(generated: &Generated) -> BTreeSet<String> {
    generated
        .buildings
        .as_ref()
        .map_or_else(BTreeSet::new, |stage| {
            stage
                .buildings
                .iter()
                .map(|building| model_key(&building.model))
                .collect()
        })
}

/// The models of every object of the world.
pub(crate) fn world_models(generated: &Generated) -> impl Iterator<Item = &str> {
    (generated.objects.iter())
        .chain(&generated.forestry.objects)
        .chain(&generated.rocks.objects)
        .chain(&generated.crosses.objects)
        .chain(&generated.vegetation)
        .map(|o| o.model.as_str())
}

/// What the finished build of `layout` hands back.
fn output_of(
    layout: Layout,
    generated: &Generated,
    warnings: Vec<String>,
    mods: Option<&ModList>,
) -> BuildOutput {
    let mission_dir = layout
        .missions
        .join(format!("dayzOffline.{}", layout.world));
    BuildOutput {
        mod_dir: layout.mod_dir,
        mission_dir,
        warnings,
        bridges: generated.bridges.iter().map(BridgeFit::summary).collect(),
        smoothing: generated.smooth.as_ref().map(SmoothReport::summary),
        planning: generated.reroute.as_ref().map(RerouteReport::summary),
        lots: generated
            .lots
            .as_ref()
            .map(|report| report.summary(&generated.clean)),
        edits: edits_summary(generated),
        mods: mods.map(ModList::lines).unwrap_or_default(),
        weather: None,
    }
}

/// The one line a map without `[weather.real]` gets: whose temperatures it has, and the command that fetches the
/// real ones of its place. A map with `[weather]` but no table has the climate's, a map without the section has them
/// the game gives its world class, so both are told (#149).
fn weather_note(project: &Project) -> Option<String> {
    let fetched = project
        .weather
        .as_ref()
        .is_some_and(|weather| weather.real.is_some());
    (!fetched).then(|| {
        format!(
            "The map has the temperatures of {}; `naves weather fetch` fetches the real ones of its place",
            project.climate.map_name()
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generate::lot_classes;
    use naves_core::rail::{
        CROSSING_BARRIER, CROSSING_BLOCK_10, CROSSING_BLOCK_25, CROSSING_BLOCK_SMALL,
        LINE_BREAK_MODEL, LINE_BREAK_SMALL_MODEL, PLATFORM_SEGMENT_MODEL, PLATFORM_START_MODEL,
        SIGNAL_MODEL,
    };
    use naves_core::smooth::WidenedZone;

    /// A real weather table with every value in range; what it holds does not matter here.
    fn sample_weather() -> RealWeather {
        RealWeather {
            source: "Open-Meteo".to_string(),
            fetched_year: 2026,
            lat: 47.585,
            lon: 12.965,
            ref_elevation_m: 610.0,
            t_max_c: [20.0; 12],
            t_min_c: [-5.0; 12],
            wet_days: [0.4; 12],
            snow_share: [0.0; 12],
            cloud_cover: [0.5; 12],
            rel_humidity: [0.7; 12],
            wind_dir_deg: [0.0; 12],
            wind_speed_ms: [4.0; 12],
        }
    }

    #[test]
    fn a_map_without_a_fetched_weather_table_says_whose_temperatures_it_has() {
        let mut project = Project::new("T", 47.585, 12.965, 2048.0);
        project.climate = naves_core::climate::Climate::Dry;
        assert_eq!(
            weather_note(&project).as_deref(),
            Some(
                "The map has the temperatures of Nasdara; `naves weather fetch` fetches the real ones of its place"
            )
        );
        project.climate = naves_core::climate::Climate::Cold;
        assert!(weather_note(&project).unwrap().contains("Sakhal"));
        project.climate = naves_core::climate::Climate::Temperate;
        assert!(weather_note(&project).unwrap().contains("Livonia"));
        // a table of the place is what the map has, so there is nothing to say
        let mut fetched = project.clone();
        fetched.weather = Some(naves_core::weather::WeatherSettings {
            real: Some(sample_weather()),
            ..naves_core::weather::WeatherSettings::default()
        });
        assert!(weather_note(&fetched).is_none());
    }

    #[test]
    fn generated_rails_and_water_have_their_own_origin() {
        let own = |preset: Option<&str>, model: &str| has_own_origin(None, preset, model);
        // every model the rail stage places by its path, and one of the pieces it fits
        for model in [
            CROSSING_BARRIER,
            CROSSING_BLOCK_10,
            CROSSING_BLOCK_25,
            CROSSING_BLOCK_SMALL,
            LINE_BREAK_MODEL,
            LINE_BREAK_SMALL_MODEL,
            PLATFORM_SEGMENT_MODEL,
            PLATFORM_START_MODEL,
            SIGNAL_MODEL,
            "dz\\structures\\rail\\tracks\\rail_tracke_25.p3d",
        ] {
            assert!(own(Some("rail"), model), "{model}");
            // placed by hand, or in the place of a piece of road
            assert!(!own(None, model), "{model}");
            assert!(!own(Some("road"), model), "{model}");
        }
        let river = "dz\\water\\streams\\river_24_12.p3d";
        let stones = "dz\\water\\streambed\\misc\\stones_sand_bar.p3d";
        let streambed = "dz\\water\\streambed\\streambed_moss_short_straight.p3d";
        for (preset, model) in [
            ("water", river),
            ("water-2", river),
            ("water", streambed),
            ("water-stones", stones),
            ("water-boulders", stones),
        ] {
            assert!(own(Some(preset), model), "{preset} {model}");
            assert!(!own(None, model), "{model}");
        }
        assert!(!own(Some("waterfall"), river));
        // the file name alone does not make a model one of the game's
        assert!(!own(Some("rail"), "mymod\\rail_signals.p3d"));
        assert!(!own(Some("water"), "mymod\\river_24_12.p3d"));
    }

    #[test]
    fn the_simplify_report_counts_the_islands() {
        use naves_core::netclean::bypass::{DroppedBypass, KeptBypass};
        use naves_core::netclean::carriageway::{KeptCarriageways, MergedCarriageways};
        use naves_core::netclean::island::KeptIsland;
        let clean = CleanReport {
            carriageways: vec![MergedCarriageways {
                a: vec!["1:1-2".to_string()],
                b: vec!["2:3-4".to_string()],
                into: vec!["1/pair1".to_string()],
                dropped: Vec::new(),
                run_m: 100.0,
                moved_m: 3.0,
                at: (0.0, 0.0),
            }],
            carriageways_kept: vec![KeptCarriageways {
                a: Vec::new(),
                b: Vec::new(),
                reason: "held",
                at: (0.0, 0.0),
            }],
            bypasses: vec![DroppedBypass {
                dropped: vec!["2:2-3".to_string()],
                road: "1:2-3".to_string(),
                length_m: 70.0,
                way_m: 30.0,
                reach_m: 20.0,
                at: (0.0, 0.0),
            }],
            bypasses_kept: vec![
                KeptBypass {
                    stretches: vec!["3:4-5".to_string()],
                    road: "1:4-5".to_string(),
                    reason: "higher_road",
                    at: (0.0, 0.0),
                },
                KeptBypass {
                    stretches: vec!["4:6-7".to_string()],
                    road: "1:6-7".to_string(),
                    reason: "lot_entry",
                    at: (0.0, 0.0),
                },
            ],
            islands_kept: vec![KeptIsland {
                stretches: vec!["1:1-2".to_string()],
                reason: "rounds",
                at: (0.0, 0.0),
            }],
            ..CleanReport::default()
        };
        let json = simplify_json(&clean);
        assert_eq!(json["carriageways_merged"], 1);
        assert_eq!(json["carriageways_kept"], 1);
        assert_eq!(json["islands_collapsed"], 0);
        assert_eq!(json["islands_kept"], 1);
        assert_eq!(json["bypasses_dropped"], 1);
        assert_eq!(json["bypasses_kept"], 2);
        assert_eq!(json["joins_squared"], 0);
    }

    #[test]
    fn the_ground_report_names_the_merged_classes() {
        // a tile has four slots, so a class that does not fit its tile is drawn with another class's material:
        // the report says which class that was and how much of the map it cost
        let merged = BTreeMap::from([
            (SurfaceClass::Meadow, 1_000_u64),
            (SurfaceClass::Sand, 250_u64),
        ]);
        let json = ground_json(naves_core::climate::Climate::Cold, &merged, 10_000, 0);
        assert_eq!(json["climate"], "cold");
        assert_eq!(json["merged"][0]["rule"], "ground_class_merged");
        assert_eq!(json["merged"][0]["class"], "meadow");
        assert_eq!(json["merged"][0]["share"], 0.1);
        assert_eq!(json["merged"][1]["class"], "sand");
        assert_eq!(json["merged"][1]["share"], 0.025);
        assert_eq!(json["ground_edit_merged"], 0);
        assert_eq!(
            ground_json(naves_core::climate::Climate::Cold, &merged, 10_000, 3)["ground_edit_merged"],
            3
        );
        // a map whose tiles all fit their classes has nothing to report
        assert_eq!(
            ground_json(
                naves_core::climate::Climate::Temperate,
                &BTreeMap::new(),
                10_000,
                0
            )["merged"],
            serde_json::json!([])
        );
    }

    #[test]
    fn a_curve_chain_is_a_curve_in_the_report() {
        // the report says what a bridge is built from: a chain of models along a curve has its own kind, with the
        // model and how many of it
        let model = r"sakhal\addons\structures_sakhal\data\bridge_concrete3.p3d";
        let json = bridge_kind_json(&BridgeKind::Curve {
            model: model.to_string(),
            count: 2,
        });
        assert_eq!(json["type"], "curve");
        assert_eq!(json["model"], model);
        assert_eq!(json["count"], 2);
    }

    #[test]
    fn a_failed_widening_keeps_its_reason_in_the_report() {
        let report = SmoothReport {
            chains: 1,
            kept: vec![("k".to_string(), "too long".to_string())],
            skipped_short: 0,
            max_move_m: 0.0,
            tight_before_m: 0.0,
            tight_after_m: 0.0,
            per_stretch: Vec::new(),
            zones: vec![WidenedZone {
                at: (1.0, 2.0),
                stretches: vec!["s".to_string()],
                radius_before_m: 1.0,
                radius_after_m: 1.0,
                radius_wanted_m: 10.0,
                max_outward_m: 0.0,
                max_inward_m: 0.0,
                reached: false,
                plate_candidate: false,
                blocked_by_water: true,
            }],
            max_outward_m: 0.0,
            widen_failed: vec![("s".to_string(), "the solver gave up".to_string())],
            points_before: 10,
            points_fitted: 8,
            points_after: 4,
        };
        let json = smoothing_json(Some(&report));
        assert_eq!(json["widen_failed"][0]["stretch"], "s");
        assert_eq!(json["widen_failed"][0]["reason"], "the solver gave up");
        assert_eq!(json["kept"][0]["reason"], "too long");
        assert_eq!(json["zones"][0]["blocked_by_water"], true);
        assert_eq!(json["points_after"], 4);
        assert_eq!(smoothing_json(None)["enabled"], false);
    }

    #[test]
    fn the_lot_section_says_that_the_stage_is_off() {
        assert_eq!(
            lots_json(None, &CleanReport::default()),
            serde_json::json!({ "enabled": false })
        );
    }

    #[test]
    fn the_lot_section_says_what_became_of_every_lot() {
        use naves_core::lot::{
            Assessed, Form, LotArea, LotKind, LotReport, LotSurface, NO_GROUP, Outcome, Placement,
            Surface, SurfaceSource,
        };
        let area = |id: &str, kind: LotKind| LotArea {
            id: id.to_string(),
            kind,
            placement: Placement::Ground,
            outer: vec![(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 0.0)],
            holes: Vec::new(),
            area_m2: 50.0,
            surface_tag: None,
            holes_dropped: 1,
        };
        let lot = |id: &str, kind: LotKind, group: usize, outcome: Outcome| Assessed {
            area: area(id, kind),
            group,
            outcome,
            steep: false,
            move_p95_m: if group == NO_GROUP { f64::NAN } else { 0.5 },
            move_max_m: if group == NO_GROUP { f64::NAN } else { 1.0 },
            slope_p95: if group == NO_GROUP { f64::NAN } else { 0.1 },
            relief_before_m: if group == NO_GROUP { f64::NAN } else { 0.4 },
            relief_after_m: if group == NO_GROUP { f64::NAN } else { 0.1 },
            range_before: (f64::NAN, f64::NAN),
            range_after: (f64::NAN, f64::NAN),
            water_share: 0.0,
        };
        let report = LotReport {
            assessed: vec![
                lot(
                    "osm/way/1",
                    LotKind::CarPark,
                    0,
                    Outcome::Smoothed { form: Form::Plane },
                ),
                lot(
                    "osm/way/2",
                    LotKind::BusParking,
                    NO_GROUP,
                    Outcome::SurfaceOnly {
                        reason: "street_side",
                    },
                ),
                lot(
                    "osm/way/3",
                    LotKind::RestArea,
                    NO_GROUP,
                    Outcome::Excluded {
                        reason: "not_at_ground",
                    },
                ),
            ],
            surfaces: vec![LotSurface {
                group: 0,
                members: vec!["osm/way/1".to_string()],
                polygons: vec![(area("osm/way/1", LotKind::CarPark).outer, Vec::new())],
                surface: Surface {
                    at: (5.0, 5.0),
                    coeffs: [100.0, 0.0, 0.0, 0.0, 0.0, 0.0],
                    form: Form::Plane,
                    lambda: 1.0,
                },
            }],
            classes: vec![
                ("osm/way/1".to_string(), SurfaceClass::Tarmac),
                ("osm/way/2".to_string(), SurfaceClass::Grass),
            ],
            sources: vec![SurfaceSource::Tag, SurfaceSource::Street],
        };
        let json = lots_json(Some(&report), &CleanReport::default());
        assert_eq!(json["enabled"], true);
        assert_eq!(json["smoothed"], 1);
        assert_eq!(json["surface_only"], 1);
        assert_eq!(json["excluded"], 1);
        assert_eq!(json["holes_dropped"], 3);
        assert_eq!(json["paved"], 1);
        assert_eq!(json["grass"], 1);
        assert_eq!(json["kinds"]["car_park"], 1);
        assert_eq!(json["reasons"]["not_at_ground"], 1);
        assert_eq!(json["forms"]["plane"], 1);
        // the smoothed lot has the surface figures, the others null (a figure that needs a surface)
        assert_eq!(json["lots"][0]["form"], "plane");
        assert_eq!(json["lots"][0]["surface"], "tarmac");
        assert_eq!(json["lots"][0]["surface_source"], "tag");
        assert_eq!(json["lots"][0]["lambda"], 1.0);
        assert_eq!(json["lots"][1]["form"], serde_json::Value::Null);
        assert_eq!(json["lots"][1]["reason"], "street_side");
        assert_eq!(json["lots"][1]["surface"], "grass");
        assert_eq!(json["lots"][1]["surface_source"], "street");
        assert_eq!(json["lots"][1]["move_p95_m"], serde_json::Value::Null);
        assert_eq!(json["lots"][2]["reason"], "not_at_ground");
        assert_eq!(json["lots"][2]["surface"], serde_json::Value::Null);
        assert_eq!(json["lots"][2]["surface_source"], serde_json::Value::Null);
        assert_eq!(json["lots"][2]["lambda"], serde_json::Value::Null);
        assert_eq!(
            json["lots"][2]["range_after"],
            serde_json::json!([null, null])
        );
    }

    #[test]
    fn the_lot_section_has_the_through_chains_and_the_lost_entries() {
        let clean = CleanReport {
            lot_through_kept: 2,
            lot_through: vec!["1:1-2".to_string(), "2:2-3".to_string()],
            lot_entries_lost: 1,
            ..CleanReport::default()
        };
        let json = lots_json(Some(&LotReport::default()), &clean);
        assert_eq!(json["enabled"], true);
        assert_eq!(json["through"], 2);
        assert_eq!(
            json["through_stretches"],
            serde_json::json!(["1:1-2", "2:2-3"])
        );
        assert_eq!(json["entries_lost"], 1);
    }

    #[test]
    fn a_lot_keeps_tarmac_where_it_is_paved_by_itself() {
        let report = LotReport {
            classes: vec![
                ("osm/way/1".to_string(), SurfaceClass::Tarmac),
                ("osm/way/2".to_string(), SurfaceClass::Tarmac),
                ("osm/way/3".to_string(), SurfaceClass::Tarmac),
                ("osm/way/4".to_string(), SurfaceClass::Grass),
                ("osm/way/5".to_string(), SurfaceClass::Tarmac),
            ],
            sources: vec![
                SurfaceSource::Tag,
                SurfaceSource::Roads,
                SurfaceSource::Street,
                SurfaceSource::Unserved,
                // a pedestrian area or a square: paved ground by what it is, not by a tag about a street
                SurfaceSource::Kind,
            ],
            ..LotReport::default()
        };
        // the lot's own tag, and being a pedestrian area or a square, keep tarmac, which then competes for a slot of
        // the tile's palette like any other class; the roads and the street beside make a lot paved without saying
        // that the lot itself is paved, so it is soil
        assert_eq!(
            lot_classes(&report),
            [
                ("osm/way/1".to_string(), SurfaceClass::Tarmac),
                ("osm/way/2".to_string(), SurfaceClass::Soil),
                ("osm/way/3".to_string(), SurfaceClass::Soil),
                ("osm/way/4".to_string(), SurfaceClass::Grass),
                ("osm/way/5".to_string(), SurfaceClass::Tarmac),
            ]
        );
        // a report whose sources are missing says nothing about the tag, so its tarmac is soil: no index panic
        let without_sources = LotReport {
            classes: vec![("osm/way/1".to_string(), SurfaceClass::Tarmac)],
            ..LotReport::default()
        };
        assert_eq!(
            lot_classes(&without_sources),
            [("osm/way/1".to_string(), SurfaceClass::Soil)]
        );
    }
}
