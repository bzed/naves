// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Thread cap and build pool: keeps parallel work inside a `rayon` pool of the configured size and carries the
//! caller's tracing dispatcher to every pool thread.

use std::ffi::OsString;

use crate::build::BuildError;

/// Environment variable that overrides the default thread cap when `--threads` is not given.
pub const THREADS_ENV: &str = "NAVES_THREADS";

/// Resolves the build thread count: `asked` (`--threads`), else [`THREADS_ENV`], else half of the available cores,
/// at least 1.
///
/// # Errors
/// [`BuildError::Threads`] when `asked` is `0`, or when `NAVES_THREADS` is set to `0` or a value that is not a
/// positive integer.
pub fn threads(
    asked: Option<usize>,
    env: &dyn Fn(&str) -> Option<OsString>,
) -> Result<usize, BuildError> {
    if let Some(count) = asked {
        if count == 0 {
            return Err(BuildError::Threads(
                "--threads must be at least 1 (got 0)".to_string(),
            ));
        }
        return Ok(count);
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
        if count == 0 {
            return Err(BuildError::Threads(format!(
                "{THREADS_ENV} must be at least 1 (got 0)"
            )));
        }
        return Ok(count);
    }
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    Ok((cores / 2).max(1))
}

/// Runs `work` inside a dedicated `rayon` pool of `threads` threads, forwarding the caller's `tracing` dispatcher to
/// every worker thread so thread-local subscribers (such as [`crate::timing::SpanTimes`]) observe spans from pool
/// work.
///
/// # Errors
/// [`BuildError::Threads`] if `threads` is `0`, or [`BuildError::ThreadPool`] if the pool cannot be created.
pub fn in_pool<T: Send>(threads: usize, work: impl FnOnce() -> T + Send) -> Result<T, BuildError> {
    if threads == 0 {
        return Err(BuildError::Threads(
            "thread count must be at least 1 (got 0)".to_string(),
        ));
    }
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
