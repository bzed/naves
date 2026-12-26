// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The models of the 3D view, read on threads: what is loaded, how much memory it takes and what the next frame wants.
//!
//! Reading a model of the game is slow (an archive, a mesh, the pictures shrunk), so it happens away from the
//! window: a few threads take the models that [`ModelLibrary::want`] gives them, and [`ModelLibrary::poll`] takes in
//! what came back on the window's thread. A model is read once: one that failed keeps its box, and one that is larger
//! than the memory is remembered rather than read again and again.

use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use eframe::egui;
use naves_render::{LoadedModels, ModelMesh, ModelTexture};

use crate::gui::models::Read;

/// The memory that the loaded models may take.
pub const MEMORY: u64 = 512 * 1024 * 1024;

/// The jobs that one thread has at once.
const JOBS_PER_THREAD: usize = 2;

/// Where the models come from.
pub trait ModelSource: Send + Sync {
    /// Reads each of `jobs` and hands it to `done`, until there are no more.
    fn serve(
        &self,
        jobs: &mut dyn Iterator<Item = Arc<str>>,
        done: &mut dyn FnMut(Arc<str>, Result<ModelMesh, String>),
    );
}

impl ModelSource for Read {
    fn serve(
        &self,
        jobs: &mut dyn Iterator<Item = Arc<str>>,
        done: &mut dyn FnMut(Arc<str>, Result<ModelMesh, String>),
    ) {
        // one reader for all the jobs of this call: it keeps the headers of the archives it read
        let mut reader = self.catalog.reader();
        for path in jobs {
            let result = match reader.read(&path) {
                Ok(scene) => ModelMesh::from_scene(&scene.scene, scene.centre)
                    .map_err(|error| format!("{path}: {error}")),
                // both errors of the reader name the model in the game and mean the same: it stays a box
                Err(error) => Err(error.to_string()),
            };
            done(path, result);
        }
    }
}

/// A thread that reads models, and the jobs it has.
struct Worker {
    /// Its jobs; dropping this end lets the thread finish the model it is at and end.
    jobs: Sender<Arc<str>>,
    /// How many jobs it has now.
    busy: usize,
}

/// The models of the 3D view: the threads that read them, and what came back.
pub struct ModelLibrary {
    /// Where the models come from: the catalogue this library belongs to.
    source: Arc<dyn ModelSource>,
    /// To ask for a frame when a model is there.
    ctx: egui::Context,
    /// How many threads to start, at the first model that is wanted.
    threads: usize,
    workers: Vec<Worker>,
    /// The model each thread has, by its number.
    reading: BTreeMap<Arc<str>, usize>,
    /// The models that could not be read: they keep their box and are not tried again.
    failed: BTreeSet<Arc<str>>,
    /// What each model that was read took, so that one over the memory is not read again and again.
    sizes: BTreeMap<Arc<str>, u64>,
    /// The models that are loaded, by the path that an instance names.
    loaded: LoadedModels,
    /// The pictures of the loaded models, by the hash of a picture: equal pictures are held once.
    shared: BTreeMap<u64, Vec<Arc<ModelTexture>>>,
    /// What the threads sent, and the end of it that they clone.
    results: Receiver<(Arc<str>, Result<ModelMesh, String>)>,
    result_tx: Sender<(Arc<str>, Result<ModelMesh, String>)>,
    /// Counts the calls of [`ModelLibrary::want`].
    wanted_at: u64,
    /// When each model was wanted last: the ones that were not wanted longest go first.
    last_wanted: BTreeMap<Arc<str>, u64>,
    /// How many bytes the loaded models may take.
    memory: u64,
    /// The models that the threads were given, in that order (for tests).
    #[cfg(test)]
    asked: Vec<Arc<str>>,
}

impl ModelLibrary {
    /// A library that reads through `source`, asks `ctx` for a frame when a model is there, and keeps the loaded
    /// models within `memory` bytes. The threads start at the first model that is wanted.
    #[must_use]
    pub fn new(
        source: Arc<dyn ModelSource>,
        ctx: egui::Context,
        threads: usize,
        memory: u64,
    ) -> ModelLibrary {
        let (result_tx, results) = channel();
        ModelLibrary {
            source,
            ctx,
            threads: threads.max(1),
            workers: Vec::new(),
            reading: BTreeMap::new(),
            failed: BTreeSet::new(),
            sizes: BTreeMap::new(),
            loaded: LoadedModels::default(),
            shared: BTreeMap::new(),
            results,
            result_tx,
            wanted_at: 0,
            last_wanted: BTreeMap::new(),
            memory,
            #[cfg(test)]
            asked: Vec::new(),
        }
    }

