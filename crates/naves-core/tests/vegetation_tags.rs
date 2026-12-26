// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The vegetation tag file: parsing, the project override and the check against the install's catalogue.

use std::fmt::Write as _;

use naves_core::climate::Climate;
use naves_core::validate::Rule;
use naves_core::vegetation::tags::{
    Kind, Leaf, MAX_FILE_BYTES, SHIPPED_TAGS, Stand, TagsError, Variant, project_tags, read_tags,
    usable,
};

const TWO: &str = r"
'dz\plants\tree\t_piceaabies_2f.p3d' = { species = 'piceaabies', leaf = 'needleleaved', kind = 'tree', size = 2, stand = 'forest', climate = ['temperate', 'cold'] }
'dz\plants\bush\b_rosacanina_1s.p3d' = { species = 'rosacanina', leaf = 'broadleaved', kind = 'bush', size = 1, stand = 'solitary', climate = ['temperate'], hedge = true }
";

#[test]
fn tags_parse() {
    let tags = read_tags(TWO).unwrap();
    assert_eq!(tags.len(), 2);
    let spruce = &tags[r"dz\plants\tree\t_piceaabies_2f.p3d"];
    assert_eq!(spruce.species, "piceaabies");
    assert_eq!(spruce.leaf, Leaf::Needleleaved);
    assert_eq!(spruce.kind, Kind::Tree);
    assert_eq!(spruce.size, 2);
    assert_eq!(spruce.stand, Stand::Forest);
    assert_eq!(spruce.climate, vec![Climate::Temperate, Climate::Cold]);
    assert_eq!(spruce.variant, None);
    assert!(!spruce.hedge && !spruce.fruit && !spruce.riparian);
    assert!(tags[r"dz\plants\bush\b_rosacanina_1s.p3d"].hedge);
}

#[test]
fn keys_are_lower_cased() {
    let tags = read_tags(
        "'DZ\\Plants\\Tree\\T_X_2f.p3d' = { species = 'x', leaf = 'broadleaved', kind = 'tree', size = 2, \
         stand = 'forest', climate = [] }",
    )
    .unwrap();
    assert!(tags.contains_key(r"dz\plants\tree\t_x_2f.p3d"));
}

#[test]
fn a_duplicate_model_is_a_parse_error() {
    let entry = "{ species = 'x', leaf = 'broadleaved', kind = 'tree', size = 2, stand = 'forest', climate = [] }";
    let text = format!("\n'dz\\a.p3d' = {entry}\n'other' = {entry}\n'DZ\\A.p3d' = {entry}\n");
    let Err(TagsError::Duplicate {
        model,
        first,
        second,
    }) = read_tags(&text)
    else {
        panic!("a duplicate must be an error");
    };
    assert_eq!(model, r"dz\a.p3d");
    assert_eq!((first, second), (2, 4));
    let message = read_tags(&text).unwrap_err().to_string();
    assert!(
        message.contains("line 2") && message.contains("line 4"),
        "{message}"
    );
}

#[test]
fn bad_entries_are_errors() {
    let bad = [
        // size outside 1..=3
        "'a' = { species = 'x', leaf = 'broadleaved', kind = 'tree', size = 4, stand = 'forest', climate = [] }",
        "'a' = { species = 'x', leaf = 'broadleaved', kind = 'tree', size = 0, stand = 'forest', climate = [] }",
        // unknown field, unknown value, missing field, empty species
        "'a' = { species = 'x', leaf = 'broadleaved', kind = 'tree', size = 2, stand = 'forest', climate = [], colour = 1 }",
        "'a' = { species = 'x', leaf = 'leafy', kind = 'tree', size = 2, stand = 'forest', climate = [] }",
        "'a' = { species = 'x', leaf = 'broadleaved', kind = 'tree', size = 2, climate = [] }",
        "'a' = { species = '', leaf = 'broadleaved', kind = 'tree', size = 2, stand = 'forest', climate = [] }",
        // a name that is empty or has a control character
        "'' = { species = 'x', leaf = 'broadleaved', kind = 'tree', size = 2, stand = 'forest', climate = [] }",
        "\"a\\u0007\" = { species = 'x', leaf = 'broadleaved', kind = 'tree', size = 2, stand = 'forest', climate = [] }",
        "not toml at all [",
    ];
    for text in bad {
        assert!(read_tags(text).is_err(), "{text}");
    }
}

