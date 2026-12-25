// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The general models of the browser and the list made of them.
//!
//! Every model of the game, the chosen mods and our plant library comes from [`ModelCatalog`]; the road pieces,
//! junctions and bridges keep the items of the road catalogue. There are more than ten thousand general models, so their items are made
//! once, when the catalogue is read ([`items_of`]), and what the list shows is kept until something it depends on
//! changes ([`Found`], [`Rows`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use eframe::egui;
use naves_core::catalog::{PieceCatalog, model_key, model_outline};
use naves_export::build::has_own_origin;
use naves_export::model_catalog::{Category, ModelCatalog, ModelInfo, ModelSource};
use naves_export::plant_library::LIBRARY_NAME;

use super::NavesApp;
use super::edit;
use super::levels::{self, Level, roads::model_name};
use super::palette::{
    ItemKind, ItemSource, PaletteItem, Scope, Thumbnail, filter, in_scope, kinds_of, list_order,
    search_rank,
};
use super::palette_list::{self, IndexEntry, ListRow};
use super::shortcuts::ToolId;
use super::theme::tokens;
use super::worker::{LoadModels, ModelJob, ModelsError, load_models};

/// The start of the id of a model item.
pub(crate) const MODEL_ID: &str = "model.";
/// The most characters of a mod's name that a chip shows.
const MOD_NAME_CHARS: usize = 14;
/// The most characters of the bracket at the end of a mod's name that a chip keeps.
const TAIL_CHARS: usize = 5;
/// The most classes the hover text names, and the most characters of a description it shows.
const HOVER_CLASSES: usize = 8;
const HOVER_DESCRIPTION_CHARS: usize = 300;
/// The most warnings the hover text of the warning line shows.
const HOVER_WARNINGS: usize = 20;

/// What the browser knows about a model besides what a row of any item has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelMeta {
    /// The chip it belongs to.
    pub category: Category,
    /// The size as the row shows it; `None` for a road item, which shows its length.
    pub size: Option<String>,
    /// The mod it comes from.
    pub mod_name: Option<String>,
    /// The path of the model.
    pub path: String,
    /// The classes that use it.
    pub classes: Vec<String>,
    /// The in-game description, cut to what the hover text shows.
    pub description: Option<String>,
}

/// The class a world object of the model has: a `Land_` class if one uses it, else the first.
fn class_of(model: &ModelInfo) -> Option<&str> {
    model
        .classes
        .iter()
        .find(|c| c.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("land_")))
        .or_else(|| model.classes.first())
        .map(String::as_str)
}

/// `length` × `width` in metres: whole metres, one decimal when the whole model is small or a side is under 1 m.
fn size_text(length: f32, width: f32) -> String {
    let small = length.max(width) < 10.0;
    let side = |v: f32| {
        if small || v < 1.0 {
            format!("{v:.1}")
        } else {
            format!("{v:.0}")
        }
    };
    format!("{}×{} m", side(length), side(width))
}

/// A folder name as a heading: `_` as a space, the first letter in upper case.
fn heading(folder: &str) -> String {
    let mut chars = folder.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect::<String>())
        .unwrap_or_default()
        .replace('_', " ")
}

/// The name of a category as its chip and its groups say it.
#[must_use]
pub fn category_name(category: &Category) -> String {
    match category {
        Category::Roads => "Roads".to_string(),
        Category::Buildings => "Buildings".to_string(),
        Category::Plants => "Plants".to_string(),
        Category::Props => "Props".to_string(),
        Category::Military => "Military".to_string(),
        Category::Water => "Water".to_string(),
        Category::Rail => "Rail".to_string(),
        Category::Mod(name) => name.clone(),
    }
}

/// The group of a model: its category (or mod) and the folder below it, so that no two categories share a group.
/// The folder of a model of the game is the one below `structures`, `plants` or `water`, else the first below `dz`
/// without a map's suffix; the folder of a mod model is the one the file is in. Our own plants are one group of the
/// category Plants.
fn group_of(model: &ModelInfo) -> String {
    if model.source == ModelSource::Library {
        return format!("{}: {LIBRARY_NAME}", category_name(&model.category));
    }
    let mut folders: Vec<&str> = model.path.split('\\').collect();
    folders.pop(); // the file
    let name = category_name(&model.category);
    // a mod may be named like a category; group names are what folding and counting go by
    let label = if matches!(model.category, Category::Mod(_)) {
        format!("Mod: {name}")
    } else {
        name.clone()
    };
    let folder = if matches!(model.category, Category::Mod(_)) {
        folders.iter().skip(1).last().map(|f| heading(f))
    } else {
        let mut below = folders.iter().skip_while(|f| f.eq_ignore_ascii_case("dz"));
        below.next().map(|top| {
            let base = top.split('_').next().unwrap_or(top);
            match below.next() {
                Some(next) if matches!(base, "structures" | "plants" | "water") => heading(next),
                _ => heading(base),
            }
        })
    };
    match folder {
        Some(folder) if folder != name => format!("{label}: {folder}"),
        _ if matches!(model.category, Category::Mod(_)) => label,
        _ => format!("{label}: Other"),
    }
}

