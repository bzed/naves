// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The tag file: what every plant model of the game and of our own library is (species, leaf type, kind, size class,
//! stand, climate, variant and the roles hedge, fruit and riparian, and the mark of the belt's own plants).
//!
//! The shipped file is `data/vegetation-tags.toml`. A project can replace entries, or add entries for the game's own
//! models, with a `vegetation-tags.toml` beside its `naves.toml`; it has the same format. A tagged model that is
//! neither in the game's plant archives nor in our library is not used. The file holds model names and our tags only,
//! never game data.
//!
//! One line is one model: the key is the model's path in the game, in lower case, with the archive prefix and
//! backslashes (as the install's catalogue lists it, for example `dz\plants\tree\t_piceaabies_2f.p3d`; the
//! Bliss copies share their stems with the base models, so the stem alone is ambiguous), the value an inline table.
//! Keys are written as TOML literal strings (single quotes), so the backslashes need no escaping.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read as _;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use toml::Spanned;

use crate::climate::Climate;
use crate::validate::{Rule, Violation};

/// The shipped tags.
pub const SHIPPED_TAGS: &str = include_str!("../../data/vegetation-tags.toml");

/// The name of the project's own tag file, beside `naves.toml`.
pub const PROJECT_FILE: &str = "vegetation-tags.toml";

/// Most entries a tag file may have.
pub const MAX_ENTRIES: usize = 100_000;

/// Longest model name, in characters.
pub const MAX_NAME_CHARS: usize = 256;

/// Longest species name, in characters.
const MAX_SPECIES_CHARS: usize = 64;

/// Largest tag text that is read, shipped or a project's (16 MiB: the entry limit fits into it).
pub const MAX_FILE_BYTES: u64 = 16 << 20;

/// The leaf type of a plant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Leaf {
    /// Broad leaves (deciduous trees, shrubs, palms).
    Broadleaved,
    /// Needles (spruce, pine, larch).
    Needleleaved,
}

/// Where a model is meant to stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stand {
    /// In a forest: narrow crown for its height (`f`, `fb`, ...).
    Forest,
    /// Free-standing: broad crown (`s`, `sb`, ...); also dead wood on the ground and dead trees.
    Solitary,
}

/// What a model is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// A tree.
    Tree,
    /// A bush or shrub (including seedlings).
    Bush,
    /// A dead tree or fallen dead wood.
    Dead,
    /// A stump.
    Stump,
}

/// A seasonal or special copy of a base model. A model with a variant is never chosen by default, except the
/// winter and frozen ones of a cold climate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Variant {
    /// Sakhal's `_winter` models.
    Winter,
    /// Sakhal's `_frozen` models.
    Frozen,
    /// Sakhal's `_latefall` (and `_leafless`) models.
    LateFall,
    /// Sakhal's `_dark` models.
    Dark,
    /// The coloured marker trees along trails (`_trail_b/g/r/y`).
    TrailMarker,
    /// The `_summer` copies of the Bliss archive.
    Summer,
    /// Nasdara's `_spring` models.
    Spring,
    /// The `_xmas` Christmas trees.
    Christmas,
}

/// What the tag file says about one model.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is an independent optional mark of a line of the tag file"
)]
pub struct TreeTags {
    /// The species: the Latin name of the model in lower case (`piceaabies`).
    pub species: String,
    /// The leaf type.
    pub leaf: Leaf,
    /// What the model is.
    pub kind: Kind,
    /// The size class, 1 (small) to 3 (large). A class only: heights of the classes overlap between stands.
    pub size: u8,
    /// The stand.
    pub stand: Stand,
    /// The climates the model suits, sorted.
    pub climate: Vec<Climate>,
    /// The variant, if the model is a seasonal or special copy.
    #[serde(default)]
    pub variant: Option<Variant>,
    /// Whether the model can be a plant of a hedge.
    #[serde(default)]
    pub hedge: bool,
    /// Whether the model is a fruit tree (for orchards).
    #[serde(default)]
    pub fruit: bool,
    /// Whether the model belongs along water.
    #[serde(default)]
    pub riparian: bool,
    /// Whether only the dwarf-pine belt chooses the model automatically, as the two of our own library (see
    /// [`crate::vegetation::belt::split_belt`]). What names a model may use it anywhere.
    #[serde(default)]
    pub belt: bool,
}

