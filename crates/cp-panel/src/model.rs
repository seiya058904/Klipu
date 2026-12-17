use crate::Card;
use crate::view::card_of_with_thumb;
use cp_store::{Cursor, Filter, Listed, Store};
use slint::{Model, ModelNotify, ModelTracker};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::time::SystemTime;

pub const PAGE: usize = 120;
const AHEAD: usize = 40;
const THUMB_CACHE_LIMIT: usize = 96;

#[derive(PartialEq, Eq)]
struct ThumbKey {
    path: PathBuf,
    len: u64,
    modified: Option<SystemTime>,
}

pub struct ThumbCache {
    entries: Vec<(ThumbKey, slint::Image)>,
    limit: usize,
}

impl Default for ThumbCache {
    fn default() -> Self {
        Self::with_limit(THUMB_CACHE_LIMIT)
    }
}

impl ThumbCache {
    pub fn with_limit(limit: usize) -> Self {
        Self {
            entries: Vec::with_capacity(limit.min(THUMB_CACHE_LIMIT)),
            limit: limit.max(1),
        }
    }

    pub fn load(&mut self, path: &Path) -> Option<slint::Image> {
        let meta = std::fs::metadata(path).ok()?;
        let key = ThumbKey {
            path: path.to_path_buf(),
            len: meta.len(),
            modified: meta.modified().ok(),
        };
        if let Some(pos) = self.entries.iter().position(|(kept, _)| kept == &key) {
            let entry = self.entries.remove(pos);
            let image = entry.1.clone();
            self.entries.push(entry);
            return Some(image);
        }
        let image = slint::Image::load_from_path(path).ok()?;
        self.entries.retain(|(kept, _)| kept.path != key.path);
        if self.entries.len() >= self.limit {
            self.entries.remove(0);
        }
        self.entries.push((key, image.clone()));
        Some(image)
    }

    pub fn evict_path(&mut self, path: &Path) {
        self.entries.retain(|(kept, _)| kept.path != path);
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Metrics {
    pub body_folder: f32,
    pub body_papers: f32,
    pub head: f32,
    pub plain: f32,
    pub shut_lines: i32,
}

const EDGE: f32 = 8.0;

pub fn heads_group(filter: &Filter, rows: &[Listed], index: usize) -> bool {
    if filter.order != cp_store::Order::ByGroup {
        return false;
    }
    let Some(row) = rows.get(index) else {
        return false;
    };
    if !crate::group::shown(&row.group) {
        return false;
    }
    match index.checked_sub(1).and_then(|before| rows.get(before)) {
        Some(before) => before.group != row.group,
        None => true,
    }
}

pub fn by_time(filter: &Filter) -> bool {
    filter.order == cp_store::Order::Recent
        && filter
            .query
            .as_deref()
            .is_none_or(|said| said.trim().is_empty())
        && filter.label_query.is_none()
        && !filter.pinned_only
}

pub const MIXED_KEYS: [&str; 4] = [
    crate::media::DURATION,
    crate::media::WIDTH,
    crate::media::HEIGHT,
    crate::folder::ENTRIES,
];

pub fn meta_keys_for(filter: &Filter) -> &'static [&'static str] {
    let _ = filter;
    &MIXED_KEYS
}

pub fn reveal(top: f32, span: f32, scroll: f32, viewport: f32) -> f32 {
    if viewport <= 0.0 {
        return scroll;
    }
    let seen = -scroll;
    if top < seen {
        (EDGE - top).min(0.0)
    } else if top + span > seen + viewport {
        viewport - top - span - EDGE
    } else {
        scroll
    }
}

pub type Clock = Rc<dyn Fn(i64) -> i64>;

const QUARTER: i64 = 15 * 60 * 1000;

pub fn by_the_quarter(clock: fn(i64) -> i64) -> Clock {
    let seen = std::cell::RefCell::new(std::collections::HashMap::new());
    Rc::new(move |millis: i64| {
        *seen
            .borrow_mut()
            .entry(millis.div_euclid(QUARTER))
            .or_insert_with(|| clock(millis))
    })
}

pub fn renew_in(cards: &slint::ModelRc<Card>, id: i64) -> bool {
    cards
        .as_any()
        .downcast_ref::<Rows>()
        .is_some_and(|rows| rows.renew(id))
}

pub struct Rows {
    store: Rc<Store>,
    filter: RefCell<Filter>,
    now: Cell<i64>,
    english: Cell<bool>,
    metrics: Metrics,
    clock: Option<Clock>,
    thumbs: Rc<RefCell<ThumbCache>>,
    rows: RefCell<Vec<Listed>>,
    meta: RefCell<cp_store::MetaByItem>,
    cards: RefCell<Vec<Option<Card>>>,
    tops: RefCell<Vec<f32>>,
    open: Cell<Option<usize>>,
    thumbless: RefCell<std::collections::HashSet<usize>>,
    next: RefCell<Option<Cursor>>,
    exhausted: Cell<bool>,
    loading: Cell<bool>,
    notify: ModelNotify,
    grid_notify: ModelNotify,
    weak: RefCell<Weak<Rows>>,
}

impl Rows {
    #[cfg(test)]
    pub fn open(
        store: Rc<Store>,
        filter: Filter,
        now: i64,
        metrics: Metrics,
        clock: Option<Clock>,
    ) -> Rc<Self> {
        Self::open_with_thumbs(
            store,
            filter,
            now,
            metrics,
            clock,
            Rc::new(RefCell::new(ThumbCache::default())),
        )
    }

