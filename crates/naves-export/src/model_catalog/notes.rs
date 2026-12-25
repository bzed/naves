// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The warnings of the catalog: each told once, at most a few of one kind, the rest counted. The cache of
//! dayzmake-core keeps the warnings of an index with it and gives them again, so that a later start tells them
//! again; it keeps at most 100 of one name.

use std::collections::{BTreeMap, BTreeSet};

use dayzmake_core::warning::{Warning, WarningSink};

/// Most warnings of one kind that are told; the others are counted.
const TOLD: usize = 10;
/// Most different warnings that are kept. Past it a warning is counted, also when it is a repeated one.
const KEPT: usize = 10_000;

/// Collects warnings.
#[derive(Debug, Default)]
pub(super) struct Notes {
    /// The kind and the text of each warning, in the order they were raised.
    lines: Vec<(Option<String>, String)>,
    /// How many warnings of a kind are past [`KEPT`].
    past: BTreeMap<String, usize>,
    /// What `lines` holds.
    seen: BTreeSet<(Option<String>, String)>,
}

impl Notes {
    /// Adds a warning, unless it was added before.
    pub(super) fn add(&mut self, kind: Option<&str>, text: String) {
        let line = (kind.map(str::to_string), text);
        if self.seen.contains(&line) {
            return;
        }
        if self.lines.len() < KEPT {
            self.seen.insert(line.clone());
            self.lines.push(line);
        } else {
            *self.past.entry(line.0.unwrap_or_default()).or_default() += 1;
        }
    }

    /// Takes the warnings of one kind out.
    pub(super) fn take(&mut self, kind: &str) -> Notes {
        let (lines, kept) = std::mem::take(&mut self.lines)
            .into_iter()
            .partition(|(of, _)| of.as_deref() == Some(kind));
        self.lines = kept;
        Notes {
            lines,
            past: self.past.remove_entry(kind).into_iter().collect(),
            seen: BTreeSet::new(),
        }
    }

    /// Adds the warnings of `other`.
    pub(super) fn merge(&mut self, other: Notes) {
        for (kind, text) in other.lines {
            self.add(kind.as_deref(), text);
        }
        for (kind, count) in other.past {
            *self.past.entry(kind).or_default() += count;
        }
    }

    /// The warnings to tell: at most [`TOLD`] of one kind, then one line per kind with the number of the others.
    /// A warning without a kind is always told.
    pub(super) fn into_lines(self) -> Vec<String> {
        self.into_told().0
    }

    /// [`Notes::into_lines`] with the number of warnings the lines stand for: a line that counts others stands for
    /// that many.
    pub(super) fn into_told(self) -> (Vec<String>, usize) {
        let mut told: BTreeMap<String, usize> = BTreeMap::new();
        let mut more = self.past;
        let mut out = Vec::new();
        for (kind, text) in self.lines {
            if let Some(kind) = kind {
                let count = told.entry(kind.clone()).or_default();
                if *count == TOLD {
                    *more.entry(kind).or_default() += 1;
                    continue;
                }
                *count += 1;
            }
            out.push(text);
        }
        let count = out.len() + more.values().sum::<usize>();
        out.extend(
            more.into_iter()
                .map(|(kind, count)| format!("{count} more warnings [{kind}]")),
        );
        (out, count)
    }
}

impl WarningSink for Notes {
    fn warn(&mut self, warning: Warning) {
        self.add(warning.name, warning.to_string());
    }
}
