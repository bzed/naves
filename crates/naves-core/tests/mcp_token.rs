// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The token that guards the editor's MCP endpoint.

use naves_core::mcp_token::Token;

#[test]
fn a_token_matches_its_own_line() {
    let t = Token::generate().unwrap();
    assert!(t.matches_line(t.to_hex().as_bytes()));
    assert_eq!(t.to_hex().len(), 64);
}

#[test]
fn a_token_rejects_other_lines() {
    let t = Token::from_hex(&"ab".repeat(32)).unwrap();
    let other = Token::from_hex(&"cd".repeat(32)).unwrap();
    let hex = t.to_hex();
    assert!(!t.matches_line(other.to_hex().as_bytes()));
    assert!(!t.matches_line(hex.to_uppercase().as_bytes()));
    assert!(!t.matches_line(&hex.as_bytes()[..63]));
    let mut long = hex.clone();
    long.push('a');
    assert!(!t.matches_line(long.as_bytes()));
    assert!(!t.matches_line(b""));
    assert!(!t.matches_line("g".repeat(64).as_bytes()));
}

#[test]
fn hex_round_trips() {
    let t = Token::generate().unwrap();
    let back = Token::from_hex(&t.to_hex()).unwrap();
    assert!(back.matches_line(t.to_hex().as_bytes()));
    assert!(Token::from_hex("xyz").is_err());
    assert!(Token::from_hex(&"A".repeat(64)).is_err());
}

#[test]
fn debug_hides_the_token() {
    let t = Token::generate().unwrap();
    assert!(!format!("{t:?}").contains(&t.to_hex()));
    assert_eq!(format!("{t:?}"), "Token(…)");
}