    pub fn open_with_thumbs(
        store: Rc<Store>,
        filter: Filter,
        now: i64,
        metrics: Metrics,
        clock: Option<Clock>,
        thumbs: Rc<RefCell<ThumbCache>>,
    ) -> Rc<Self> {
        let rows = Rc::new(Self {
            store,
            filter: RefCell::new(filter),
            now: Cell::new(now),
            english: Cell::new(crate::say::in_english()),
            metrics,
            clock,
            thumbs,
            rows: RefCell::new(Vec::new()),
            meta: RefCell::new(cp_store::MetaByItem::new()),
            cards: RefCell::new(Vec::new()),
            tops: RefCell::new(vec![0.0]),
            open: Cell::new(None),
            thumbless: RefCell::new(std::collections::HashSet::new()),
            next: RefCell::new(None),
            exhausted: Cell::new(false),
            loading: Cell::new(false),
            notify: ModelNotify::default(),
            grid_notify: ModelNotify::default(),
            weak: RefCell::new(Weak::new()),
        });
        *rows.weak.borrow_mut() = Rc::downgrade(&rows);
        rows.load_page();
        rows
    }

    fn time_offset(&self) -> Option<&Clock> {
        self.clock
            .as_ref()
            .filter(|_| by_time(&self.filter.borrow()))
    }

    fn when(&self, row: &Listed, offset: &Clock) -> crate::age::When {
        let touched = crate::view::touched_of(row);
        let now = self.now.get();
        crate::age::when_of(now, touched, offset(now), offset(touched))
    }

    fn heads(&self, rows: &[Listed], index: usize) -> bool {
        let Some(offset) = self.time_offset() else {
            return heads_group(&self.filter.borrow(), rows, index);
        };
        let Some(row) = rows.get(index) else {
            return false;
        };
        match index.checked_sub(1).and_then(|before| rows.get(before)) {
            Some(before) => self.when(before, offset) != self.when(row, offset),
            None => true,
        }
    }

    pub fn loaded(&self) -> usize {
        self.rows.borrow().len()
    }

    pub fn id_at(&self, index: usize) -> Option<i64> {
        self.rows.borrow().get(index).map(|row| row.id)
    }

    pub fn index_at(&self, offset: f32) -> Option<usize> {
        let count = self.loaded();
        (count > 0).then(|| {
            self.tops
                .borrow()
                .partition_point(|top| *top <= offset)
                .saturating_sub(1)
                .min(count - 1)
        })
    }

    pub fn load_more(&self) -> usize {
        self.load_page()
    }

