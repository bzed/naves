// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The library of Náves' own plant models.

use naves_export::plant_library::{LIBRARY, library_model};

#[test]
fn a_model_is_found_in_any_case() {
    for model in &LIBRARY {
        for name in [
            model.path.to_owned(),
            model.path.to_uppercase(),
            model.path.replace('\\', "/"),
        ] {
            assert_eq!(library_model(&name).unwrap(), model, "{name}");
        }
    }
    assert!(library_model("dz\\plants\\bush\\b_pinusmugo_flat.p3d").is_none());
}