#[test]
fn the_limits_hold() {
    let entry = "{ species = 'x', leaf = 'broadleaved', kind = 'tree', size = 2, stand = 'forest', climate = [] }";
    let long = format!("'{}' = {entry}", "a".repeat(257));
    assert!(read_tags(&long).is_err());
    let fits = format!("'{}' = {entry}", "a".repeat(256));
    assert!(read_tags(&fits).is_ok());
    let mut many = String::new();
    for i in 0..100_001 {
        writeln!(many, "'m{i}' = {entry}").unwrap();
    }
    assert!(matches!(read_tags(&many), Err(TagsError::TooMany { .. })));
}

#[test]
fn a_missing_model_is_skipped_and_reported() {
    let tags = read_tags(TWO).unwrap();
    let catalog = vec![(r"dz\plants\tree\t_piceaabies_2f.p3d".to_string(), 3.2)];
    let (usable, violations) = usable(&tags, &catalog);
    assert_eq!(usable.len(), 1);
    assert!(usable.contains_key(r"dz\plants\tree\t_piceaabies_2f.p3d"));
    let missing: Vec<_> = violations
        .iter()
        .filter(|v| v.rule == Rule::VegetationModelMissing)
        .collect();
    assert_eq!(missing.len(), 1);
    assert!(
        missing[0].message.contains("b_rosacanina_1s"),
        "{}",
        missing[0].message
    );
}

#[test]
fn a_model_without_a_size_is_not_usable() {
    let tags = read_tags(TWO).unwrap();
    let catalog = vec![
        (r"dz\plants\tree\t_piceaabies_2f.p3d".to_string(), f64::NAN),
        (r"dz\plants\bush\b_rosacanina_1s.p3d".to_string(), 1.5),
    ];
    let (usable, violations) = usable(&tags, &catalog);
    assert_eq!(usable.len(), 1);
    assert_eq!(
        violations
            .iter()
            .filter(|v| v.rule == Rule::VegetationModelMissing)
            .count(),
        1
    );
}

#[test]
fn an_untagged_model_is_information() {
    let tags = read_tags(TWO).unwrap();
    let catalog = vec![
        (r"dz\plants\tree\t_piceaabies_2f.p3d".to_string(), 3.2),
        (r"dz\plants\bush\b_rosacanina_1s.p3d".to_string(), 1.5),
        (r"dz\plants\tree\t_newspecies_2f.p3d".to_string(), 3.0),
        // ground cover is not a tree and is not tagged
        (r"dz\plants\clutter\c_grass.p3d".to_string(), 0.5),
    ];
    let (usable, violations) = usable(&tags, &catalog);
    assert_eq!(usable.len(), 2);
    let untagged: Vec<_> = violations
        .iter()
        .filter(|v| v.rule == Rule::VegetationModelUntagged)
        .collect();
    assert_eq!(untagged.len(), 1);
    assert!(untagged[0].message.contains("t_newspecies_2f"));
    assert_eq!(violations.len(), 1);
}

