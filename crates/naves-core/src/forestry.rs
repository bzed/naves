// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Forest objects (hunting stands, feeding places, wood piles, beetle traps and anthills) and rocks
//! (design `docs/superpowers/specs/2026-12-24-forest-objects-design.md`). So far only the models of the game
//! and how they sit on the ground; the build places nothing yet.

pub mod models;

/// Whether the forest object stage runs in a build. Off until the maintainer has seen it in the game; it needs
/// the vegetation stage.
pub const FOREST_OBJECTS_ENABLED: bool = false;

/// Whether the rock stage runs in a build. Off like [`FOREST_OBJECTS_ENABLED`]; it needs the vegetation stage.
pub const ROCKS_ENABLED: bool = false;