    pub fn replace_from(&self, next: &Self) {
        let wanted = next.rows.borrow();
        let old = self.rows.replace(wanted.clone());
        let old_meta = self.meta.replace(next.meta.borrow().clone());
        let mut previous = self.cards.take();
        let positions: std::collections::HashMap<_, _> =
            old.iter().enumerate().map(|(i, r)| (r.id, i)).collect();
        let same_language = self.english.replace(next.english.get()) == next.english.get();
        *self.filter.borrow_mut() = next.filter.borrow().clone();
        self.now.set(next.now.get());
        self.open.set(None);
        let missing = self.thumbless.take();
        let len = wanted.len();
        let prefix = old
            .iter()
            .zip(wanted.iter())
            .take_while(|(a, b)| a.id == b.id)
            .count();
        let mut changed = Vec::new();
        let mut cards = Vec::with_capacity(wanted.len());
        let meta = self.meta.borrow();
        for (index, row) in wanted.iter().enumerate() {
            let aligned = if index < prefix {
                Some(index)
            } else {
                (index + old.len())
                    .checked_sub(len)
                    .filter(|&at| at >= prefix)
            };
            let mut dirty = aligned.is_some_and(|at| {
                old[at] != *row
                    || old_meta.get(&row.id) != meta.get(&row.id)
                    || !same_language
                    || previous[at].is_some()
                    || missing.contains(&at)
            });
            let cached = positions.get(&row.id).and_then(|&was| {
                if !same_language
                    || old[was] != *row
                    || missing.contains(&was)
                    || old_meta.get(&row.id) != meta.get(&row.id)
                {
                    return None;
                }
                let card = previous[was].take()?;
                let heads = self.heads(&wanted, index);
                if card.heads_group != heads || !self.fresh_labels(&card, row, heads) {
                    return None;
                }
                dirty = aligned.is_some_and(|at| at != was);
                Some(card)
            });
            if dirty {
                changed.push(index);
            }
            cards.push(cached);
        }
        drop(meta);
        *self.cards.borrow_mut() = cards;
        if self.metrics.shut_lines == next.metrics.shut_lines
            && self.metrics.head == next.metrics.head
        {
            self.tops.borrow_mut().clone_from(&next.tops.borrow());
        } else {
            self.rebuild_tops();
        }
        *self.next.borrow_mut() = next.next.borrow().clone();
        self.exhausted.set(next.exhausted.get());
        drop(wanted);
        if len > old.len() {
            self.notify.row_added(prefix, len - old.len());
        } else if len < old.len() {
            self.notify.row_removed(prefix, old.len() - len);
        }
        for index in changed {
            self.notify.row_changed(index);
        }
        self.grid_notify.reset();
    }

    fn fresh_labels(&self, card: &Card, row: &Listed, heads: bool) -> bool {
        let now = self.now.get();
        let touched = crate::view::touched_of(row);
        if let Some(offset) = self.time_offset() {
            let english = self.english.get();
            card.age.as_str()
                == crate::age::age_in_group(now, touched, offset(now), offset(touched), english)
                && (!heads
                    || card.group_said.as_str()
                        == crate::age::when_said(self.when(row, offset), english))
        } else {
            card.age.as_str() == crate::age::age_text(now, touched)
                && (!heads || card.group_said.as_str() == row.group)
        }
    }

    pub fn grid_tracker(&self) -> &dyn ModelTracker {
        &self.grid_notify
    }

    fn rebuild_tops(&self) {
        let rows = self.rows.borrow();
        let mut tops = self.tops.borrow_mut();
        tops.clear();
        tops.reserve(rows.len() + 1);
        tops.push(0.0);
        let mut at = 0.0;
        for index in 0..rows.len() {
            at += self.height_at_in(&rows, index);
            tops.push(at);
        }
    }

    pub fn index_of(&self, id: i64) -> Option<usize> {
        self.rows.borrow().iter().position(|row| row.id == id)
    }

