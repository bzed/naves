// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Náves core: project, DEM, projection, heightmap and generation.

pub mod bridgefit;
pub mod bridgeground;
pub mod bridgekind;
pub mod catalog;
pub mod checks;
pub mod climate;
pub mod conform;
pub mod corridor;
pub mod culvert;
pub mod dem;
pub mod dips;
pub mod editor_discovery;
pub mod edits;
pub mod features;
pub mod gridsolve;
pub mod heightmap;
pub mod ident;
pub mod imagery;
pub mod junctions;
pub mod landcover;
pub mod limits;
pub mod lot;
pub mod mcp_token;
pub mod netclean;
pub mod objects;
pub mod osm;
pub mod osmcopy;
pub mod osmdata;
pub mod osmkind;
pub mod overlay_end;
pub mod prefs;
pub mod profile;
pub mod project;
pub mod projection;
pub mod qp;
pub mod rail;
pub mod railbed;
pub mod railclear;
pub mod railgraph;
mod railswitch;
pub mod railwiden;
pub mod render;
pub mod reroute;
pub mod roadfit;
pub mod roadnet;
pub mod roadplace;
pub mod sideslope;
pub mod smooth;
pub mod surface;
pub mod validate;
pub mod water;
pub mod weather;