/// What a model's hover text and search need.
fn meta_of(model: &ModelInfo, category: Category, size: Option<String>) -> Arc<ModelMeta> {
    Arc::new(ModelMeta {
        category,
        size,
        mod_name: match &model.source {
            ModelSource::Game | ModelSource::Library => None,
            ModelSource::Mod { name, .. } => Some(name.clone()),
        },
        path: model.path.clone(),
        classes: model.classes.clone(),
        description: model
            .description
            .as_ref()
            .map(|d| d.chars().take(HOVER_DESCRIPTION_CHARS).collect()),
    })
}

/// The item of a general model.
fn item_of(model: &ModelInfo) -> PaletteItem {
    let [width, _, length] = model.bounds.size();
    let outline = model_outline(f64::from(length), f64::from(width))
        .unwrap_or_default()
        .iter()
        .map(|&(x, y)| {
            #[expect(clippy::cast_possible_truncation, reason = "metres of a thumbnail")]
            let point = (x as f32, y as f32);
            point
        })
        .collect();
    let stem = model_name(&model.path);
    let class = class_of(model);
    PaletteItem {
        id: format!("{MODEL_ID}{}", model.path),
        name: model.display_name.clone().unwrap_or_else(|| stem.clone()),
        group: group_of(model),
        thumbnail: Thumbnail::Footprint { outline },
        kind: ItemKind::Model,
        default_tool: ToolId::ADD,
        source: match model.source {
            ModelSource::Game => ItemSource::Game,
            ModelSource::Mod { .. } => ItemSource::Mod,
            ModelSource::Library => ItemSource::Library,
        },
        fits: vec![Level::Objects],
        size_m: Some(f64::from(length)),
        detail: Some(class.map_or_else(|| format!("{stem}.p3d"), str::to_string)),
        tags: Vec::new(),
        meta: Some(meta_of(
            model,
            model.category.clone(),
            Some(size_text(length, width)),
        )),
    }
}

/// An item for every model of `catalog`, ordered by category, group and name.
#[must_use]
pub fn items_of(catalog: &ModelCatalog) -> Vec<Arc<PaletteItem>> {
    let mut items: Vec<PaletteItem> = catalog.models().iter().map(item_of).collect();
    items.sort_by_cached_key(|i| {
        (
            i.meta.as_ref().map(|m| m.category.clone()),
            i.group.clone(),
            i.name.to_lowercase(),
            i.id.clone(),
        )
    });
    items.into_iter().map(Arc::new).collect()
}

/// The road catalogue's items, with what the general catalogue knows about the same models.
fn road_items(catalog: &PieceCatalog, general: Option<&ModelCatalog>) -> Vec<PaletteItem> {
    with_model_meta(levels::roads::catalog_items(catalog), general)
}

/// The road items an agent searches, one for every `(path, group)` of `entries`. A model that the editor's road
/// items list (pieces, junctions, bridges) is that item, with its name; any other (a railway or water piece, a panel)
/// has the in-game name, else the file name. Both get the classes and description of `general`.
pub(crate) fn agent_road_items(
    catalog: &PieceCatalog,
    entries: &[(String, String)],
    general: Option<&ModelCatalog>,
) -> Vec<PaletteItem> {
    let mut named: BTreeMap<String, PaletteItem> = levels::roads::catalog_items(catalog)
        .into_iter()
        .map(|item| (item.id.clone(), item))
        .collect();
    let items = entries
        .iter()
        .filter_map(|(path, group)| {
            let id = format!("{MODEL_ID}{path}");
            if let Some(item) = named.remove(&id) {
                return Some(item);
            }
            // a railway or water piece or a panel; its size does not count here
            let mut item = levels::roads::model_item(path, group, 1.0, 1.0)?;
            item.name = general
                .and_then(|general| general.model(path))
                .and_then(|model| model.display_name.clone())
                .unwrap_or_else(|| model_name(path));
            item.detail = Some(model_name(path));
            Some(item)
        })
        .collect();
    with_model_meta(items, general)
}

