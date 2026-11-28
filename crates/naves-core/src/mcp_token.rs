// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The random token that guards the editor's MCP endpoint: 32 random bytes, written as 64 lower-case hex
//! digits, sent as the first line of a connection. It is never logged, never in an error message and has no
//! `Display` or `Serialize`.

use subtle::ConstantTimeEq;

/// The environment variable that hands the token to `naves mcp --attach`.
pub const TOKEN_ENV: &str = "NAVES_MCP_TOKEN";

/// The longest token line a server reads: far more than the 64 digits, so that a longer line is refused early
/// (anything but exactly 64 hex digits is refused by [`Token::matches_line`] in any case).
pub const MAX_LINE: usize = 128;

/// Why a token could not be made.
#[derive(Debug, thiserror::Error)]
pub enum TokenError {
    /// The text is not exactly 64 lower-case hex digits.
    #[error("the token is not 64 hex digits")]
    NotHex,
    /// The operating system gave no random numbers.
    #[error("the system has no random numbers: {0}")]
    NoRandom(String),
}

/// A 32-byte secret.
#[derive(Clone)]
pub struct Token([u8; 32]);

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Token(…)")
    }
}

fn digit(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    }
}

impl Token {
    /// A new random token.
    ///
    /// # Errors
    ///
    /// The system has no random numbers.
    pub fn generate() -> Result<Self, TokenError> {
        let mut bytes = [0_u8; 32];
        getrandom::fill(&mut bytes).map_err(|e| TokenError::NoRandom(e.to_string()))?;
        Ok(Self(bytes))
    }

    /// The token as 64 lower-case hex digits.
    #[must_use]
    pub fn to_hex(&self) -> String {
        use std::fmt::Write as _;
        self.0.iter().fold(String::with_capacity(64), |mut s, b| {
            // Writing to a String cannot fail.
            let _ = write!(s, "{b:02x}");
            s
        })
    }

    /// Reads a token from 64 lower-case hex digits.
    ///
    /// # Errors
    ///
    /// The text is not exactly 64 lower-case hex digits.
    pub fn from_hex(text: &str) -> Result<Self, TokenError> {
        let bytes = Self::decode(text.as_bytes()).ok_or(TokenError::NotHex)?;
        Ok(Self(bytes))
    }

    fn decode(text: &[u8]) -> Option<[u8; 32]> {
        if text.len() != 64 {
            return None;
        }
        let mut out = [0_u8; 32];
        let (pairs, _) = text.as_chunks::<2>();
        for (byte, [hi, lo]) in out.iter_mut().zip(pairs) {
            *byte = (digit(*hi)? << 4) | digit(*lo)?;
        }
        Some(out)
    }

    /// Whether `line` (the bytes before the newline) is exactly this token, compared in constant time.
    #[must_use]
    pub fn matches_line(&self, line: &[u8]) -> bool {
        Self::decode(line).is_some_and(|other| bool::from(other.ct_eq(&self.0)))
    }
}
