// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Thread cap and build pool: keeps parallel work inside a `rayon` pool of the configured size and carries the
//! caller's tracing dispatcher to every pool thread.

use std::ffi::OsString;

use crate::build::BuildError;

/// Environment variable that overrides the default thread cap when `--threads` is not given.
pub const THREADS_ENV: &str = "NAVES_THREADS";

/// Largest accepted thread count for `--threads`, `NAVES_THREADS`, and [`in_pool`].
pub const MAX_THREADS: usize = 1024;

fn validate_threads(source: &str, count: usize) -> Result<usize, BuildError> {
    if count == 0 {
        return Err(BuildError::Threads(format!(
            "{source} must be at least 1 (got 0)"
        )));
    }
    if count > MAX_THREADS {
        return Err(BuildError::Threads(format!(
            "{source} must be at most {MAX_THREADS} (got {count})"
        )));
    }
    Ok(count)
}

/// Resolves the build thread count: `asked` (`--threads`), else [`THREADS_ENV`], else half of the available cores,
/// at least 1.
///
/// # Errors
/// [`BuildError::Threads`] when `asked` or `NAVES_THREADS` is outside `1..=1024` or is not a positive integer.
pub fn threads(
    asked: Option<usize>,
    env: &dyn Fn(&str) -> Option<OsString>,
) -> Result<usize, BuildError> {
    if let Some(count) = asked {
        return validate_threads("--threads", count);
    }
    if let Some(raw) = env(THREADS_ENV) {
        let text = raw.to_str().ok_or_else(|| {
            BuildError::Threads(format!(
                "{THREADS_ENV} is not valid UTF-8 and not a positive integer"
            ))
        })?;
        let count = text.trim().parse::<usize>().map_err(|_| {
            BuildError::Threads(format!("{THREADS_ENV}={text:?} is not a positive integer"))
        })?;
        return validate_threads(THREADS_ENV, count);
    }
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    Ok((cores / 2).clamp(1, MAX_THREADS))
}

/// Runs `work` inside a dedicated `rayon` pool of `threads` threads, forwarding the caller's `tracing` dispatcher to
/// every worker thread so thread-local subscribers (such as [`crate::timing::SpanTimes`]) observe spans from pool
/// work.
///
/// Spans opened inside pool worker threads are roots rather than children of the caller's active span (only the
/// dispatcher is forwarded, not the span context).
///
/// # Errors
/// [`BuildError::Threads`] if `threads` is `0` or above [`MAX_THREADS`], or [`BuildError::ThreadPool`] if the pool
/// cannot be created.
pub fn in_pool<T: Send>(threads: usize, work: impl FnOnce() -> T + Send) -> Result<T, BuildError> {
    validate_threads("thread count", threads)?;
    let dispatch = tracing::dispatcher::get_default(Clone::clone);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .thread_name(|i| format!("naves-{i}"))
        .spawn_handler(move |thread| {
            let dispatch = dispatch.clone();
            let mut builder = std::thread::Builder::new();
            if let Some(name) = thread.name() {
                builder = builder.name(name.to_owned());
            }
            if let Some(stack) = thread.stack_size() {
                builder = builder.stack_size(stack);
            }
            builder.spawn(move || {
                let _guard = tracing::dispatcher::set_default(&dispatch);
                thread.run();
            })?;
            Ok(())
        })
        .build()?;
    Ok(pool.install(work))
}

/// Runs `work` inside [`in_pool`] while forwarding non-`Send` `progress` calls back to the caller's thread in order.
///
/// # Errors
/// As [`in_pool`]; panics inside `work` are resumed on the caller's thread after draining queued progress lines.
pub fn in_pool_with_progress<T: Send>(
    threads: usize,
    progress: &dyn Fn(&str),
    work: impl FnOnce(&dyn Fn(&str)) -> T + Send,
) -> Result<T, BuildError> {
    validate_threads("thread count", threads)?;
    let dispatch = tracing::dispatcher::get_default(Clone::clone);
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let tx = std::sync::Mutex::new(tx);
    std::thread::scope(|scope| {
        let handle = scope.spawn(move || {
            let _guard = tracing::dispatcher::set_default(&dispatch);
            let res = {
                let report = |line: &str| {
                    if let Ok(sender) = tx.lock() {
                        // The calling thread drains `rx` until this thread drops `tx` and returns.
                        sender.send(line.to_owned()).ok();
                    }
                };
                in_pool(threads, || work(&report))
            };
            drop(tx);
            res
        });
        for line in rx {
            progress(&line);
        }
        match handle.join() {
            Ok(res) => res,
            Err(payload) => std::panic::resume_unwind(payload),
        }
    })
}