/// `items` with what the general catalogue knows about their models.
fn with_model_meta(
    mut items: Vec<PaletteItem>,
    general: Option<&ModelCatalog>,
) -> Vec<PaletteItem> {
    for item in &mut items {
        let Some(path) = item.id.strip_prefix(MODEL_ID) else {
            continue;
        };
        let path = path.to_string();
        let found = general.and_then(|general| general.model(&path));
        item.meta = Some(match found {
            Some(model) => {
                if let Some(class) = class_of(model) {
                    item.detail = Some(class.to_string());
                }
                meta_of(model, Category::Roads, None)
            }
            None => Arc::new(ModelMeta {
                category: Category::Roads,
                size: None,
                mod_name: None,
                path,
                classes: Vec::new(),
                description: None,
            }),
        });
    }
    items
}

/// What a read of the general catalogue gives.
pub struct Read {
    /// The catalogue.
    pub catalog: ModelCatalog,
    /// Its items, see [`items_of`].
    pub items: Vec<Arc<PaletteItem>>,
}

/// Why the general catalogue cannot be searched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ModelsState {
    /// It is being read.
    Reading,
    /// The read failed.
    Failed(String),
}

/// The state of the general catalogue.
enum State {
    /// The first read starts at the next poll, when the settings and the Steam folders are in place.
    Pending,
    /// `again`: the settings changed during the read, so its result is dropped and the next one starts.
    Loading {
        job: ModelJob,
        again: bool,
    },
    Ready(Arc<Read>),
    Failed(ModelsError),
}

/// The items the browser holds, made when a catalogue arrives.
#[derive(Default)]
struct Listing {
    /// The road items.
    road: Vec<PaletteItem>,
    /// The general models that are not road items.
    general: Vec<Arc<PaletteItem>>,
    /// Where each of `general` is, by id.
    at: BTreeMap<String, usize>,
    /// The categories the models have.
    categories: BTreeSet<Category>,
    /// The groups of `general`.
    groups: BTreeSet<String>,
    /// Counts the changes.
    serial: u64,
}

/// What [`Found`] depends on.
#[derive(Debug, PartialEq)]
struct FoundKey {
    level: Level,
    scope: Scope,
    chip: Option<Category>,
    query: String,
    listing: u64,
    small: Arc<Vec<PaletteItem>>,
}

/// What the list shows, before folding: the items of the scope and the chip that match the search.
pub struct Found {
    key: FoundKey,
    serial: u64,
    /// The items, in list order.
    pub items: Vec<Arc<PaletteItem>>,
    /// How many items the scope lists, whatever the chip and the search hide.
    pub listed: usize,
    /// The items of each group, whatever the search hides.
    pub totals: BTreeMap<String, usize>,
    /// The kind tags of each group of what was found.
    pub kinds: BTreeMap<String, Vec<&'static str>>,
}

/// What [`Rows`] depends on.
#[derive(Debug, PartialEq)]
pub struct RowsKey {
    found: u64,
    folded: BTreeSet<String>,
    filters: BTreeMap<String, BTreeSet<&'static str>>,
    recent: Vec<String>,
    chip_width: u32,
}

/// The rows of the list and what drawing them needs.
pub struct Rows {
    key: RowsKey,
    /// The rows, top to bottom.
    pub list: Vec<ListRow>,
    /// The top of each row and the height of them all.
    pub offsets: Vec<f32>,
    /// The stops of the group index.
    pub entries: Vec<IndexEntry>,
    /// The rows that are headers.
    pub headers: Vec<usize>,
}

/// How often the list was made: for the tests of its cost.
#[cfg(test)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    /// The items of the catalogues were put together.
    pub listings: usize,
    /// The list was scoped and filtered.
    pub lists: usize,
    /// The general catalogue was searched.
    pub searches: usize,
}

/// The general catalogue, the items made of the catalogues and the list that is kept.
pub struct Browser {
    state: State,
    loader: LoadModels,
    listing: Listing,
    found: Option<Arc<Found>>,
    rows: Option<Arc<Rows>>,
    serial: u64,
    #[cfg(test)]
    counts: Counts,
}

impl Default for Browser {
    fn default() -> Self {
        Self {
            state: State::Pending,
            loader: load_models(),
            listing: Listing::default(),
            found: None,
            rows: None,
            serial: 0,
            #[cfg(test)]
            counts: Counts::default(),
        }
    }
}

impl Browser {
    /// Whether the general catalogue is being read.
    #[must_use]
    pub fn is_loading(&self) -> bool {
        matches!(self.state, State::Pending | State::Loading { .. })
    }