    /// Takes in what the threads read since the last call.
    pub fn poll(&mut self) {
        let mut results = Vec::new();
        while let Some(result) = self.next() {
            results.push(result);
        }
        if results.is_empty() {
            return;
        }
        self.reindex();
        for (path, result) in results {
            match result {
                Ok(mut mesh) => {
                    let mut shared = std::mem::take(&mut self.shared);
                    mesh.share(|texture| shared_picture(&mut shared, texture));
                    self.shared = shared;
                    self.sizes.insert(Arc::clone(&path), size_of(&mesh));
                    Arc::make_mut(&mut self.loaded).insert(path, Arc::new(mesh));
                }
                Err(why) => {
                    // once: a model that is not read again has nothing to tell about later
                    tracing::warn!("the model {path} stays a box: {why}");
                    self.failed.insert(path);
                }
            }
        }
    }

    /// Reads what `wanted` names and is not here yet, nearest first, and drops the models that the memory cannot
    /// hold: what is not wanted goes first, the one that was not wanted longest before the others.
    pub fn want(&mut self, wanted: &[Arc<str>]) {
        self.wanted_at += 1;
        for path in wanted {
            self.last_wanted.insert(Arc::clone(path), self.wanted_at);
        }
        self.forget_excess(wanted);
        self.start(wanted);
        // only the loaded models and the wanted ones matter from now on
        let wanted: BTreeSet<&Arc<str>> = wanted.iter().collect();
        let loaded = &self.loaded;
        self.last_wanted
            .retain(|path, _| loaded.contains_key(path) || wanted.contains(path));
    }

    /// The models that are loaded, by the path that an instance names. The same map while nothing came or went.
    #[must_use]
    pub fn loaded(&self) -> &LoadedModels {
        &self.loaded
    }

    /// How many triangles the model at `path` has; [`None`] while it is not loaded.
    #[must_use]
    pub fn triangles(&self, path: &str) -> Option<u64> {
        self.loaded.get(path).map(|mesh| mesh.triangles())
    }

    /// Whether a thread has a model.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the view shows nothing about it; the tests wait for its end"
        )
    )]
    #[must_use]
    pub fn is_reading(&self) -> bool {
        !self.reading.is_empty()
    }

    /// The models that the threads were given, in that order (for tests).
    #[cfg(test)]
    pub fn asked(&self) -> &[Arc<str>] {
        &self.asked
    }

    /// The next result that a thread sent, when there is one; its job is done.
    fn next(&mut self) -> Option<(Arc<str>, Result<ModelMesh, String>)> {
        while let Ok((path, result)) = self.results.try_recv() {
            // a job that is not in work any more: an answer of an older library of this source
            let Some(&thread) = self.reading.get(&path) else {
                continue;
            };
            self.reading.remove(&path);
            if let Some(worker) = self.workers.get_mut(thread) {
                worker.busy = worker.busy.saturating_sub(1);
            }
            return Some((path, result));
        }
        None
    }

    /// Collects the pictures of the loaded models again, so that equal ones are held once.
    fn reindex(&mut self) {
        let mut shared: BTreeMap<u64, Vec<Arc<ModelTexture>>> = BTreeMap::new();
        for mesh in self.loaded.values() {
            for texture in mesh.textures() {
                let known = shared.entry(texture.hash()).or_default();
                if !known.iter().any(|other| other.is_same_as(texture)) {
                    known.push(Arc::clone(texture));
                }
            }
        }
        self.shared = shared;
    }

    /// The bytes of the loaded models: the geometry of each, and each picture once.
    fn loaded_bytes(&self) -> u64 {
        let mut seen = BTreeSet::new();
        let mut bytes = 0_u64;
        for mesh in self.loaded.values() {
            bytes = bytes.saturating_add(cost(mesh, &seen));
            note(mesh, &mut seen);
        }
        bytes
    }

    /// Which loaded models the memory holds: the wanted ones in their order, then the others, the one that was
    /// wanted last first.
    fn keep(&self, wanted: &[Arc<str>]) -> BTreeSet<Arc<str>> {
        let mut keep = BTreeSet::new();
        let mut seen = BTreeSet::new();
        let mut used = 0_u64;
        for path in wanted {
            let Some(mesh) = self.loaded.get(path) else {
                continue;
            };
            let bytes = cost(mesh, &seen);
            // a model that does not fit goes, and never one that fits for a model that is wanted later
            if used.saturating_add(bytes) > self.memory {
                continue;
            }
            used = used.saturating_add(bytes);
            note(mesh, &mut seen);
            keep.insert(Arc::clone(path));
        }
        let mut others: Vec<(u64, &Arc<str>)> = self
            .loaded
            .keys()
            .filter(|path| !keep.contains(*path))
            .map(|path| (self.last_wanted.get(path).copied().unwrap_or(0), path))
            .collect();
        others.sort_by(|(at, one), (other_at, other)| other_at.cmp(at).then(one.cmp(other)));
        for (_, path) in others {
            let Some(mesh) = self.loaded.get(path) else {
                continue;
            };
            let bytes = cost(mesh, &seen);
            if used.saturating_add(bytes) > self.memory {
                continue;
            }
            used = used.saturating_add(bytes);
            note(mesh, &mut seen);
            keep.insert(Arc::clone(path));
        }
        keep
    }

    /// Drops the loaded models that the memory cannot hold.
    fn forget_excess(&mut self, wanted: &[Arc<str>]) {
        let keep = self.keep(wanted);
        if self.loaded.keys().all(|path| keep.contains(path)) {
            return;
        }
        Arc::make_mut(&mut self.loaded).retain(|path, _| keep.contains(path));
        self.reindex();
    }

    /// Gives the wanted models that are not here and not too large to the threads.
    fn start(&mut self, wanted: &[Arc<str>]) {
        let used = self.loaded_bytes();
        // at the limit nothing more is read: it would only be dropped again
        if used >= self.memory {
            return;
        }
        for path in wanted {
            if self.loaded.contains_key(path)
                || self.reading.contains_key(path)
                || self.failed.contains(path)
            {
                continue;
            }
            // the size of a model that was read before says whether it can be held
            if self
                .sizes
                .get(path)
                .is_some_and(|&size| used.saturating_add(size) > self.memory)
            {
                continue;
            }
            // the threads are started when the first model is wanted, not when the window opens
            if self.workers.is_empty() {
                self.open_threads();
            }
            let Some(thread) = self.workers.iter().position(|w| w.busy < JOBS_PER_THREAD) else {
                break;
            };
            let Some(worker) = self.workers.get_mut(thread) else {
                break;
            };
            if worker.jobs.send(Arc::clone(path)).is_err() {
                continue;
            }
            worker.busy += 1;
            self.reading.insert(Arc::clone(path), thread);
            #[cfg(test)]
            self.asked.push(Arc::clone(path));
        }
    }

    /// Starts the threads, once.
    fn open_threads(&mut self) {
        if !self.workers.is_empty() {
            return;
        }
        for thread in 0..self.threads {
            let (jobs, queue) = channel::<Arc<str>>();
            let source = Arc::clone(&self.source);
            let results = self.result_tx.clone();
            let ctx = self.ctx.clone();
            let spawned = std::thread::Builder::new()
                .name(format!("naves models {}", thread + 1))
                .spawn(move || serve_models(&*source, &results, &queue, &ctx));
            if spawned.is_ok() {
                self.workers.push(Worker { jobs, busy: 0 });
            }
        }
    }
}

