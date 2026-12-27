// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The models of the 3D view, read on threads: what is loaded, how much memory it takes and what the next frame wants.
//!
//! Reading a model of the game is slow (an archive, a mesh, the pictures shrunk), so it happens away from the
//! window: a few threads take the models that [`ModelLibrary::want`] gives them, and [`ModelLibrary::poll`] takes in
//! what came back on the window's thread. A model is read once: one that failed keeps its box, and one that is larger
//! than the memory is remembered rather than read again and again.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use eframe::egui;
use naves_render::{LoadedModels, MeshError, ModelMesh, ModelTexture};

use crate::gui::models::Read;

/// The memory that the models that are loaded may take. What the threads have read and nobody took yet comes on top,
/// at most [`JOBS_PER_THREAD`] models for each thread.
pub const MEMORY: u64 = 512 * 1024 * 1024;

/// The jobs that one thread has at once.
const JOBS_PER_THREAD: usize = 2;

/// Why a model stays a box, and how loud the log says it.
#[derive(Debug)]
pub enum Refusal {
    /// Nothing of the model is drawn, as of the surface of a river or of a lake: that is ordinary, so the log says it
    /// at debug level only.
    Invisible(String),
    /// The model cannot be read, or it is damaged: one warning for it.
    Unreadable(String),
}

impl Refusal {
    /// Whether the log says it as a warning rather than at debug level.
    fn is_loud(&self) -> bool {
        matches!(self, Refusal::Unreadable(_))
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Invisible(why) | Refusal::Unreadable(why) => write!(f, "{why}"),
        }
    }
}

/// What a thread sent about a model it took from its queue.
enum Reading {
    /// The model, or why it keeps its box.
    Read(Result<ModelMesh, Refusal>),
    /// The models are off, or the library is gone: the model was handed back without being read.
    Resting,
}

/// Where the models come from.
pub trait ModelSource: Send + Sync {
    /// Reads each of `jobs` and hands it to `done`, until there are no more.
    fn serve(
        &self,
        jobs: &mut dyn Iterator<Item = Arc<str>>,
        done: &mut dyn FnMut(Arc<str>, Result<ModelMesh, Refusal>),
    );
}

impl ModelSource for Read {
    fn serve(
        &self,
        jobs: &mut dyn Iterator<Item = Arc<str>>,
        done: &mut dyn FnMut(Arc<str>, Result<ModelMesh, Refusal>),
    ) {
        // one reader for all the jobs of this call: it keeps the headers of the archives it read
        let mut reader = self.catalog.reader();
        for path in jobs {
            let result = match reader.read(&path) {
                Ok(scene) => match ModelMesh::from_scene(&scene.scene, scene.centre) {
                    Ok(mesh) => Ok(mesh),
                    // a model that nobody can see keeps its box like one that does not read, and quietly
                    Err(error) => {
                        let why = format!("{path}: {error}");
                        Err(match error {
                            MeshError::Invisible => Refusal::Invisible(why),
                            _ => Refusal::Unreadable(why),
                        })
                    }
                },
                // both errors of the reader name the model in the game and mean the same: it stays a box
                Err(error) => Err(Refusal::Unreadable(error.to_string())),
            };
            done(path, result);
        }
    }
}

/// What one model takes: the bytes of its geometry and the bytes of each of its pictures, by the hash of the picture.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Footprint {
    /// The bytes of the vertices and of the indices.
    geometry: u64,
    /// The bytes of each picture it shows, by the hash of the picture.
    pictures: BTreeMap<u64, u64>,
}

impl Footprint {
    /// What `mesh` takes, with each of its pictures once.
    fn of(mesh: &ModelMesh) -> Footprint {
        let mut pictures = BTreeMap::new();
        for texture in mesh.textures() {
            pictures
                .entry(texture.hash())
                .or_insert_with(|| texture.bytes());
        }
        Footprint {
            geometry: mesh.geometry_bytes(),
            pictures,
        }
    }

    /// What it takes besides the pictures that `seen` has.
    fn cost(&self, seen: &BTreeSet<u64>) -> u64 {
        let mut bytes = self.geometry;
        for (hash, size) in &self.pictures {
            if !seen.contains(hash) {
                bytes = bytes.saturating_add(*size);
            }
        }
        bytes
    }
}

/// What a walk over the wanted models plans: the models that the memory holds there, and what they take together.
#[derive(Default)]
struct Plan {
    /// The models that the memory holds, in the order of the walk.
    models: BTreeSet<Arc<str>>,
    /// Their geometry and each of their pictures once.
    bytes: u64,
    /// The pictures that they show.
    pictures: BTreeSet<u64>,
}

