// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The models of a world that are not on binarize's `P:` drive yet: copied there from the archives of the game and
//! the mods, and removed again, because they are the game's files. Also the bounding centre of a model, which is
//! the point a world file positions it by (see `docs/formats/binarize-world.md`).

use std::collections::{BTreeMap, BTreeSet};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use dayzmake_core::measure::ModelShape;
use dayzmake_core::p3d::P3D;
use naves_core::catalog::MAX_COORDINATE_M;

use crate::catalog_read::{CatalogReadError, entry_ci, safe_entry};
use crate::game_files::{GameFiles, GameFilesError};

/// How many models are read at a time, so that they are not all in memory.
const READ_AT_ONCE: usize = 16;

/// Why a model of the world cannot be put on the `P:` drive or measured.
#[derive(Debug, thiserror::Error)]
pub enum ModelError {
    /// The path of a model would leave the drive.
    #[error("the model path {model:?} is not a path inside an archive")]
    UnsafePath {
        /// The path.
        model: String,
    },
    /// No archive holds the model.
    #[error(
        "the model {model} is in no archive of the game or of the chosen mods; the mod it comes from may be missing"
    )]
    NotFound {
        /// The path.
        model: String,
    },
    /// The game or a mod cannot be listed.
    #[error(transparent)]
    Archives(#[from] CatalogReadError),
    /// The model cannot be read from its archive.
    #[error(transparent)]
    Read(#[from] GameFilesError),
    /// A file or folder of the staging drive cannot be written, read or removed.
    #[error("{}: {source}", path.display())]
    Io {
        /// The file or folder.
        path: PathBuf,
        /// The cause.
        source: std::io::Error,
    },
    /// The model is not one that can be measured.
    #[error("the model {model} cannot be read: {why}")]
    Unreadable {
        /// The path.
        model: String,
        /// Why not.
        why: String,
    },
}

fn io_err(path: &Path) -> impl FnOnce(std::io::Error) -> ModelError + '_ {
    move |source| ModelError::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// Fails when a path of `models` would leave the folder it is joined to.
///
/// # Errors
/// [`ModelError::UnsafePath`] for an absolute path, a drive letter, a `..` or an empty part.
pub fn check_model_paths<'a>(models: impl IntoIterator<Item = &'a str>) -> Result<(), ModelError> {
    for model in models {
        if !safe_entry(model) {
            return Err(ModelError::UnsafePath {
                model: model.to_string(),
            });
        }
    }
    Ok(())
}

/// The file of `model` below `drive`, in any case, when it is there. `model` must be a safe path.
#[must_use]
pub fn model_file(drive: &Path, model: &str) -> Option<PathBuf> {
    let parts: Vec<&str> = model.split(['\\', '/']).collect();
    crate::catalog_read::find_ci(drive, &parts)
}

/// The files this process copied onto the drive, and the folders it made for them. Dropping it removes them,
/// without a report; [`StagedModels::remove`] reports.
#[derive(Debug, Default)]
pub struct StagedModels {
    files: Vec<PathBuf>,
    /// Parents before their children.
    folders: Vec<PathBuf>,
    /// The source and the PBO of every model that was copied.
    archives: BTreeSet<(String, String)>,
}