/// Reads the models that `queue` holds until it is closed, one at a time: a model that breaks the reader costs that
/// model, not the thread.
fn serve_models(
    source: &dyn ModelSource,
    results: &Sender<(Arc<str>, Result<ModelMesh, String>)>,
    queue: &Receiver<Arc<str>>,
    ctx: &egui::Context,
) {
    while let Ok(path) = queue.recv() {
        let mut job = std::iter::once(Arc::clone(&path));
        let mut done = |at: Arc<str>, result| {
            results.send((at, result)).ok();
        };
        let outcome = catch_unwind(AssertUnwindSafe(|| source.serve(&mut job, &mut done)));
        if outcome.is_err() {
            results
                .send((path, Err("the reader failed on it".to_string())))
                .ok();
        }
        // a model that came is a frame that is worth drawing
        ctx.request_repaint();
    }
}

/// The picture of `shared` that `texture` shows, put in there when it is new: equal pictures are one texture.
fn shared_picture(
    shared: &mut BTreeMap<u64, Vec<Arc<ModelTexture>>>,
    texture: &Arc<ModelTexture>,
) -> Arc<ModelTexture> {
    let known = shared.entry(texture.hash()).or_default();
    if let Some(other) = known.iter().find(|other| other.is_same_as(texture)) {
        return Arc::clone(other);
    }
    known.push(Arc::clone(texture));
    Arc::clone(texture)
}

/// What `mesh` takes besides the pictures that `seen` has: its geometry and the pictures that are new.
fn cost(mesh: &ModelMesh, seen: &BTreeSet<u64>) -> u64 {
    let mut bytes = mesh.geometry_bytes();
    let mut here = BTreeSet::new();
    for texture in mesh.textures() {
        if seen.contains(&texture.id()) || !here.insert(texture.id()) {
            continue;
        }
        bytes = bytes.saturating_add(texture.bytes());
    }
    bytes
}

/// Notes the pictures of `mesh` in `seen`.
fn note(mesh: &ModelMesh, seen: &mut BTreeSet<u64>) {
    for texture in mesh.textures() {
        seen.insert(texture.id());
    }
}

/// What one model takes: its geometry and each of its pictures once.
fn size_of(mesh: &ModelMesh) -> u64 {
    let mut seen = BTreeSet::new();
    let bytes = cost(mesh, &seen);
    note(mesh, &mut seen);
    bytes
}