    pub fn renew(&self, id: i64) -> bool {
        let Some(index) = self.index_of(id) else {
            return false;
        };
        let thumb = match self.store.thumb_path(id) {
            Ok(thumb) => thumb,
            Err(why) => {
                crate::note::note(&format!("{id} could not be read again: {why}"));
                return false;
            }
        };
        let keys = meta_keys_for(&self.filter.borrow());
        if !keys.is_empty() {
            match self.store.meta_for(&[id], keys) {
                Ok(found) => self.meta.borrow_mut().extend(found),
                Err(why) => crate::note::note(&format!("{id} kept its old measures: {why}")),
            }
        }
        let old_thumb = self
            .rows
            .borrow()
            .get(index)
            .and_then(|row| row.thumb_path.clone());
        if let Some(old) = old_thumb {
            self.thumbs.borrow_mut().evict_path(Path::new(&old));
        }
        if let Some(new) = &thumb {
            self.thumbs.borrow_mut().evict_path(Path::new(new));
        }
        if let Some(row) = self.rows.borrow_mut().get_mut(index) {
            row.thumb_path = thumb;
        }
        self.thumbless.borrow_mut().remove(&index);
        if let Some(slot) = self.cards.borrow_mut().get_mut(index) {
            *slot = None;
        }
        let height = if self.open.get() == Some(index) {
            self.open_of(index)
        } else {
            self.base_of(index)
        };
        self.resize(index, height);
        self.notify.row_changed(index);
        self.grid_notify.row_changed(index / crate::paired::ACROSS);
        true
    }

    pub fn open_at(&self, index: Option<usize>) {
        if self.open.get() == index {
            return;
        }
        if let Some(was) = self.open.get() {
            let back = self.base_of(was);
            self.resize(was, back);
        }
        self.open.set(index);
        if let Some(now) = index {
            let open = self.open_of(now);
            self.resize(now, open);
        }
    }

    fn open_of(&self, index: usize) -> f32 {
        let rows = self.rows.borrow();
        let Some(row) = rows.get(index) else {
            return self.metrics.plain;
        };
        let head = if self.heads(&rows, index) {
            self.metrics.head
        } else {
            0.0
        };
        let thumb = row.thumb_path.is_some() && !self.thumbless.borrow().contains(&index);
        self.mixed_open(row, thumb) + head
    }

    fn room_for(&self, kind: Option<cp_core::kind::Kind>) -> f32 {
        use cp_core::kind::Kind;
        match kind {
            Some(Kind::Folder) => self.metrics.body_folder,
            Some(Kind::File | Kind::Video | Kind::Audio) => self.metrics.body_papers,
            _ => 0.0,
        }
    }

    fn mixed_open(&self, row: &Listed, thumb: bool) -> f32 {
        crate::view::mixed_open_px(row, thumb, self.room_for(row.kind), self.metrics.shut_lines)
    }

    fn base_of(&self, index: usize) -> f32 {
        let rows = self.rows.borrow();
        if index < rows.len() {
            self.height_at_in(&rows, index)
        } else {
            self.metrics.plain
        }
    }

    pub fn span_of(&self, index: usize) -> Option<(f32, f32)> {
        let tops = self.tops.borrow();
        let top = *tops.get(index)?;
        let next = *tops.get(index + 1)?;
        Some((top, next - top))
    }

    fn height_at_in(&self, rows: &[Listed], index: usize) -> f32 {
        let Some(row) = rows.get(index) else {
            return self.metrics.plain;
        };
        let alive = row.thumb_path.is_some() && !self.thumbless.borrow().contains(&index);
        let shut = crate::view::face_for(row, alive, self.metrics.shut_lines).shut_px();
        if self.heads(rows, index) {
            shut + self.metrics.head
        } else {
            shut
        }
    }

    fn resize(&self, index: usize, height: f32) {
        let mut tops = self.tops.borrow_mut();
        let (Some(&top), Some(&next)) = (tops.get(index), tops.get(index + 1)) else {
            return;
        };
        let delta = height - (next - top);
        if delta == 0.0 {
            return;
        }
        for top in tops.iter_mut().skip(index + 1) {
            *top += delta;
        }
    }