impl StagedModels {
    /// Copies every model of `models` that is not below `drive` yet to its game path there, from the files that
    /// `open` lists, and returns what it wrote with what `open` had to say. `open` is called only when a model is
    /// missing. An existing file is never overwritten.
    ///
    /// # Errors
    /// [`ModelError::UnsafePath`] before anything is written, [`ModelError::NotFound`] for a model that no archive
    /// holds, and the errors of `open`, the reading and the writing. What was written is removed again.
    pub fn write<'a>(
        drive: &Path,
        models: impl IntoIterator<Item = &'a str>,
        open: impl FnOnce() -> Result<(GameFiles, Vec<String>), CatalogReadError>,
    ) -> Result<(StagedModels, Vec<String>), ModelError> {
        let models: Vec<&str> = models.into_iter().collect();
        check_model_paths(models.iter().copied())?;
        // by the lower-case path, which is the one written
        let missing: BTreeMap<String, &str> = models
            .iter()
            .filter(|model| model_file(drive, model).is_none())
            .map(|model| (model.replace('/', "\\").to_ascii_lowercase(), *model))
            .collect();
        let mut staged = StagedModels::default();
        if missing.is_empty() {
            return Ok((staged, Vec::new()));
        }
        let (files, warnings) = open()?;
        let missing: Vec<(String, &str)> = missing.into_iter().collect();
        for chunk in missing.chunks(READ_AT_ONCE) {
            let paths: Vec<&str> = chunk.iter().map(|(path, _)| path.as_str()).collect();
            for ((path, read), (_, model)) in files.read_many(&paths).into_iter().zip(chunk) {
                let bytes = match read {
                    Ok(bytes) => bytes,
                    Err(GameFilesError::NotFound(_)) => {
                        return Err(ModelError::NotFound {
                            model: (*model).to_string(),
                        });
                    }
                    Err(why) => return Err(why.into()),
                };
                staged.add(drive, &path, &bytes)?;
                if let Some(entry) = files.get(&path) {
                    let pbo = (entry.pbo.source.clone(), entry.pbo.pbo.clone());
                    staged.archives.insert(pbo);
                }
            }
        }
        Ok((staged, warnings))
    }

    /// The source and the PBO of every model that was copied.
    pub(crate) fn archives(&self) -> &BTreeSet<(String, String)> {
        &self.archives
    }

    /// Writes `bytes` to `model` below `drive`, using the folders that are there in any case.
    fn add(&mut self, drive: &Path, model: &str, bytes: &[u8]) -> Result<(), ModelError> {
        let mut at = drive.to_path_buf();
        self.folder(&at)?;
        let mut parts = model.split('\\').peekable();
        while let Some(part) = parts.next() {
            if parts.peek().is_none() {
                at.push(part);
                break;
            }
            at = entry_ci(&at, part).unwrap_or_else(|| at.join(part));
            self.folder(&at)?;
        }
        let mut file = std::fs::File::create_new(&at).map_err(io_err(&at))?;
        self.files.push(at.clone());
        file.write_all(bytes).map_err(io_err(&at))
    }

    /// Makes the folder `at` when it is not there, and remembers it.
    fn folder(&mut self, at: &Path) -> Result<(), ModelError> {
        match std::fs::create_dir(at) {
            Ok(()) => {
                self.folders.push(at.to_path_buf());
                Ok(())
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(()),
            // the drive itself may need its parents
            Err(e) if e.kind() == ErrorKind::NotFound => {
                std::fs::create_dir_all(at).map_err(io_err(at))
            }
            Err(e) => Err(io_err(at)(e)),
        }
    }

    /// Removes the files and the folders made for them that are empty.
    ///
    /// # Errors
    /// [`ModelError::Io`] for the first file or folder that cannot be removed; the others are still tried.
    pub fn remove(mut self) -> Result<(), ModelError> {
        self.clear()
    }

    fn clear(&mut self) -> Result<(), ModelError> {
        let mut first = Ok(());
        let mut keep_first = |path: &Path, result: std::io::Result<()>| match result {
            Err(e)
                if first.is_ok()
                    && !matches!(e.kind(), ErrorKind::NotFound | ErrorKind::DirectoryNotEmpty) =>
            {
                first = Err(io_err(path)(e));
            }
            _ => {}
        };
        for file in std::mem::take(&mut self.files) {
            keep_first(&file, std::fs::remove_file(&file));
        }
        for folder in std::mem::take(&mut self.folders).iter().rev() {
            keep_first(folder, std::fs::remove_dir(folder));
        }
        first
    }
}

impl Drop for StagedModels {
    fn drop(&mut self) {
        // the error that ends the build is the one to report; the next build removes the whole staging folder
        let _ = self.clear();
    }
}

/// The bounding centre of a model, in the coordinates of its author: the point of the model that a world file
/// positions. An ODOL file stores it. For an MLOD file it is what `binarize` computes: the middle of the box of
/// the points of all LODs, the memory, geometry and shadow LODs included, and zero with the property
/// `autocenter` set to `0`.
///
/// # Errors
/// A text saying why the model cannot be read, also for a centre that is not a number or lies more than
/// [`MAX_COORDINATE_M`] out.
pub fn bounding_centre(bytes: &[u8]) -> Result<[f32; 3], String> {
    let centre = stored_or_computed_centre(bytes)?;
    if centre
        .iter()
        .all(|c| c.is_finite() && f64::from(*c).abs() <= MAX_COORDINATE_M)
    {
        Ok(centre)
    } else {
        Err(format!(
            "its bounding centre is not a number or lies more than {MAX_COORDINATE_M} m out"
        ))
    }
}

fn stored_or_computed_centre(bytes: &[u8]) -> Result<[f32; 3], String> {
    match bytes.get(..4) {
        Some(b"ODOL") => ModelShape::read(bytes)
            .map_err(|e| e.to_string())?
            .center
            .ok_or_else(|| "it stores no bounding centre".to_string()),
        Some(b"MLOD") => {
            let model = P3D::read(&mut &*bytes).map_err(|e| e.to_string())?;
            let centred = !model
                .lods
                .iter()
                .flat_map(dayzmake_core::p3d::LOD::properties)
                .any(|(name, value)| name.eq_ignore_ascii_case("autocenter") && value == "0");
            let mut bounds: Option<([f32; 3], [f32; 3])> = None;
            for point in model.lods.iter().flat_map(|lod| &lod.points) {
                let at = [point.coords.0, point.coords.1, point.coords.2];
                if !at.iter().all(|c| c.is_finite()) {
                    continue;
                }
                let (low, high) = bounds.get_or_insert((at, at));
                for ((low, high), c) in low.iter_mut().zip(high.iter_mut()).zip(at) {
                    *low = low.min(c);
                    *high = high.max(c);
                }
            }
            Ok(match bounds {
                Some((low, high)) if centred => {
                    std::array::from_fn(|i| {
                        let (Some(low), Some(high)) = (low.get(i), high.get(i)) else {
                            return 0.0;
                        };
                        // not (low + high) / 2, which can overflow
                        low / 2.0 + high / 2.0
                    })
                }
                _ => [0.0; 3],
            })
        }
        _ => Err("it is neither an ODOL nor an MLOD model".to_string()),
    }
}