/// Errors of the tag file.
#[derive(Debug, thiserror::Error)]
pub enum TagsError {
    /// The text is not a valid tag file.
    #[error("cannot parse the vegetation tags: {0}")]
    Parse(String),
    /// An entry is not acceptable.
    #[error("vegetation tags, line {line}, {model:?}: {why}")]
    Invalid {
        /// The model, as written.
        model: String,
        /// The line of the entry.
        line: usize,
        /// What is wrong.
        why: String,
    },
    /// A model is listed twice (names differing only in case count as the same).
    #[error(
        "vegetation tags: the model {model:?} is listed twice, at line {first} and at line {second}"
    )]
    Duplicate {
        /// The model in lower case.
        model: String,
        /// The line of the first entry.
        first: usize,
        /// The line of the second entry.
        second: usize,
    },
    /// The file lists more models than [`MAX_ENTRIES`].
    #[error("vegetation tags: more than {limit} models")]
    TooMany {
        /// The limit.
        limit: usize,
    },
    /// The text is longer than [`MAX_FILE_BYTES`].
    #[error("vegetation tags: larger than {limit} bytes")]
    TooLarge {
        /// The limit.
        limit: u64,
    },
    /// The project's file cannot be used.
    #[error("{}: {source}", path.display())]
    File {
        /// The file.
        path: PathBuf,
        /// What is wrong with it.
        source: Box<TagsError>,
    },
    /// The project's file cannot be read.
    #[error("{}: {why}", path.display())]
    Io {
        /// The file.
        path: PathBuf,
        /// What went wrong.
        why: String,
    },
}

/// The byte offsets of the newlines of `text`, to turn offsets into line numbers in a binary search.
fn newlines(text: &str) -> Vec<usize> {
    text.bytes()
        .enumerate()
        .filter_map(|(at, b)| (b == b'\n').then_some(at))
        .collect()
}

/// The 1-based line of byte `offset`, given the [`newlines`] of the text.
fn line_of(newlines: &[usize], offset: usize) -> usize {
    newlines.partition_point(|&nl| nl < offset) + 1
}

/// The key a line starts with, if the line is `key = ...`: a quoted key (`'literal'`, or `"basic"` with `\\` and
/// `\"` only) or a bare one, after optional white space, followed by optional white space and `=`. Dotted keys,
/// the lines of a wrapped array and the like are not keys.
fn line_key(line: &str) -> Option<String> {
    let line = line.trim_start();
    let first = line.chars().next()?;
    let (key, rest) = if matches!(first, '\'' | '"') {
        let mut key = String::new();
        let mut chars = line.char_indices().skip(1);
        loop {
            let (at, c) = chars.next()?;
            match c {
                c if c == first => break (key, line.get(at + c.len_utf8()..)?),
                '\\' if first == '"' => match chars.next()?.1 {
                    e @ ('\\' | '"') => key.push(e),
                    _ => return None,
                },
                c => key.push(c),
            }
        }
    } else {
        let end = line
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
            .unwrap_or(line.len());
        (line.get(..end)?.to_string(), line.get(end..)?)
    };
    (!key.is_empty() && rest.trim_start().starts_with('=')).then_some(key)
}

/// Finds a model that two lines list. TOML refuses a key written twice with a message that names one line only,
/// so this explains a parse error; it never decides on a file that parses.
fn find_duplicate(text: &str) -> Option<TagsError> {
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for (at, line) in text.lines().enumerate() {
        let Some(key) = line_key(line) else {
            continue;
        };
        let model = key.to_lowercase();
        if let Some(first) = seen.insert(model.clone(), at + 1) {
            return Some(TagsError::Duplicate {
                model,
                first,
                second: at + 1,
            });
        }
    }
    None
}

/// The error for text that TOML refused: [`TagsError::Duplicate`] if the parser's error is a duplicate key and the
/// scan finds the second line where the parser points, else [`TagsError::Parse`] with the parser's message.
fn explain_parse_error(text: &str, error: &toml::de::Error) -> TagsError {
    let parse = || TagsError::Parse(error.to_string());
    if !error.message().contains("duplicate key") {
        return parse();
    }
    match (find_duplicate(text), error.span()) {
        (
            Some(TagsError::Duplicate {
                model,
                first,
                second,
            }),
            Some(span),
        ) if line_of(&newlines(text), span.start) == second => TagsError::Duplicate {
            model,
            first,
            second,
        },
        _ => parse(),
    }
}

fn invalid(model: &str, line: usize, why: impl Into<String>) -> TagsError {
    TagsError::Invalid {
        model: model.to_string(),
        line,
        why: why.into(),
    }
}