#[test]
fn the_shipped_tag_file_parses() {
    let tags = read_tags(SHIPPED_TAGS).unwrap();
    assert!(tags.len() > 300, "{}", tags.len());
    let spruce = &tags[r"dz\plants\tree\t_piceaabies_2f.p3d"];
    assert_eq!(
        (spruce.leaf, spruce.size, spruce.stand, spruce.kind),
        (Leaf::Needleleaved, 2, Stand::Forest, Kind::Tree)
    );
    let beech = &tags[r"dz\plants\tree\t_fagussylvatica_3s.p3d"];
    assert_eq!(
        (beech.leaf, beech.size, beech.stand),
        (Leaf::Broadleaved, 3, Stand::Solitary)
    );
    assert_eq!(
        tags[r"dz\plants\tree\t_piceaabies_3f_trail_r.p3d"].variant,
        Some(Variant::TrailMarker)
    );
    assert_eq!(
        tags[r"dz\plants_sakhal\winter\t_betulapendula_2f_winter.p3d"].variant,
        Some(Variant::Winter)
    );
    assert_eq!(
        tags[r"dz\plants_bliss\tree\t_fagussylvatica_2f_summer.p3d"].variant,
        Some(Variant::Summer)
    );
    assert!(tags[r"dz\plants\bush\b_corylusavellana_2s.p3d"].hedge);
    assert!(tags[r"dz\plants\tree\t_malusdomestica_2s.p3d"].fruit);
    assert!(tags[r"dz\plants\tree\t_salixalba_2s.p3d"].riparian);
    assert_eq!(
        tags[r"dz\plants\tree\d_piceaabies_stump.p3d"].kind,
        Kind::Stump
    );
    assert_eq!(tags[r"dz\plants\tree\t_piceaabies_2d.p3d"].kind, Kind::Dead);
    // a low `w` model is left out, a base model is never a variant
    assert!(!tags.contains_key(r"dz\plants\tree\t_betulapendula_2w.p3d"));
    assert_eq!(tags[r"dz\plants\tree\t_piceaabies_2f.p3d"].variant, None);
    assert_eq!(
        tags[r"dz\plants_takistan\tree\t_oleaeuropaea_2s.p3d"].climate,
        vec![Climate::Dry]
    );
    // no model path has anything but the lower-case form
    assert!(tags.keys().all(|k| *k == k.to_lowercase()));
}

#[test]
fn a_project_file_replaces_an_entry() {
    let dir = tempfile::tempdir().unwrap();
    // without a file the shipped tags are returned unchanged
    let shipped = read_tags(SHIPPED_TAGS).unwrap();
    assert_eq!(project_tags(dir.path()).unwrap(), shipped);
    std::fs::write(
        dir.path().join("vegetation-tags.toml"),
        "'dz\\plants\\tree\\t_piceaabies_2f.p3d' = { species = 'piceaabies', leaf = 'needleleaved', kind = 'tree', \
         size = 3, stand = 'solitary', climate = ['dry'], hedge = true }\n\
         'dz\\mymod\\t_mine.p3d' = { species = 'mine', leaf = 'broadleaved', kind = 'tree', size = 1, \
         stand = 'forest', climate = [] }\n",
    )
    .unwrap();
    let merged = project_tags(dir.path()).unwrap();
    assert_eq!(merged.len(), shipped.len() + 1);
    let spruce = &merged[r"dz\plants\tree\t_piceaabies_2f.p3d"];
    assert_eq!(
        (spruce.size, spruce.stand, spruce.hedge),
        (3, Stand::Solitary, true)
    );
    assert_eq!(spruce.climate, vec![Climate::Dry]);
    assert!(merged.contains_key(r"dz\mymod\t_mine.p3d"));
    // the other entries are as shipped
    assert_eq!(
        merged[r"dz\plants\tree\t_piceaabies_2s.p3d"],
        shipped[r"dz\plants\tree\t_piceaabies_2s.p3d"]
    );
}

#[test]
fn a_broken_project_file_is_an_error_naming_the_file() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("vegetation-tags.toml"), "oops [").unwrap();
    let message = project_tags(dir.path()).unwrap_err().to_string();
    assert!(message.contains("vegetation-tags.toml"), "{message}");
}

const ENTRY: &str = "{ species = 'x', leaf = 'broadleaved', kind = 'tree', size = 2, stand = 'forest', climate = [] }";