/// A thread that reads models, and the jobs it has.
struct Worker {
    /// Its jobs; dropping this end lets the thread finish the model it is at and end.
    jobs: Sender<Arc<str>>,
    /// How many jobs it has now.
    busy: usize,
    /// Whether the thread is gone: its queue has no reader any more, and nothing sent to it would be read.
    closed: bool,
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
    /// What each model that was read takes, so that the walk over the wanted ones knows what fits.
    sizes: BTreeMap<Arc<str>, Footprint>,
    /// Whether the models are off: the threads hand back what they take instead of reading it.
    resting: Arc<AtomicBool>,
    /// The models that are loaded, by the path that an instance names.
    loaded: LoadedModels,
    /// The pictures of the loaded models, by the hash of a picture: equal pictures are held once.
    shared: BTreeMap<u64, Vec<Arc<ModelTexture>>>,
    /// What the threads sent, and the end of it that they clone.
    results: Receiver<(Arc<str>, Reading)>,
    result_tx: Sender<(Arc<str>, Reading)>,
    /// Counts the calls of [`ModelLibrary::want`].
    wanted_at: u64,
    /// When each model was wanted last: the ones that were not wanted longest go first.
    last_wanted: BTreeMap<Arc<str>, u64>,
    /// How many bytes the loaded models may take.
    memory: u64,
    /// Whether the threads were asked to start: one that cannot be started is not tried again every frame.
    opened: bool,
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
            resting: Arc::new(AtomicBool::new(false)),
            loaded: LoadedModels::default(),
            shared: BTreeMap::new(),
            results,
            result_tx,
            wanted_at: 0,
            last_wanted: BTreeMap::new(),
            memory,
            opened: false,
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
        for (path, reading) in results {
            let Reading::Read(result) = reading else {
                // handed back, not read: it is asked for again when it is wanted again
                continue;
            };
            match result {
                Ok(mut mesh) => {
                    let mut shared = std::mem::take(&mut self.shared);
                    mesh.share(|texture| shared_picture(&mut shared, texture));
                    self.shared = shared;
                    self.sizes.insert(Arc::clone(&path), Footprint::of(&mesh));
                    Arc::make_mut(&mut self.loaded).insert(path, Arc::new(mesh));
                }
                Err(refusal) => {
                    // once: a model that is not read again has nothing to tell about later
                    if refusal.is_loud() {
                        tracing::warn!("the model {path} stays a box: {refusal}");
                    } else {
                        tracing::debug!("the model {path} stays a box: {refusal}");
                    }
                    self.failed.insert(path);
                }
            }
        }
    }

    /// Reads what `wanted` names and is not here yet, nearest first, and drops the models that the memory cannot
    /// hold: what is not wanted goes first, the one that was not wanted longest before the others.
    pub fn want(&mut self, wanted: &[Arc<str>]) {
        self.resting.store(false, Ordering::Relaxed);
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

    /// Reads no model until [`ModelLibrary::want`] is called again: what the threads still have in their queues is
    /// handed back instead of read, and what is loaded stays as far as the memory holds it.
    pub fn rest(&mut self) {
        self.resting.store(true, Ordering::Relaxed);
        // a model that a thread was at when the models went off still comes
        self.forget_excess(&[]);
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

    /// The next result that a thread sent, when there is one; its job is done, read or handed back.
    fn next(&mut self) -> Option<(Arc<str>, Reading)> {
        while let Ok((path, result)) = self.results.try_recv() {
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
                if !known
                    .iter()
                    .any(|other| Arc::ptr_eq(other, texture) || other.is_same_as(texture))
                {
                    known.push(Arc::clone(texture));
                }
            }
        }
        self.shared = shared;
    }

    /// One walk over the wanted models, in their order: which of them the memory holds, and what they take. [`start`]
    /// reads the planned ones that are not here and [`keep`] holds the loaded ones of them, so that the two cannot
    /// disagree: no model is read for a place that another one takes, and none stays out that fits.
    ///
    /// [`start`]: ModelLibrary::start
    /// [`keep`]: ModelLibrary::keep
    fn plan(&self, wanted: &[Arc<str>]) -> Plan {
        let mut plan = Plan::default();
        for path in wanted {
            // a model that failed keeps its box and no room: its size from before is not a place for it
            if self.failed.contains(path) {
                continue;
            }
            let Some(taken) = self.sizes.get(path) else {
                // its size is known once it is read: until then it takes no room, and it is read while there is room
                if plan.bytes < self.memory {
                    plan.models.insert(Arc::clone(path));
                }
                continue;
            };
            let cost = taken.cost(&plan.pictures);
            // a model that does not fit in what is left is skipped, and never one that fits for it
            if plan.bytes.saturating_add(cost) > self.memory {
                continue;
            }
            plan.bytes = plan.bytes.saturating_add(cost);
            plan.pictures.extend(taken.pictures.keys().copied());
            plan.models.insert(Arc::clone(path));
        }
        plan
    }

    /// Which loaded models the memory holds: the planned ones, then the others while there is room, the ones that were
    /// wanted last first, so that the one that was wanted longest ago goes first.
    fn keep(&self, wanted: &[Arc<str>]) -> BTreeSet<Arc<str>> {
        let plan = self.plan(wanted);
        let mut keep: BTreeSet<Arc<str>> = plan
            .models
            .iter()
            .filter(|path| self.loaded.contains_key(*path))
            .cloned()
            .collect();
        let mut used = plan.bytes;
        let mut seen = plan.pictures;
        let mut others: Vec<(u64, &Arc<str>)> = self
            .loaded
            .keys()
            .filter(|path| !plan.models.contains(*path))
            .map(|path| (self.last_wanted.get(path).copied().unwrap_or(0), path))
            .collect();
        others.sort_by(|(at, one), (other_at, other)| other_at.cmp(at).then(one.cmp(other)));
        for (_, path) in others {
            let Some(taken) = self.sizes.get(path) else {
                continue;
            };
            let cost = taken.cost(&seen);
            if used.saturating_add(cost) > self.memory {
                continue;
            }
            used = used.saturating_add(cost);
            seen.extend(taken.pictures.keys().copied());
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

    /// Gives the wanted models that the memory plans for and that are not here to the threads, nearest first.
    fn start(&mut self, wanted: &[Arc<str>]) {
        let planned = self.plan(wanted).models;
        for path in wanted {
            if !planned.contains(path)
                || self.loaded.contains_key(path)
                || self.reading.contains_key(path)
                || self.failed.contains(path)
            {
                continue;
            }
            // the threads are started when the first model is wanted, not when the window opens
            if self.workers.is_empty() {
                self.open_threads();
            }
            // a thread whose queue no reader serves takes nothing: the model goes to the one after it
            loop {
                let Some(thread) = self.thread_for_a_job() else {
                    return;
                };
                let sent = match self.workers.get_mut(thread) {
                    Some(worker) => worker.jobs.send(Arc::clone(path)).is_ok(),
                    None => false,
                };
                if sent {
                    if let Some(worker) = self.workers.get_mut(thread) {
                        worker.busy += 1;
                    }
                    self.reading.insert(Arc::clone(path), thread);
                    #[cfg(test)]
                    self.asked.push(Arc::clone(path));
                    break;
                }
                self.close(thread);
            }
        }
    }

    /// The thread with the fewest jobs that has room for one, out of those that are still there: the near models do
    /// not wait behind one another, and none is given to a thread that is gone.
    fn thread_for_a_job(&self) -> Option<usize> {
        self.workers
            .iter()
            .enumerate()
            .filter(|(_, worker)| !worker.closed && worker.busy < JOBS_PER_THREAD)
            .min_by_key(|(_, worker)| worker.busy)
            .map(|(thread, _)| thread)
    }

    /// Takes a thread that is gone out of the choice, and gives up the models that were given to it: no answer comes
    /// for them. The numbers of the other threads stay as they are, and `reading` keeps them.
    fn close(&mut self, thread: usize) {
        if let Some(worker) = self.workers.get_mut(thread) {
            worker.closed = true;
            worker.busy = 0;
        }
        let lost: Vec<Arc<str>> = self
            .reading
            .iter()
            .filter(|(_, at)| **at == thread)
            .map(|(path, _)| Arc::clone(path))
            .collect();
        for path in lost {
            self.reading.remove(&path);
            // once: the model keeps its box, and it is not read again by this library
            tracing::warn!("no reader is left for the model {path}: it stays a box");
            self.failed.insert(path);
        }
    }

    /// Starts the threads, once: one that cannot be started is told, and not tried again in every frame.
    fn open_threads(&mut self) {
        if self.opened {
            return;
        }
        self.opened = true;
        for thread in 0..self.threads {
            let (jobs, queue) = channel::<Arc<str>>();
            let source = Arc::clone(&self.source);
            let results = self.result_tx.clone();
            let resting = Arc::clone(&self.resting);
            let ctx = self.ctx.clone();
            let spawned = std::thread::Builder::new()
                .name(format!("naves models {}", thread + 1))
                .spawn(move || serve_models(&*source, &results, &queue, &resting, &ctx));
            match spawned {
                Ok(_) => self.workers.push(Worker {
                    jobs,
                    busy: 0,
                    closed: false,
                }),
                Err(why) => {
                    tracing::warn!(
                        "a thread that reads the models of the 3D view is not there: {why}"
                    );
                }
            }
        }
    }
}

impl Drop for ModelLibrary {
    fn drop(&mut self) {
        // an old catalogue's threads read at most the one model each is at, and hand the rest of their queues back
        self.resting.store(true, Ordering::Relaxed);
    }
}

/// The models that a thread takes from its queue: the one it takes is remembered, so that a panic costs only it.
struct Jobs<'a> {
    /// The queue of the thread; it ends when the library is dropped.
    queue: &'a Receiver<Arc<str>>,
    /// Whether the models are off, in which case what it takes is handed back instead of read.
    resting: &'a AtomicBool,
    /// The model that was taken while the models are off, to be handed back.
    back: Option<Arc<str>>,
    /// The model that the reader is at.
    at: Rc<RefCell<Option<Arc<str>>>>,
    /// The model that the reader answered last.
    answered: Rc<RefCell<Option<Arc<str>>>>,
    /// Whether the queue is closed, which is the end of this thread's work.
    ended: bool,
}

impl Iterator for Jobs<'_> {
    type Item = Arc<str>;

    fn next(&mut self) -> Option<Arc<str>> {
        let Ok(path) = self.queue.recv() else {
            self.ended = true;
            return None;
        };
        if self.resting.load(Ordering::Relaxed) {
            // no model is read while the boxes are wanted: the path goes back to the library, and it is not the one
            // this reader is at, so a later failure is not blamed on it
            self.back = Some(path);
            return None;
        }
        *self.at.borrow_mut() = Some(Arc::clone(&path));
        // a model that is taken again is not the one that was answered before: a panic on it is a failure of its own
        *self.answered.borrow_mut() = None;
        Some(path)
    }
}