    fn load_page(&self) -> usize {
        if self.exhausted.get() {
            return 0;
        }
        let page = match self
            .store
            .list(&self.filter.borrow(), PAGE, self.next.borrow().clone())
        {
            Ok(page) => page,
            Err(why) => {
                crate::note::note(&format!("the list could not be read: {why}"));
                self.exhausted.set(true);
                return 0;
            }
        };
        let added = page.rows.len();
        if page.next.is_none() {
            self.exhausted.set(true);
        }
        *self.next.borrow_mut() = page.next;
        let start = self.rows.borrow().len();
        self.cards.borrow_mut().extend((0..added).map(|_| None));
        let keys = meta_keys_for(&self.filter.borrow());
        if !keys.is_empty() {
            let ids: Vec<i64> = page.rows.iter().map(|one| one.id).collect();
            match self.store.meta_for(&ids, keys) {
                Ok(found) => self.meta.borrow_mut().extend(found),
                Err(why) => crate::note::note(&format!("the metadata could not be read: {why}")),
            }
        }
        self.rows.borrow_mut().extend(page.rows);
        {
            let rows = self.rows.borrow();
            let mut tops = self.tops.borrow_mut();
            let mut at = tops.last().copied().unwrap_or(0.0);
            for index in start..rows.len() {
                at += self.height_at_in(&rows, index);
                tops.push(at);
            }
        }
        self.notify.row_added(start, added);
        let line = crate::paired::lines_for(start);
        let added_lines = crate::paired::lines_for(start + added) - line;
        if added_lines > 0 {
            self.grid_notify.row_added(line, added_lines);
        }
        if !start.is_multiple_of(crate::paired::ACROSS) {
            self.grid_notify.row_changed(start / crate::paired::ACROSS);
        }
        added
    }

    fn needs_more(&self, index: usize) -> bool {
        !self.exhausted.get() && !self.loading.get() && index + AHEAD >= self.rows.borrow().len()
    }

    fn fetch_ahead(&self) {
        self.loading.set(true);
        let weak = self.weak.borrow().clone();
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            if let Some(rows) = weak.upgrade() {
                rows.load_page();
                rows.loading.set(false);
            }
        });
    }

    fn materialize(&self, index: usize) -> Option<Card> {
        let cached = self.cards.borrow().get(index).cloned().flatten();
        if let Some(card) = cached {
            return Some(card);
        }
        let rows = self.rows.borrow();
        let row = rows.get(index)?;
        let row_wanted_a_thumb = row.thumb_path.is_some();
        let heads = self.heads(&rows, index);
        let loaded_thumb = row
            .thumb_path
            .as_deref()
            .and_then(|path| self.thumbs.borrow_mut().load(Path::new(path)));
        let has_thumb = loaded_thumb.is_some();
        let room = self.room_for(row.kind);
        let meta = self.meta.borrow();
        let now = self.now.get();
        let mut card = card_of_with_thumb(
            row,
            now,
            meta.get(&row.id),
            self.metrics.shut_lines,
            has_thumb,
            loaded_thumb.unwrap_or_default(),
            room,
        );
        drop(meta);
        let english = crate::say::in_english();
        if let Some(offset) = self.time_offset() {
            let touched = crate::view::touched_of(row);
            card.age =
                crate::age::age_in_group(now, touched, offset(now), offset(touched), english)
                    .into();
            if heads {
                card.heads_group = true;
                card.group_said = crate::age::when_said(self.when(row, offset), english).into();
            }
        } else if heads {
            card.heads_group = true;
            card.group_said = row.group.clone().into();
        }
        let target_height = if heads { self.metrics.head } else { 0.0 }
            + if self.open.get() == Some(index) {
                card.open_px
            } else {
                card.shut_px
            };
        drop(rows);
        if row_wanted_a_thumb && !has_thumb {
            self.thumbless.borrow_mut().insert(index);
            self.resize(index, target_height);
        }
        if let Some(slot) = self.cards.borrow_mut().get_mut(index) {
            *slot = Some(card.clone());
        }
        Some(card)
    }
}

impl Model for Rows {
    type Data = Card;

    fn row_count(&self) -> usize {
        self.rows.borrow().len()
    }

    fn row_data(&self, index: usize) -> Option<Card> {
        if self.needs_more(index) {
            self.fetch_ahead();
        }
        self.materialize(index)
    }

    fn set_row_data(&self, index: usize, card: Card) {
        if let Some(slot) = self.cards.borrow_mut().get_mut(index) {
            *slot = Some(card);
        }
        self.notify.row_changed(index);
        self.grid_notify.row_changed(index / crate::paired::ACROSS);
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[cfg(test)]
#[path = "model_test.rs"]
mod tests;