#[test]
fn an_exact_duplicate_names_both_lines() {
    let text = format!("\n'dz\\a.p3d' = {ENTRY}\n\n'dz\\a.p3d' = {ENTRY}\n");
    let error = read_tags(&text).unwrap_err();
    assert!(
        matches!(
            error,
            TagsError::Duplicate {
                first: 2,
                second: 4,
                ..
            }
        ),
        "{error:?}"
    );
}

#[test]
fn a_large_file_is_read_quickly() {
    let mut text = String::new();
    for i in 0..60_000 {
        writeln!(text, "'m{i}' = {ENTRY}").unwrap();
    }
    assert_eq!(read_tags(&text).unwrap().len(), 60_000);
}

#[test]
fn a_file_over_the_byte_limit_is_refused() {
    let text = " ".repeat(usize::try_from(MAX_FILE_BYTES).unwrap() + 1);
    assert!(matches!(read_tags(&text), Err(TagsError::TooLarge { .. })));
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("vegetation-tags.toml"), &text).unwrap();
    assert!(project_tags(dir.path()).is_err());
}

#[test]
fn models_left_out_on_purpose_are_not_reported() {
    let tags = read_tags("").unwrap();
    let left_out = [
        r"dz\plants\tree\t_betulapendula_2w.p3d",
        r"dz\plants_sakhal\winter\t_betulapendulae_2w_winter.p3d",
        r"dz\plants\tree\t_naked_1s.p3d",
        r"dz\plants\bush\b_naked_2s.p3d",
        r"dz\plants\tree\t_town_1sb.p3d",
        r"dz\plants\tree\t_fagussylvatica_3fb_test.p3d",
        r"dz\plants\tree\t_salixalba_2sb_swamp.p3d",
        r"dz\plants\tree\cutted_cut\t_fagussylvatica_2f_cut.p3d",
        r"dz\plants\tree\cutted_stump\t_fagussylvatica_2f_stump.p3d",
    ];
    let catalog: Vec<(String, f64)> = left_out.iter().map(|p| ((*p).to_string(), 2.0)).collect();
    let (_, violations) = usable(&tags, &catalog);
    assert!(violations.is_empty(), "{violations:?}");
    // a `w` inside a longer word is not a low model
    let (_, violations) = usable(&tags, &[(r"dz\plants\tree\t_x_2west.p3d".to_string(), 2.0)]);
    assert_eq!(violations.len(), 1);
}

#[test]
fn the_models_of_a_missing_archive_are_one_finding() {
    let tags = read_tags(SHIPPED_TAGS).unwrap();
    // only the base archive is installed, with one of its models
    let catalog = vec![(r"dz\plants\tree\t_piceaabies_2f.p3d".to_string(), 3.2)];
    let (_, violations) = usable(&tags, &catalog);
    let missing: Vec<&str> = violations
        .iter()
        .filter(|v| v.rule == Rule::VegetationModelMissing)
        .map(|v| v.message.as_str())
        .collect();
    for prefix in [
        r"dz\plants_bliss",
        r"dz\plants_sakhal",
        r"dz\plants_takistan",
    ] {
        let found: Vec<_> = missing.iter().filter(|m| m.contains(prefix)).collect();
        assert_eq!(found.len(), 1, "{prefix}: {found:?}");
        assert!(found[0].contains("models"), "{}", found[0]);
    }
    // the base archive is there: its other models are reported one by one
    assert!(missing.iter().any(|m| m.contains("t_piceaabies_3f.p3d")));
    assert!(missing.len() < 400);
}

#[test]
fn a_wrapped_array_is_not_a_duplicate() {
    let text = "\
'dz\\a.p3d' = { species = 'x', leaf = 'broadleaved', kind = 'tree', size = 2, stand = 'forest', climate = [
'temperate',
] }
'dz\\b.p3d' = { species = 'x', leaf = 'broadleaved', kind = 'tree', size = 2, stand = 'forest', climate = [
'temperate',
] }
";
    let tags = read_tags(text).unwrap();
    assert_eq!(tags.len(), 2);
    assert_eq!(tags[r"dz\a.p3d"].climate, vec![Climate::Temperate]);
}