/// Reads the models of `queue` until it is closed, and starts again when the reader panics on one: one reader for all
/// the models of a thread, so that the headers of an archive are read once for them.
fn serve_models(
    source: &dyn ModelSource,
    results: &Sender<(Arc<str>, Reading)>,
    queue: &Receiver<Arc<str>>,
    resting: &AtomicBool,
    ctx: &egui::Context,
) {
    let at: Rc<RefCell<Option<Arc<str>>>> = Rc::new(RefCell::new(None));
    let answered: Rc<RefCell<Option<Arc<str>>>> = Rc::new(RefCell::new(None));
    loop {
        *at.borrow_mut() = None;
        *answered.borrow_mut() = None;
        let mut jobs = Jobs {
            queue,
            resting,
            back: None,
            at: Rc::clone(&at),
            answered: Rc::clone(&answered),
            ended: false,
        };
        let given = Rc::clone(&answered);
        let mut done = |path: Arc<str>, result| {
            *given.borrow_mut() = Some(Arc::clone(&path));
            results.send((path, Reading::Read(result))).ok();
            // a model that came is a frame that is worth drawing
            ctx.request_repaint();
        };
        let outcome = catch_unwind(AssertUnwindSafe(|| source.serve(&mut jobs, &mut done)));
        if let Some(path) = jobs.back.take() {
            // the models are off, or the library is gone: the path goes back, unread, and the thread waits for the next
            results.send((path, Reading::Resting)).ok();
            // the models may be on again by now, and only a frame asks for the path again
            ctx.request_repaint();
            continue;
        }
        if outcome.is_ok() {
            if !jobs.ended {
                // a reader that stops with models left would be started again and again over the same queue
                tracing::warn!("a reader of the models stopped before its queue was empty");
            }
            return;
        }
        // the reader gave up on one model: that one keeps its box, and the rest of the queue is read
        let Some(path) = at.borrow_mut().take() else {
            tracing::warn!("a reader of the models failed without a model");
            return;
        };
        if answered
            .borrow()
            .as_ref()
            .is_some_and(|done| **done == *path)
        {
            continue;
        }
        results
            .send((
                path,
                Reading::Read(Err(Refusal::Unreadable(
                    "the reader failed on it".to_string(),
                ))),
            ))
            .ok();
        ctx.request_repaint();
    }
}

/// The picture of `shared` that `texture` shows, put in there when it is new: equal pictures are one texture.
fn shared_picture(
    shared: &mut BTreeMap<u64, Vec<Arc<ModelTexture>>>,
    texture: &Arc<ModelTexture>,
) -> Arc<ModelTexture> {
    let known = shared.entry(texture.hash()).or_default();
    if let Some(other) = known
        .iter()
        .find(|other| Arc::ptr_eq(other, texture) || other.is_same_as(texture))
    {
        return Arc::clone(other);
    }
    known.push(Arc::clone(texture));
    Arc::clone(texture)
}
