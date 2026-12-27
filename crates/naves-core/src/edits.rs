// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Hand-made edits to the roads, terrain and placed models of a map (spec 5.2).
//!
//! An edit set is a TOML file of the project. Every element it names is identified by an [`ElementId`]: an OSM
//! id for what came from OpenStreetMap, or `u<n>` for what the user drew.

pub mod apply;
pub mod ground;
pub mod ground_apply;
pub mod ids;
pub mod lines;
pub mod objects;
pub mod ops;
pub mod shape;
pub mod terrain;
pub mod ways;

use std::path::PathBuf;

pub use apply::{EditIssue, EditReport, apply_lot_edits, apply_way_edits};
pub use ground::{
    ClassSet, EdgeSet, GROUND_FILE, GroundArea, GroundEdit, GroundEdits, GroundStroke,
    NewGroundArea, NewGroundStroke,
};
pub use ground_apply::{GroundReport, apply_ground_edits};
pub use ids::{ElementId, ElementIdError, USER_ID_BASE};
pub use lines::{MAX_LISTED_WAYS, NodeIndex, SNAP_M, check_line};
pub use objects::{
    BridgeReplacement, Earthwork, HeightMode, MAX_BRIDGE_WAYS, MAX_BRIDGES, MAX_MODEL_PATH,
    MAX_MODELS, MAX_OBJECT_EDITS, NewBridge, NewModel, NewObjectEdit, ObjectAction, ObjectEdit,
    ObjectEdits, PlacedModel, Wanted, check_model_path,
};
pub use shape::{HeightSlot, TerrainIssue, TerrainReport, apply_terrain_edits, height_reference};
pub use terrain::{
    Attached, BrushTool, Height, MAX_SHAPE_POINTS, MAX_SHAPES, MAX_STROKE_POINTS, MAX_STROKES,
    NewShape, NewStroke, Shape, ShapeKind, Stage, Stroke, TerrainEdits,
};
pub use ways::{
    By, MAX_NODE_EDITS, MAX_TAG_LEN, MAX_TAGS, MAX_WAY_EDITS, MAX_WAY_NODES, NodeEdit, WayAction,
    WayEdit, WayEdits, fingerprint, fingerprint_text,
};

/// What can go wrong with an edit file.
#[derive(Debug, thiserror::Error)]
pub enum EditsError {
    /// The file cannot be read or written.
    #[error("{}: {source}", path.display())]
    Io {
        /// The file or folder.
        path: PathBuf,
        /// The cause.
        source: std::io::Error,
    },
    /// The file is not valid TOML of the expected shape.
    #[error("edit file is damaged: {0}")]
    Parse(#[from] toml::de::Error),
    /// The edits cannot be written as TOML.
    #[error("edit file cannot be written: {0}")]
    Write(#[from] toml::ser::Error),
    /// An element of the file cannot be used.
    #[error("{what}: {problem}")]
    Invalid {
        /// The element: `way u3`, `node 812`, or `file`.
        what: String,
        /// What is wrong with it.
        problem: &'static str,
    },
}