    /// Whether the general catalogue has been read.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        matches!(self.state, State::Ready(_))
    }

    /// The general catalogue, once it is read.
    #[must_use]
    pub fn catalog(&self) -> Option<&ModelCatalog> {
        match &self.state {
            State::Ready(read) => Some(&read.catalog),
            _ => None,
        }
    }

    /// What the last read of the general catalogue gave, to be shared with an agent; why there is none otherwise.
    pub(super) fn shared(&self) -> Result<Arc<Read>, ModelsState> {
        match &self.state {
            State::Ready(read) => Ok(Arc::clone(read)),
            State::Failed(error) => Err(ModelsState::Failed(error.text.clone())),
            State::Pending | State::Loading { .. } => Err(ModelsState::Reading),
        }
    }

    /// The read of the general catalogue failed (for tests).
    #[cfg(test)]
    pub(super) fn fail(&mut self, why: &str) {
        self.state = State::Failed(ModelsError::other(why.to_string()));
    }

    /// The items of the road catalogue.
    #[must_use]
    pub fn road_items(&self) -> &[PaletteItem] {
        &self.listing.road
    }

    /// Counts the changes of the items.
    #[must_use]
    pub fn listing_serial(&self) -> u64 {
        self.listing.serial
    }

    /// The general model item with the id `id`.
    #[must_use]
    pub fn general(&self, id: &str) -> Option<&Arc<PaletteItem>> {
        self.listing
            .at
            .get(id)
            .and_then(|&at| self.listing.general.get(at))
    }

    /// The counters.
    #[cfg(test)]
    pub fn counts(&self) -> Counts {
        self.counts
    }

    /// Puts the items together again, after a catalogue came or went.
    pub fn relist(&mut self, roads: Option<&PieceCatalog>) {
        let general_catalog = self.catalog();
        let road = roads.map_or_else(Vec::new, |roads| road_items(roads, general_catalog));
        let taken: BTreeSet<String> = road
            .iter()
            .filter_map(|i| i.id.strip_prefix(MODEL_ID).map(model_key))
            .collect();
        let general: Vec<Arc<PaletteItem>> = match &self.state {
            State::Ready(loaded) => loaded
                .items
                .iter()
                .filter(|i| {
                    i.id.strip_prefix(MODEL_ID)
                        .is_none_or(|path| !taken.contains(path))
                })
                .cloned()
                .collect(),
            _ => Vec::new(),
        };
        let categories = road
            .iter()
            .chain(general.iter().map(Arc::as_ref))
            .filter_map(|i| i.meta.as_ref().map(|m| m.category.clone()))
            .collect();
        self.listing = Listing {
            at: general
                .iter()
                .enumerate()
                .map(|(n, i)| (i.id.clone(), n))
                .collect(),
            groups: general.iter().map(|i| i.group.clone()).collect(),
            road,
            general,
            categories,
            serial: self.listing.serial + 1,
        };
        #[cfg(test)]
        {
            self.counts.listings += 1;
        }
    }
}

/// Whether the general models are listed in `level` with `scope`.
fn general_here(level: Level, scope: Scope) -> bool {
    level == Level::Objects || scope == Scope::Everything
}

impl NavesApp {
    /// Reads the general catalogue again, on its own thread. A read cannot be stopped, so at most one runs: during
    /// one, the next waits for its end.
    pub(super) fn reload_models(&mut self) {
        match &mut self.browser.state {
            State::Loading { again, .. } => *again = true,
            // it starts at the next poll, with what is set by then
            State::Pending => {}
            _ => self.start_models(),
        }
    }

    fn start_models(&mut self) {
        let loader = Arc::clone(&self.browser.loader);
        let request = self.model_request();
        self.mods.requested = Some(request.clone());
        self.browser.state = State::Loading {
            job: ModelJob::start((self.locate_game)(), request, loader),
            again: false,
        };
        self.browser.relist(self.catalog.as_deref());
    }

    /// Reads the general catalogue with `loader` from now on: the seam of the tests.
    #[cfg(test)]
    pub(super) fn with_model_loader(mut self, loader: LoadModels) -> Self {
        self.browser.loader = loader;
        self.reload_models();
        self
    }

