// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The wish that a long computation ends early. Whoever starts one keeps a clone of its [`Stop`] and asks it; the computation looks
//! at it between its steps and in its long loops. Once asked it stays asked, so whoever finds it asked may hand back an unfinished value:
//! the caller above looks as well, and throws it away.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Whether a computation is still wanted. Clones share the wish.
#[derive(Debug, Clone, Default)]
pub struct Stop(Option<Arc<AtomicBool>>);

/// A computation was asked to end before it was done.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("stopped before it was done")]
pub struct Stopped;

impl Stop {
    /// One that is never asked, the same as the default.
    pub const NEVER: Stop = Stop(None);

    /// One that can be asked.
    #[must_use]
    pub fn new() -> Stop {
        Stop(Some(Arc::default()))
    }

    /// Asks every computation that has a clone of this to end. Nothing for [`Stop::NEVER`].
    pub fn ask(&self) {
        if let Some(asked) = &self.0 {
            asked.store(true, Ordering::Relaxed);
        }
    }

    /// Whether the computation shall end.
    #[must_use]
    pub fn asked(&self) -> bool {
        self.0
            .as_ref()
            .is_some_and(|asked| asked.load(Ordering::Relaxed))
    }

    /// [`Stop::asked`] as an error, for `?`.
    ///
    /// # Errors
    ///
    /// [`Stopped`] once it was asked.
    pub fn check(&self) -> Result<(), Stopped> {
        if self.asked() { Err(Stopped) } else { Ok(()) }
    }
}
