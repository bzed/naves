// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Náves 3D view: the camera (and later the terrain renderer).
mod camera;
mod terrain;
pub use camera::{Camera, CameraInput, Ground, Ray};
pub use terrain::{Terrain, TileDraw, TileMesh};