/// The tags in `text`, by model name in lower case.
///
/// # Errors
/// [`TagsError::Parse`] for text that is not a tag file, [`TagsError::Invalid`] for a name that is empty, longer
/// than [`MAX_NAME_CHARS`] or has control characters, a species that is empty or too long, or a size outside 1 to
/// 3; [`TagsError::Duplicate`] for a model listed twice; [`TagsError::TooMany`] above [`MAX_ENTRIES`] entries.
pub fn read_tags(text: &str) -> Result<BTreeMap<String, TreeTags>, TagsError> {
    if u64::try_from(text.len()).map_or(true, |n| n > MAX_FILE_BYTES) {
        return Err(TagsError::TooLarge {
            limit: MAX_FILE_BYTES,
        });
    }
    let raw: BTreeMap<Spanned<String>, TreeTags> =
        toml::from_str(text).map_err(|e| explain_parse_error(text, &e))?;
    if raw.len() > MAX_ENTRIES {
        return Err(TagsError::TooMany { limit: MAX_ENTRIES });
    }
    let newlines = newlines(text);
    let mut lines: BTreeMap<String, usize> = BTreeMap::new();
    let mut by_line: Vec<(usize, String, TreeTags)> = Vec::with_capacity(raw.len());
    for (key, tags) in raw {
        let line = line_of(&newlines, key.span().start);
        let name = key.into_inner();
        if name.trim().is_empty() || name.chars().any(char::is_control) {
            return Err(invalid(
                &name,
                line,
                "the model name must not be empty and has no control characters",
            ));
        }
        if name.chars().count() > MAX_NAME_CHARS {
            return Err(invalid(
                &name,
                line,
                format!("the model name is longer than {MAX_NAME_CHARS} characters"),
            ));
        }
        if tags.species.trim().is_empty()
            || tags.species.chars().any(char::is_control)
            || tags.species.chars().count() > MAX_SPECIES_CHARS
        {
            return Err(invalid(
                &name,
                line,
                format!(
                    "the species must be 1 to {MAX_SPECIES_CHARS} characters without control characters"
                ),
            ));
        }
        if !(1..=3).contains(&tags.size) {
            return Err(invalid(&name, line, "the size must be 1, 2 or 3"));
        }
        by_line.push((line, name.to_lowercase(), tags));
    }
    // in file order, so that the second of two entries is the one named second
    by_line.sort_by_key(|(line, _, _)| *line);
    let mut out = BTreeMap::new();
    for (line, name, mut tags) in by_line {
        if let Some(first) = lines.insert(name.clone(), line) {
            return Err(TagsError::Duplicate {
                model: name,
                first,
                second: line,
            });
        }
        tags.climate.sort_unstable();
        tags.climate.dedup();
        out.insert(name, tags);
    }
    Ok(out)
}

/// The shipped tags with the entries of `vegetation-tags.toml` in `project_dir` (beside `naves.toml`) replacing
/// those of the same model or adding to them. No such file is no change.
///
/// # Errors
/// [`TagsError::File`] naming the file if its content is not acceptable, [`TagsError::Io`] if it cannot be read or
/// is larger than [`MAX_FILE_BYTES`]; an error of the shipped file (a bug) as [`read_tags`] gives it.
pub fn project_tags(project_dir: &Path) -> Result<BTreeMap<String, TreeTags>, TagsError> {
    let mut tags = read_tags(SHIPPED_TAGS)?;
    let path = project_dir.join(PROJECT_FILE);
    let io = |why: String| TagsError::Io {
        path: path.clone(),
        why,
    };
    let file = match std::fs::File::open(&path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(tags),
        Err(e) => return Err(io(e.to_string())),
    };
    // one byte more than the limit, so that a file over it is seen without reading all of it; the length is
    // checked before the bytes are decoded, so that a cut inside a character is still "too large"
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| io(e.to_string()))?;
    let wrap = |source| TagsError::File {
        path: path.clone(),
        source: Box::new(source),
    };
    if u64::try_from(bytes.len()).map_or(true, |n| n > MAX_FILE_BYTES) {
        return Err(wrap(TagsError::TooLarge {
            limit: MAX_FILE_BYTES,
        }));
    }
    let text = String::from_utf8(bytes).map_err(|e| io(e.to_string()))?;
    let own = read_tags(&text).map_err(wrap)?;
    tags.extend(own);
    Ok(tags)
}

/// The part of a model path before its file name.
fn folder_and_stem(path: &str) -> (&str, &str) {
    let (folder, file) = path.rsplit_once(['\\', '/']).unwrap_or(("", path));
    (folder, file.strip_suffix(".p3d").unwrap_or(file))
}