    pub(super) fn poll_models(&mut self) {
        if matches!(self.browser.state, State::Pending) {
            self.start_models();
            return;
        }
        let State::Loading { job, again } = &self.browser.state else {
            return;
        };
        let Some(result) = job.poll() else {
            return;
        };
        if *again {
            self.start_models();
            return;
        }
        self.browser.state = match result {
            Ok(read) => {
                self.mods.set_unusable(read.catalog.unusable());
                State::Ready(Arc::new(read))
            }
            Err(error) => {
                tracing::warn!("cannot read the models: {}", error.text);
                self.mods.set_unusable(&[]);
                State::Failed(error)
            }
        };
        self.browser.relist(self.catalog.as_deref());
    }

    /// The categories that have a chip in `level`; none where no general model is listed.
    pub(super) fn chips(&self, level: Level) -> Vec<Category> {
        if !general_here(level, self.selector_scope(level))
            || self.browser.listing.general.is_empty()
        {
            return Vec::new();
        }
        self.browser.listing.categories.iter().cloned().collect()
    }

    /// The chip that filters `level`.
    fn chosen_chip(&self, level: Level) -> Option<Category> {
        self.palette
            .chip
            .clone()
            .filter(|c| self.chips(level).contains(c))
    }

    /// Whether the items section of `level` has anything to show: an item of its own, or the general models.
    pub(super) fn lists_models(&self, level: Level) -> bool {
        general_here(level, self.selector_scope(level))
    }

    /// What the list of `level` shows; kept until an item, the scope, the chip or the search changes.
    pub(super) fn found(&mut self, level: Level) -> Arc<Found> {
        let small = self.items();
        let scope = self.selector_scope(level);
        let key = FoundKey {
            level,
            scope,
            chip: self.chosen_chip(level),
            query: self.palette.search.clone(),
            listing: self.browser.listing.serial,
            small: Arc::clone(&small),
        };
        if let Some(found) = self.browser.found.as_ref().filter(|f| f.key == key) {
            return Arc::clone(found);
        }
        self.prune_folded(level, &small);
        let found = Arc::new(self.find_items(key));
        self.browser.found = Some(Arc::clone(&found));
        found
    }

    fn find_items(&mut self, key: FoundKey) -> Found {
        #[cfg(test)]
        {
            self.browser.counts.lists += 1;
        }
        self.browser.serial += 1;
        let (level, scope, chip) = (key.level, key.scope, key.chip.as_ref());
        let chosen = |i: &PaletteItem| {
            chip.is_none_or(|chip| {
                i.kind != ItemKind::Model || i.meta.as_ref().is_none_or(|m| &m.category == chip)
            })
        };
        let mut small = in_scope(&key.small, level, scope);
        // the earthwork shapes have a section of their own under the level's panel
        small.retain(|i| i.group != edit::earthwork::GROUP);
        if scope == Scope::Level {
            // a stable sort: the classes of line first, as the level gave them (the Roads level wants its classes
            // above hundreds of models); then the groups in alphabetical order, the items as the level gave them
            small.sort_by(|a, b| list_order(a).cmp(&list_order(b)));
        }
        let general_here = general_here(level, scope);
        let listed = small.len()
            + if general_here {
                self.browser.listing.general.len()
            } else {
                0
            };
        small.retain(|i| chosen(i));
        let general: Vec<&Arc<PaletteItem>> = if general_here {
            self.browser
                .listing
                .general
                .iter()
                .filter(|i| chosen(i))
                .collect()
        } else {
            Vec::new()
        };
        let mut totals: BTreeMap<String, usize> = BTreeMap::new();
        for group in small
            .iter()
            .map(|i| &i.group)
            .chain(general.iter().map(|i| &i.group))
        {
            match totals.get_mut(group) {
                Some(n) => *n += 1,
                None => {
                    totals.insert(group.clone(), 1);
                }
            }
        }
        let mut items: Vec<Arc<PaletteItem>> = filter(small, &key.query)
            .into_iter()
            .map(|i| Arc::new(i.clone()))
            .collect();
        if general_here && key.query.trim().is_empty() {
            items.extend(general.into_iter().cloned());
        } else if general_here {
            let hits = self.search_models(&key.query, chip);
            merge_groups(&mut items, hits, &key.query);
        }
        let mut kinds: BTreeMap<String, Vec<&'static str>> = BTreeMap::new();
        for item in items.iter().filter(|i| !i.tags.is_empty()) {
            let of_group = kinds.entry(item.group.clone()).or_default();
            for tag in kinds_of(std::iter::once(item.as_ref())) {
                if !of_group.contains(&tag) {
                    of_group.push(tag);
                }
            }
        }
        Found {
            serial: self.browser.serial,
            key,
            items,
            listed,
            totals,
            kinds,
        }
    }