#[test]
fn dotted_keys_are_not_a_duplicate() {
    let text = "\
'c'.species = 'z'
'c'.leaf = 'broadleaved'
'c'.kind = 'tree'
'c'.size = 1
'c'.stand = 'forest'
'c'.climate = []
";
    let tags = read_tags(text).unwrap();
    assert_eq!(tags["c"].species, "z");
}

#[test]
fn bare_and_indented_duplicates_name_both_lines() {
    let text = format!("bare = {ENTRY}\n\n  'x' = {ENTRY}\n  BARE = {ENTRY}\n");
    let error = read_tags(&text).unwrap_err();
    assert!(
        matches!(
            error,
            TagsError::Duplicate {
                first: 1,
                second: 4,
                ..
            }
        ),
        "{error:?}"
    );
    let text = format!("  'dz\\a.p3d' = {ENTRY}\n\t\"dz\\\\a.p3d\" = {ENTRY}\n");
    let error = read_tags(&text).unwrap_err();
    assert!(
        matches!(
            error,
            TagsError::Duplicate {
                first: 1,
                second: 2,
                ..
            }
        ),
        "{error:?}"
    );
}

#[test]
fn a_file_cut_inside_a_character_over_the_limit_is_too_large() {
    let dir = tempfile::tempdir().unwrap();
    let mut bytes = vec![b' '; usize::try_from(MAX_FILE_BYTES).unwrap()];
    bytes.extend_from_slice("ä".as_bytes()); // the read stops after its first byte, inside the character
    bytes.extend_from_slice(b"   ");
    std::fs::write(dir.path().join("vegetation-tags.toml"), &bytes).unwrap();
    let error = project_tags(dir.path()).unwrap_err();
    assert!(error.to_string().contains("larger than"), "{error}");
}

#[test]
fn one_missing_model_is_not_plural() {
    let tags = read_tags(&format!("'dz\\gone\\t_a.p3d' = {ENTRY}\n")).unwrap();
    let (_, violations) = usable(&tags, &[(r"dz\plants\clutter\c_x.p3d".to_string(), 1.0)]);
    assert_eq!(violations.len(), 1);
    assert!(
        violations[0].message.contains("its 1 tagged model is"),
        "{}",
        violations[0].message
    );
}

#[test]
fn a_typo_in_a_table_file_is_a_parse_error_not_a_duplicate() {
    let text = "\
['dz\\a.p3d']
species = 'x'
leaf = 'brodleaved'
kind = 'tree'
size = 2
stand = 'forest'
climate = []

['dz\\b.p3d']
species = 'y'
leaf = 'broadleaved'
kind = 'tree'
size = 2
stand = 'forest'
climate = []
";
    let error = read_tags(text).unwrap_err();
    assert!(matches!(error, TagsError::Parse(_)), "{error:?}");
}

#[test]
fn an_exact_bare_duplicate_names_both_lines() {
    let text = format!("bare = {ENTRY}\n\nbare = {ENTRY}\n");
    let error = read_tags(&text).unwrap_err();
    assert!(
        matches!(
            error,
            TagsError::Duplicate {
                first: 1,
                second: 3,
                ..
            }
        ),
        "{error:?}"
    );
}

#[test]
fn the_belt_mark_is_read_and_is_off_by_default() {
    let tags = read_tags(
        "'a.p3d' = { species = 'pinusmugo', leaf = 'needleleaved', kind = 'bush', size = 1, stand = 'forest', \
         climate = ['temperate'], belt = true }\n\
         'b.p3d' = { species = 'pinusmugo', leaf = 'needleleaved', kind = 'bush', size = 1, stand = 'forest', \
         climate = ['temperate'] }\n",
    )
    .unwrap();
    assert!(tags["a.p3d"].belt);
    assert!(!tags["b.p3d"].belt);
}