/// Whether the game's plant model `path` is one the tag file leaves out on purpose: a low `w` model (`_2w`), a
/// model without a species (`naked`, `town`), a `_test` or `_swamp` model, a copy of a felled tree
/// (`cutted_cut`, `cutted_stump`). They are never chosen and not reported as untagged. The list is in the header of
/// the shipped file as well.
#[must_use]
pub fn is_left_out(path: &str) -> bool {
    let (folder, stem) = folder_and_stem(path);
    let stem = stem.to_lowercase();
    let folder = folder.to_lowercase();
    let low = stem.split('_').any(|part| {
        let mut chars = part.chars();
        chars.next().is_some_and(|c| c.is_ascii_digit())
            && chars.next() == Some('w')
            && chars.next().is_none()
    });
    low || folder.split(['\\', '/']).any(|f| f.starts_with("cutted_"))
        || ["naked", "town", "test", "swamp"]
            .iter()
            .any(|word| stem.split('_').skip(1).any(|part| part == *word))
}

/// Whether the file stem of `path` names a tree, a bush or dead wood (`t_`, `b_`, `d_`) that is not left out; ground
/// cover (`c_`), plants (`p_`) and the like are not tagged.
fn is_tree_like(path: &str) -> bool {
    let (_, stem) = folder_and_stem(path);
    ["t_", "b_", "d_"].iter().any(|p| stem.starts_with(p)) && !is_left_out(path)
}

/// The archive prefix of a model path: its first two components (`dz\plants_bliss`).
fn archive_of(path: &str) -> &str {
    let mut parts = path.match_indices(['\\', '/']).map(|(at, _)| at);
    match (parts.next(), parts.next()) {
        (Some(_), Some(end)) => path.get(..end).unwrap_or(path),
        _ => path,
    }
}

/// The tags whose model the installed game has, with what is wrong with the rest.
///
/// `catalog` has the model path and the crown radius (map metres) of every plant model of the install. A tagged
/// model of an archive that has no model in the catalogue at all (a DLC that is not installed) is left out and
/// reported once for the archive as [`Rule::VegetationModelMissing`], with the number of models. A tagged model
/// that is not in the catalogue although its archive is, or whose crown radius is not a finite positive number, is
/// left out and reported by itself. A tree, bush or dead-wood model of the catalogue (a stem that starts with `t_`,
/// `b_` or `d_`, see [`is_left_out`]) without a tag is reported as [`Rule::VegetationModelUntagged`]
/// (information); it is never chosen. Paths are compared in lower case.
#[must_use]
pub fn usable(
    tags: &BTreeMap<String, TreeTags>,
    catalog: &[(String, f64)],
) -> (BTreeMap<String, TreeTags>, Vec<Violation>) {
    let mut present: BTreeMap<String, bool> = BTreeMap::new();
    for (path, radius) in catalog {
        let sized = radius.is_finite() && *radius > 0.0;
        *present.entry(path.to_lowercase()).or_insert(false) |= sized;
    }
    let archives: BTreeSet<&str> = present.keys().map(|p| archive_of(p)).collect();
    let mut out = BTreeMap::new();
    let mut violations = Vec::new();
    let mut absent: BTreeMap<&str, usize> = BTreeMap::new();
    for (model, tag) in tags {
        match present.get(model) {
            Some(true) => {
                out.insert(model.clone(), tag.clone());
            }
            Some(false) => violations.push(Violation {
                rule: Rule::VegetationModelMissing,
                at: (0.0, 0.0),
                message: format!(
                    "The tagged vegetation model {model} has no usable size in the game's files; it is not used"
                ),
            }),
            None if !archives.contains(archive_of(model)) => {
                *absent.entry(archive_of(model)).or_insert(0) += 1;
            }
            None => violations.push(Violation {
                rule: Rule::VegetationModelMissing,
                at: (0.0, 0.0),
                message: format!(
                    "The tagged vegetation model {model} is not in the game's files; it is not used"
                ),
            }),
        }
    }
    for (archive, count) in absent {
        violations.push(Violation {
            rule: Rule::VegetationModelMissing,
            at: (0.0, 0.0),
            message: format!(
                "The game's files have no plant models under {archive} (an archive or DLC that is not installed); \
                 its {count} tagged {} not used",
                if count == 1 { "model is" } else { "models are" }
            ),
        });
    }
    for path in present.keys() {
        if is_tree_like(path) && !tags.contains_key(path) {
            violations.push(Violation {
                rule: Rule::VegetationModelUntagged,
                at: (0.0, 0.0),
                message: format!(
                    "The game's plant model {path} has no entry in the vegetation tag file; it is not used"
                ),
            });
        }
    }
    (out, violations)
}
