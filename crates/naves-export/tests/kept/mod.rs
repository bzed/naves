// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where the world file of a build has its objects, against where the generation put them.

#![expect(
    clippy::unwrap_used,
    reason = "test helper code; failing loudly is the point"
)]
#![allow(dead_code, reason = "each test binary uses some of the helpers")]

use std::collections::BTreeSet;
use std::path::Path;

use naves_core::objects::{PlacedObject, piece_transform_tilted};
use naves_export::generate::Generated;
use naves_formats::wrp8::EditableWorld;

/// The objects of the staged world of `proj`, which the generation numbered first and in its order.
pub fn staged(proj: &Path) -> Vec<(String, [f32; 12])> {
    let bytes = std::fs::read(proj.join("build/staging/P/naves/worlds/test/test.wrp")).unwrap();
    EditableWorld::read(&mut bytes.as_slice())
        .unwrap()
        .objects
        .into_iter()
        .map(|o| (o.model, o.transform))
        .collect()
}

/// `transform` moved from the author's zero of a model to its bounding `centre`, turned and scaled with it.
pub fn to_centre(mut transform: [f32; 12], centre: [f32; 3]) -> [f32; 12] {
    let (axes, position) = transform.split_at_mut(9);
    for (row, at) in position.iter_mut().enumerate() {
        *at += axes
            .chunks(3)
            .zip(centre)
            .map(|(axis, c)| axis.get(row).copied().unwrap_or_default() * c)
            .sum::<f32>();
    }
    transform
}

/// Whether the two are the same transform to the millimetre.
pub fn same(a: [f32; 12], b: [f32; 12]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3)
}

/// Fails unless the staged world of `proj` has every object of `generated` that `wanted` picks exactly where the
/// generation put it; gives their models.
pub fn assert_kept(
    proj: &Path,
    generated: &Generated,
    wanted: impl Fn(&PlacedObject) -> bool,
) -> BTreeSet<String> {
    let world = staged(proj);
    let mut seen = BTreeSet::new();
    for ((((object, height), pitch), bank), (model, transform)) in generated
        .objects
        .iter()
        .zip(&generated.heights)
        .zip(&generated.pitches)
        .zip(&generated.banks)
        .zip(&world)
    {
        assert_eq!(model, &object.model);
        if wanted(object) {
            let expected = piece_transform_tilted(object, *height, *pitch, *bank);
            assert!(
                same(*transform, expected),
                "{model}: {transform:?}, generated {expected:?}"
            );
            seen.insert(model.clone());
        }
    }
    seen
}