    /// The general models that match `query`, in the order of the search, the items of a group together, the group
    /// of the best hit first.
    fn search_models(&mut self, query: &str, chip: Option<&Category>) -> Vec<Arc<PaletteItem>> {
        let Some(catalog) = self.browser.catalog() else {
            return Vec::new();
        };
        let mut hits: Vec<Arc<PaletteItem>> = catalog
            .search(query, usize::MAX)
            .into_iter()
            .filter_map(|model| self.browser.general(&format!("{MODEL_ID}{}", model.path)))
            .filter(|i| {
                chip.is_none_or(|chip| i.meta.as_ref().is_some_and(|m| &m.category == chip))
            })
            .cloned()
            .collect();
        #[cfg(test)]
        {
            self.browser.counts.searches += 1;
        }
        by_group(&mut hits);
        hits
    }

    /// The rows of the list of `level`, kept until what is found, folded, chosen or last used changes.
    pub(super) fn rows(
        &mut self,
        ui: &egui::Ui,
        level: Level,
        found: &Found,
        chip_width: f32,
        chip_lines: &dyn Fn(&egui::Ui, &[&'static str], f32) -> usize,
    ) -> Arc<Rows> {
        let searching = !found.key.query.trim().is_empty();
        let folded: BTreeSet<String> = if searching {
            BTreeSet::new()
        } else {
            found
                .totals
                .iter()
                .filter(|(group, total)| self.group_folded(level, group, **total))
                .map(|(group, _)| group.clone())
                .collect()
        };
        let recent: Vec<String> = if searching {
            Vec::new()
        } else {
            self.palette
                .last_used
                .get(&level)
                .cloned()
                .unwrap_or_default()
        };
        let key = RowsKey {
            found: found.serial,
            folded,
            filters: self.palette.filters.clone(),
            recent,
            chip_width: chip_width.to_bits(),
        };
        if let Some(rows) = self.browser.rows.as_ref().filter(|r| r.key == key) {
            return Arc::clone(rows);
        }
        let recent: Vec<Arc<PaletteItem>> = key
            .recent
            .iter()
            .filter_map(|id| self.scoped_item(found, id))
            .collect();
        let rows = palette_list::rows(&palette_list::RowInput {
            found: &found.items,
            recent,
            filters: &key.filters,
            folded: &key.folded,
            chip_lines: &|tags| chip_lines(ui, tags, chip_width),
        });
        // a highlight on an item that has no row any more is dropped
        if self.palette.highlight.as_deref().is_some_and(|id| {
            !rows
                .iter()
                .any(|r| matches!(r, ListRow::Item(i) if i.id == id))
        }) {
            self.palette.highlight = None;
        }
        let offsets = palette_list::offsets(&rows);
        let entries = palette_list::index_entries(&rows, &offsets);
        let headers = rows
            .iter()
            .enumerate()
            .filter(|(_, r)| matches!(r, ListRow::Header { .. }))
            .map(|(n, _)| n)
            .collect();
        let rows = Arc::new(Rows {
            key,
            list: rows,
            offsets,
            entries,
            headers,
        });
        self.browser.rows = Some(Arc::clone(&rows));
        rows
    }

    /// The item `id` if the scope of `found` lists it.
    fn scoped_item(&self, found: &Found, id: &str) -> Option<Arc<PaletteItem>> {
        let (level, scope) = (found.key.level, found.key.scope);
        let small = found.key.small.iter().find(|i| {
            i.id == id
                && i.group != edit::earthwork::GROUP
                && (scope == Scope::Everything || i.fits.contains(&level))
        });
        match small {
            Some(item) => Some(Arc::new(item.clone())),
            None if general_here(level, scope) => self.browser.general(id).cloned(),
            None => None,
        }
    }

    /// The name the list gives the model `path`, else its file name.
    pub(super) fn listed_name(&mut self, path: &str) -> String {
        let id = format!("{MODEL_ID}{}", model_key(path));
        let road = self.browser.road_items().iter().find(|i| i.id == id);
        match road.map(|i| i.name.clone()) {
            Some(name) => name,
            None => self
                .item_by_id(&id)
                .map_or_else(|| model_name(path), |item| item.name.clone()),
        }
    }

    /// The item with the id `id`, of a level or of the general catalogue.
    pub(super) fn item_by_id(&mut self, id: &str) -> Option<Arc<PaletteItem>> {
        match self.items().iter().find(|i| i.id == id) {
            Some(item) => Some(Arc::new(item.clone())),
            None => self.browser.general(id).cloned(),
        }
    }

    /// The groups of all items: what a folded group may be.
    pub(super) fn all_groups(&self, small: &[PaletteItem]) -> BTreeSet<String> {
        small
            .iter()
            .map(|i| i.group.clone())
            .chain(self.browser.listing.groups.iter().cloned())
            .collect()
    }

    /// The outline of `model` in its own plane around the point it stands at, in metres: `(along its z axis, along its
    /// x axis)`, as the road catalogue gives it, or the visible box of the general one for a model the road catalogue
    /// has no size of. `preset` is what generated the object, [`None`] for one the user placed: the build puts the
    /// author's zero of a model on the point, which need not be in the middle of the outline, but the bounding centre
    /// of what it positions itself ([`has_own_origin`]).
    pub(super) fn footprint(&self, preset: Option<&str>, model: &str) -> Option<Vec<(f64, f64)>> {
        let roads = self.catalog.as_deref();
        let by_centre = has_own_origin(roads, preset, model);
        let outline = roads.and_then(|c| {
            if by_centre {
                c.footprint(model)
            } else {
                c.placed_footprint(model)
            }
        });
        if outline.is_some() {
            return outline;
        }
        let model = self.browser.catalog()?.model(model)?;
        Some(box_outline(model, by_centre))
    }

    /// The line about the general catalogue: it is being read, why it cannot be read, or how much of it could not.
    pub(super) fn model_state_line(&self, ui: &mut egui::Ui) {
        let quiet =
            |text: String| egui::Label::new(egui::RichText::new(text).color(tokens::INK_QUIET));
        match &self.browser.state {
            State::Pending | State::Loading { .. } => {
                ui.add(quiet("Reading the models of the game…".to_string()).wrap());
            }
            State::Failed(error) if !error.text.is_empty() => {
                let hint = if error.check_folder {
                    " Set the DayZ folder in Settings, External tools."
                } else {
                    ""
                };
                let line = format!("No game models: {}.{hint}", error.text);
                ui.add(quiet(line).wrap());
            }
            State::Failed(_) => {}
            State::Ready(read) => {
                let (warnings, problems) = read.catalog.problems();
                if problems == 0 {
                    return;
                }
                let count = match problems {
                    1 => "● 1 problem while reading the models".to_string(),
                    n => format!("● {n} problems while reading the models"),
                };
                ui.add(quiet(count).wrap()).on_hover_ui(|ui| {
                    for warning in warnings.iter().take(HOVER_WARNINGS) {
                        ui.label(warning);
                    }
                    if warnings.len() > HOVER_WARNINGS {
                        ui.label(format!("and {} more", warnings.len() - HOVER_WARNINGS));
                    }
                });
            }
        }
    }
}

/// The visible box of `model` in its own plane around the point it is placed at, as `(along its z axis, along its x
/// axis)` in metres. That point is the author's zero, or the bounding centre for what the build positions itself
/// (`by_centre`, see [`has_own_origin`]).
#[must_use]
pub(crate) fn box_outline(model: &ModelInfo, by_centre: bool) -> Vec<(f64, f64)> {
    // the box is in model space, around the bounding centre
    let [cx, _, cz] = if by_centre {
        [0.0; 3]
    } else {
        model.centre.map(f64::from)
    };
    let [x0, _, z0] = model.bounds.min.map(f64::from);
    let [x1, _, z1] = model.bounds.max.map(f64::from);
    let [x0, x1, z0, z1] = [x0 + cx, x1 + cx, z0 + cz, z1 + cz];
    vec![(z0, x0), (z1, x0), (z1, x1), (z0, x1)]
}

/// Puts the hits of a search, best first, together by group: a group stands where its best hit stands.
pub(crate) fn by_group(hits: &mut [Arc<PaletteItem>]) {
    let mut order: BTreeMap<String, usize> = BTreeMap::new();
    for item in hits.iter() {
        let next = order.len();
        order.entry(item.group.clone()).or_insert(next);
    }
    hits.sort_by_key(|i| order.get(&i.group).copied());
}

/// Appends the general models a search found to the other items it found and puts the groups of both in one order:
/// a group stands where its best hit stands. For road pieces and small items that is [`search_rank`]. The search of
/// the core gives no rank, so the first (best) hit of a general group is ranked by whether every word is in its name,
/// its classes or its file name (0) or only elsewhere, such as in a folder name (1). The sort is stable: groups of
/// equal rank keep their order, and so do the items inside a group.
pub(crate) fn merge_groups(
    items: &mut Vec<Arc<PaletteItem>>,
    hits: Vec<Arc<PaletteItem>>,
    query: &str,
) {
    let mut ranks: BTreeMap<String, u8> = BTreeMap::new();
    for item in items.iter() {
        let rank = search_rank(item, query).unwrap_or(1);
        let best = ranks.entry(item.group.clone()).or_insert(rank);
        *best = (*best).min(rank);
    }
    for hit in &hits {
        ranks.entry(hit.group.clone()).or_insert_with(|| {
            // only the name, the classes and the file name: no path, group or tags
            let mut named = PaletteItem::clone(hit);
            named.id = String::new();
            named.group = String::new();
            named.tags = Vec::new();
            named.detail = named
                .meta
                .as_ref()
                .and_then(|meta| meta.path.rsplit('\\').next())
                .map(str::to_string);
            u8::from(search_rank(&named, query).is_none())
        });
    }
    items.extend(hits);
    items.sort_by_key(|item| ranks.get(&item.group).copied().unwrap_or(1));
}

/// A mod's name, cut to what a chip shows. A name that ends in a bracket, as two mods with the same name get
/// their id or folder, keeps the end of it, so that the chips stay apart.
#[must_use]
pub fn short_mod_name(name: &str) -> String {
    let length = name.chars().count();
    if length <= MOD_NAME_CHARS {
        return name.to_string();
    }
    let cut = |text: &str, chars: usize| {
        if text.chars().count() <= chars {
            return text.to_string();
        }
        let start: String = text.chars().take(chars).collect();
        format!("{}…", start.trim_end())
    };
    let tail = name
        .strip_suffix(')')
        .and_then(|head| head.rsplit_once(" ("));
    match tail {
        Some((head, tail)) => {
            let skip = tail.chars().count().saturating_sub(TAIL_CHARS);
            let end: String = tail.chars().skip(skip).collect();
            format!(
                "{} ({}{end})",
                cut(head, MOD_NAME_CHARS - TAIL_CHARS - 1),
                if skip > 0 { "…" } else { "" }
            )
        }
        None => cut(name, MOD_NAME_CHARS - 1),
    }
}

/// What the hover text of a model says below its kind: path, mod, classes and description.
#[must_use]
pub fn hover_text(meta: &ModelMeta) -> String {
    let mut lines = vec![meta.path.clone()];
    if let Some(name) = &meta.mod_name {
        lines.push(format!("Mod: {name}"));
    }
    if !meta.classes.is_empty() {
        let mut classes = meta
            .classes
            .iter()
            .take(HOVER_CLASSES)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        if meta.classes.len() > HOVER_CLASSES {
            classes = format!("{classes} and {} more", meta.classes.len() - HOVER_CLASSES);
        }
        lines.push(classes);
    }
    lines.extend(meta.description.clone());
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_as_length_by_width() {
        assert_eq!(size_text(12.0, 9.0), "12×9 m");
        assert_eq!(size_text(8.24, 6.4), "8.2×6.4 m");
        assert_eq!(size_text(0.62, 0.4), "0.6×0.4 m");
        assert_eq!(size_text(24.0, 0.3), "24×0.3 m");
    }

    #[test]
    fn a_group_names_its_category_and_folder() {
        let group = |path: &str, category: Category| {
            group_of(&ModelInfo {
                path: path.to_string(),
                source: ModelSource::Game,
                category,
                bounds: dayzmake_core::measure::Bounds::new([0.0; 3], [1.0; 3]),
                centre: [0.0; 3],
                classes: Vec::new(),
                display_name: None,
                description: None,
            })
        };
        for (path, category, want) in [
            (
                "dz\\structures\\residential\\a.p3d",
                Category::Buildings,
                "Buildings: Residential",
            ),
            (
                "dz\\structures_bliss\\industrial\\mill\\a.p3d",
                Category::Buildings,
                "Buildings: Industrial",
            ),
            (
                "dz\\plants_bliss\\tree\\a.p3d",
                Category::Plants,
                "Plants: Tree",
            ),
            ("dz\\rocks_bliss\\a.p3d", Category::Props, "Props: Rocks"),
            ("dz\\gear\\tools\\a.p3d", Category::Props, "Props: Gear"),
            ("dz\\structures\\rail\\a.p3d", Category::Rail, "Rail: Other"),
            (
                "tent\\shelters\\a.p3d",
                Category::Mod("Tents".to_string()),
                "Mod: Tents: Shelters",
            ),
            (
                "tent\\a.p3d",
                Category::Mod("Tents".to_string()),
                "Mod: Tents",
            ),
            (
                "mymod\\residential\\a.p3d",
                Category::Mod("Buildings".to_string()),
                "Mod: Buildings: Residential",
            ),
        ] {
            assert_eq!(group(path, category), want, "{path}");
        }
    }
}
