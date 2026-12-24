// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Per-span timing layer (`TIME <name> calls <n> total <s> max <s>`) for measuring where a build spends its time.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use tracing::Subscriber;
use tracing::span::{Attributes, Id};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::registry::LookupSpan;

/// Clock function used by [`SpanTimes`] to read the current instant.
pub type Clock = Arc<dyn Fn() -> Instant + Send + Sync>;

/// Aggregated call count and busy durations for one span name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SpanStat {
    /// How many spans of this name were closed.
    pub calls: u64,
    /// Sum of busy (entered) durations across all closed spans.
    pub total: Duration,
    /// Longest single closed span's busy duration.
    pub max: Duration,
}

#[derive(Default)]
struct ActiveSpan {
    active: Vec<(ThreadId, Instant, usize)>,
    busy: Duration,
}

/// A [`tracing_subscriber::Layer`] that counts calls, summed busy time, and maximum call time per span name.
#[derive(Clone)]
pub struct SpanTimes {
    clock: Clock,
    stats: Arc<Mutex<BTreeMap<&'static str, SpanStat>>>,
}

impl fmt::Debug for SpanTimes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let stats = self
            .stats
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        f.debug_struct("SpanTimes")
            .field("stats", &*stats)
            .finish_non_exhaustive()
    }
}

impl Default for SpanTimes {
    fn default() -> Self {
        Self::new()
    }
}

impl SpanTimes {
    /// Creates a [`SpanTimes`] layer using [`Instant::now`].
    #[must_use]
    pub fn new() -> Self {
        Self::with_clock(Arc::new(Instant::now))
    }

    /// Creates a [`SpanTimes`] layer using the given clock (for deterministic tests).
    #[must_use]
    pub fn with_clock(clock: Clock) -> Self {
        Self {
            clock,
            stats: Arc::new(Mutex::new(BTreeMap::new())),
        }
    }

    /// Returns a snapshot of the recorded statistics keyed by span name.
    #[must_use]
    pub fn stats(&self) -> BTreeMap<&'static str, SpanStat> {
        self.stats
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Formats the recorded span timings as `TIME <name> calls <n> total <s> max <s>` lines sorted by total time
    /// descending (and by name among equals).
    #[must_use]
    pub fn table(&self) -> String {
        let stats = self
            .stats
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut rows: Vec<(&'static str, SpanStat)> =
            stats.iter().map(|(&name, &stat)| (name, stat)).collect();
        rows.sort_by(|a, b| b.1.total.cmp(&a.1.total).then_with(|| a.0.cmp(b.0)));
        rows.into_iter()
            .map(|(name, stat)| {
                format!(
                    "TIME {name} calls {} total {:.3} max {:.3}",
                    stat.calls,
                    stat.total.as_secs_f64(),
                    stat.max.as_secs_f64()
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

impl<S> Layer<S> for SpanTimes
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_new_span(&self, _attrs: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        if let Some(span) = ctx.span(id) {
            span.extensions_mut().insert(ActiveSpan::default());
        }
    }

    fn on_enter(&self, id: &Id, ctx: Context<'_, S>) {
        let now = (self.clock)();
        let tid = std::thread::current().id();
        if let Some(span) = ctx.span(id) {
            let mut ext = span.extensions_mut();
            if let Some(state) = ext.get_mut::<ActiveSpan>() {
                if let Some((_, _, depth)) = state.active.iter_mut().find(|(t, _, _)| *t == tid) {
                    *depth = depth.saturating_add(1);
                } else {
                    state.active.push((tid, now, 1));
                }
            }
        }
    }

    fn on_exit(&self, id: &Id, ctx: Context<'_, S>) {
        let now = (self.clock)();
        let tid = std::thread::current().id();
        if let Some(span) = ctx.span(id) {
            let mut ext = span.extensions_mut();
            if let Some(state) = ext.get_mut::<ActiveSpan>()
                && let Some(pos) = state.active.iter().position(|(t, _, _)| *t == tid)
                && let Some((_, start, depth)) = state.active.get_mut(pos)
            {
                *depth = depth.saturating_sub(1);
                if *depth == 0 {
                    let elapsed = now.saturating_duration_since(*start);
                    state.busy = state.busy.saturating_add(elapsed);
                    state.active.swap_remove(pos);
                }
            }
        }
    }

    fn on_close(&self, id: Id, ctx: Context<'_, S>) {
        let Some(span) = ctx.span(&id) else {
            return;
        };
        let name = span.metadata().name();
        let busy = {
            let mut ext = span.extensions_mut();
            let Some(mut state) = ext.remove::<ActiveSpan>() else {
                return;
            };
            if !state.active.is_empty() {
                let now = (self.clock)();
                for (_, start, _) in state.active.drain(..) {
                    state.busy = state
                        .busy
                        .saturating_add(now.saturating_duration_since(start));
                }
            }
            state.busy
        };
        let mut stats = self
            .stats
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let entry = stats.entry(name).or_default();
        entry.calls = entry.calls.saturating_add(1);
        entry.total = entry.total.saturating_add(busy);
        entry.max = entry.max.max(busy);
    }
}

/// Runs `f` with a default [`tracing_subscriber::Registry`] carrying a [`SpanTimes`] layer and returns both the
/// result and the collected timings.
pub fn with_timings<T>(f: impl FnOnce() -> T) -> (T, SpanTimes) {
    let timings = SpanTimes::new();
    let subscriber = tracing_subscriber::Registry::default().with(timings.clone());
    let out = tracing::subscriber::with_default(subscriber, f);
    (out, timings)
}
