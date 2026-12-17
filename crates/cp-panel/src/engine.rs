use crate::dressing::Copied;
use crate::here;
use crate::note::note;
use cp_core::capture::{Captured, Unreadable};
use cp_core::item::Item;
use cp_core::kind::Kind;
use cp_core::resting::Rest;
use cp_core::trouble::Trouble;
use cp_store::Store;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

pub struct Engine {
    watching: here::Watching,
    rest: Arc<Rest>,
    errands: std::sync::Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl Engine {
    pub fn start(
        db: &Path,
        fresh: impl Fn(i64, Option<Copied>) + Send + 'static,
        changed: impl Fn(i64) + Send + 'static,
    ) -> Result<Self, cp_store::Error> {
        let store = Store::open(db)?;
        let rest = Arc::new(Rest::new());
        let waking = rest.clone();
        let mut notice = Notice::default();
        let watching = here::watch_start(move || {
            if let Some((id, copied)) = kept(&store, &mut notice) {
                waking.wake();
                fresh(id, copied);
            }
        });
        let errands = errands(db, rest.clone(), Box::new(changed));
        Ok(Self {
            watching,
            rest,
            errands: std::sync::Mutex::new(errands),
        })
    }

    pub fn close(&self) {
        self.rest.close();
        if !self.watching.close() {
            note("the clipboard watcher would not stop and was left behind");
        }
        let Ok(mut held) = self.errands.lock() else {
            note("the errands thread could not be reached to stop it");
            return;
        };
        if let Some(thread) = held.take()
            && !cp_core::closing::join_soon(thread)
        {
            note("the errands thread would not stop and was left behind");
        }
    }

    pub fn writing(&self) -> bool {
        self.watching.writing()
    }

    pub fn ours(&self) -> bool {
        self.watching.ours()
    }

    pub fn abandoned(&self) -> bool {
        self.watching.abandoned()
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.close();
    }
}

const SIDE: i32 = cp_core::thumbnail::MAX_SIDE as i32;
const RECHECK: std::time::Duration = std::time::Duration::from_secs(5);
const LATER: i64 = 60_000;
const SWEEPS_EVERY: std::time::Duration = std::time::Duration::from_secs(3_600);

type Changed = Box<dyn Fn(i64) + Send>;

fn errands(db: &Path, rest: Arc<Rest>, changed: Changed) -> Option<std::thread::JoinHandle<()>> {
    let store = match Store::open(db) {
        Ok(store) => store,
        Err(why) => {
            note(&format!("nobody enriches what was copied: {why}"));
            return None;
        }
    };
    let Some(thumbs) = here::thumbs_dir() else {
        note("there is nowhere to leave the thumbnails");
        return None;
    };
    let spawned = std::thread::Builder::new()
        .name(crate::note::ERRANDS.to_owned())
        .spawn(move || {
            catch_up(&store);
            serve(&store, &thumbs, &rest, RECHECK, &changed);
        });
    if let Err(why) = &spawned {
        note(&format!("nobody enriches what was copied: {why}"));
    }
    spawned.ok()
}

fn serve(
    store: &Store,
    thumbs: &Path,
    rest: &Rest,
    recheck: std::time::Duration,
    changed: &dyn Fn(i64),
) -> usize {
    let mut swept: Option<std::time::Instant> = None;
    let mut rounds = 0;
    while !rest.closed() {
        rounds += 1;
        if swept.is_none_or(|at| at.elapsed() >= SWEEPS_EVERY) {
            sweep(store, thumbs);
            swept = Some(std::time::Instant::now());
        }
        if !errand(store, thumbs, changed) {
            rest.rest(recheck);
        }
    }
    rounds
}

const CATCH_UP: usize = 500;

fn catch_up(store: &Store) {
    if let Err(why) = store.catch_up_jpeg() {
        note(&format!(
            "JPEG images could not be queued for enrichment: {why}"
        ));
    }
    for (kinds, key, job) in [
        (&["image"][..], crate::media::WIDTH, "thumb"),
        (&["video", "audio"][..], crate::media::DURATION, "media"),
    ] {
        match store.missing_meta(kinds, key, CATCH_UP) {
            Ok(waiting) if !waiting.is_empty() => {
                if let Err(why) = store.all_or_nothing(|| {
                    for id in &waiting {
                        store.enqueue(*id, job)?;
                    }
                    Ok(())
                }) {
                    note(&format!("unmeasured items could not queue {job}: {why}"));
                }
            }
            Ok(_) => {}
            Err(why) => note(&format!("what is unmeasured could not be looked at: {why}")),
        }
    }
}

fn sweep(store: &Store, thumbs: &Path) {
    let now = std::time::SystemTime::now();
    let _ = crate::dragging::sweep_dragged(&crate::dragging::where_dragged_go(), now);
    let _ = crate::opening::sweep_seen(&crate::opening::where_previews_go(), now);
    let _ = here::sweep_pastes(now);
    let Some(dir) = here::data_dir() else {
        return;
    };
    let path = cp_config::at(&dir);
    if !path.exists() {
        return;
    }
    sweep_as_kept(store, &path, thumbs);
}

fn sweep_as_kept(store: &Store, path: &Path, thumbs: &Path) {
    let kept = match cp_config::read(path) {
        Ok(kept) => kept,
        Err(why) => {
            note(&format!("what to keep could not be read: {why}"));
            return;
        }
    };
    let policy = policy_of(&kept);
    let swept = match store.sweep(&policy, crate::app::now_ms()) {
        Ok(swept) => swept,
        Err(why) => {
            note(&format!("room could not be made: {why}"));
            return;
        }
    };
    let drawings = match store.sweep_thumbs(thumbs) {
        Ok(gone) => gone,
        Err(why) => {
            note(&format!(
                "the thumbnails nobody shows could not be let go: {why}"
            ));
            0
        }
    };
    if swept.expired + swept.over_bytes + swept.orphans + drawings > 0 {
        note(&format!(
            "{} went by age, {} by room, {} blobs were left loose and {} thumbnails had no owner",
            swept.expired, swept.over_bytes, swept.orphans, drawings
        ));
    }
}

fn policy_of(kept: &cp_config::Config) -> cp_store::Policy {
    cp_store::Policy::keeping(kept.keeps_days, kept.images_quota_mb)
}

fn errand(store: &Store, thumbs: &Path, changed: &dyn Fn(i64)) -> bool {
    let at = crate::app::now_ms();
    if let Some(id) = first_waiting(store, "thumb", at) {
        return thumbed(store, id, at, thumbs, changed);
    }
    if let Some(id) = first_waiting(store, "ocr", at) {
        return read_out(store, id, at);
    }
    if let Some(id) = first_waiting(store, "media", at) {
        return measured(store, id, at, changed);
    }
    if let Some(id) = first_waiting(store, "folder", at) {
        return walked(store, id, at, changed);
    }
    grouped_some(store)
}

fn first_waiting(store: &Store, job: &str, at: i64) -> Option<i64> {
    match store.take_pending(job, at, 1) {
        Ok(waiting) => waiting.into_iter().next(),
        Err(why) => {
            note(&format!("the {job} queue could not be looked at: {why}"));
            None
        }
    }
}

fn thumbed(store: &Store, id: i64, at: i64, thumbs: &Path, changed: &dyn Fn(i64)) -> bool {
    let item = store.item(id).ok().flatten();
    let Some((png, sides)) = item.as_ref().and_then(thumb_and_size_of) else {
        return give_up(store, id, "thumb", "the thumbnail could not be drawn", at);
    };
    if let Some(sides) = sides {
        measured_sides(store, id, sides.width, sides.height);
    }
    let Some(landed) = written(thumbs, id, &png) else {
        return give_up(store, id, "thumb", "the thumbnail could not be stored", at);
    };
    match store.set_thumb(id, Some(&landed), at) {
        Ok(()) => changed(id),
        Err(why) => note(&format!("{id} has a thumbnail nobody wrote down: {why}")),
    }
    done(store, id, "thumb")
}

fn measured(store: &Store, id: i64, at: i64, changed: &dyn Fn(i64)) -> bool {
    let Some(path) = here::first_path_in_store(store, id) else {
        return done(store, id, "media");
    };
    let said = here::media_of(std::path::Path::new(&path));
    if said.is_empty() {
        return give_up(store, id, "media", "the shell knows nothing about it", at);
    }
    let mut written = false;
    for (key, value) in said {
        match store.set_meta(id, key, &value) {
            Ok(()) => written = true,
            Err(why) => note(&format!("{id} has a {key} nobody wrote down: {why}")),
        }
    }
    if written {
        changed(id);
    }
    done(store, id, "media")
}

fn grouped_some(store: &Store) -> bool {
    let waiting = match store.ungrouped(crate::group::AT_A_TIME) {
        Ok(waiting) => waiting,
        Err(why) => {
            note(&format!("what has no group could not be looked at: {why}"));
            return false;
        }
    };
    if waiting.is_empty() {
        return false;
    }
    if let Err(why) = store.all_or_nothing(|| {
        for (id, kind, preview) in &waiting {
            let key = crate::group::key_of(*kind, preview);
            let key = if key.is_empty() {
                crate::group::UNKNOWN
            } else {
                key.as_str()
            };
            store.set_group(*id, key)?;
        }
        Ok(())
    }) {
        note(&format!("a batch was left without groups: {why}"));
        return false;
    }
    true
}

fn walked(store: &Store, id: i64, at: i64, changed: &dyn Fn(i64)) -> bool {
    let Some(path) = here::first_path_in_store(store, id) else {
        return done(store, id, "folder");
    };
    let counting =
        cp_core::reading::begin(move || crate::folder::counted_in(std::path::Path::new(&path)));
    match counting.waited(crate::folder::PATIENCE) {
        cp_core::reading::Waited::Answered(Some(seen)) => {
            match store.set_meta(id, crate::folder::ENTRIES, &seen.to_string()) {
                Ok(()) => changed(id),
                Err(why) => note(&format!("{id} was counted and nobody wrote it down: {why}")),
            }
            done(store, id, "folder")
        }
        cp_core::reading::Waited::Answered(None) => {
            give_up(store, id, "folder", "the folder could not be read", at)
        }
        cp_core::reading::Waited::StillRunning => {
            give_up(store, id, "folder", "the folder did not answer in time", at)
        }
        cp_core::reading::Waited::Gone => give_up(
            store,
            id,
            "folder",
            "counting the folder did not survive",
            at,
        ),
    }
}

fn read_out(store: &Store, id: i64, at: i64) -> bool {
    if !here::ocr_available() {
        return done(store, id, "ocr");
    }
    let item = match store.item(id) {
        Ok(Some(item)) => item,
        Ok(None) => return done(store, id, "ocr"),
        Err(why) => {
            return give_up(
                store,
                id,
                "ocr",
                &format!("it could not be read in order to read it: {why}"),
                at,
            );
        }
    };
    let found = here::content_of(&item, None).image.and_then(here::text_in);
    if let Some(text) = found
        && let Err(why) = store.set_ocr_text(id, &text, at)
    {
        note(&format!("{id} was read and nobody wrote it down: {why}"));
    }
    done(store, id, "ocr")
}

fn thumb_and_size_of(item: &Item) -> Option<(Vec<u8>, Option<cp_core::thumbnail::Size>)> {
    let content = here::content_of(item, None);
    if let Some(image) = content.image {
        let (size, png) =
            cp_core::thumbnail::of_image_with_size(image, cp_core::thumbnail::MAX_SIDE)?;
        return Some((png, Some(size)));
    }
    let first = content.paths.first()?;
    let png = here::thumb_of_file(Path::new(first), SIDE)?;
    Some((png, None))
}

fn measured_sides(store: &Store, id: i64, width: u32, height: u32) {
    for (key, value) in [(crate::media::WIDTH, width), (crate::media::HEIGHT, height)] {
        if value > 0
            && let Err(why) = store.set_meta(id, key, &value.to_string())
        {
            note(&format!("{id} has a {key} nobody wrote down: {why}"));
        }
    }
}

fn written(dir: &Path, id: i64, png: &[u8]) -> Option<String> {
    static TURN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    std::fs::create_dir_all(dir).ok()?;
    let _ = cp_store::restrict(dir, 0o700);
    let landed = dir.join(format!("{id}.png"));
    let turn = TURN.fetch_add(1, Ordering::Relaxed);
    let staging = dir.join(format!("{id}.{}.{turn}.partial", std::process::id()));
    if std::fs::write(&staging, png).is_err() {
        let _ = std::fs::remove_file(&staging);
        return None;
    }
    let _ = cp_store::restrict(&staging, 0o600);
    if std::fs::rename(&staging, &landed).is_err() {
        let _ = std::fs::remove_file(&staging);
        return None;
    }
    Some(landed.to_string_lossy().into_owned())
}

fn done(store: &Store, id: i64, job: &str) -> bool {
    match store.work_done(id, job) {
        Ok(()) => true,
        Err(why) => {
            note(&format!("{id} is still in the {job} queue: {why}"));
            false
        }
    }
}

fn give_up(store: &Store, id: i64, job: &str, why: &str, at: i64) -> bool {
    match store.work_failed(id, job, why, at + LATER) {
        Ok(true) => true,
        Ok(false) => {
            note(&format!("{id} goes without {job} for good: {why}"));
            true
        }
        Err(trouble) => {
            note(&format!(
                "the {job} failure of {id} went unwritten: {trouble}"
            ));
            false
        }
    }
}

fn kept(store: &Store, notice: &mut Notice) -> Option<(i64, Option<Copied>)> {
    let before = here::sequence();
    let item = taken(here::capture_insisting(), here::unreadable, notice)?;
    let from = here::in_front();
    let id = keep(store, &item, crate::app::now_ms(), from.as_deref())?;
    let copied = Copied::of(before, here::sequence(), id, &item);
    if copied.is_none() && item.kind == Some(Kind::Image) && before.is_some() {
        note(&format!(
            "{id} changed while it was read, so a terminal gets no path for it"
        ));
    }
    Some((id, copied))
}

fn taken(
    captured: Captured,
    unreadable: fn() -> Option<Unreadable>,
    notice: &mut Notice,
) -> Option<Item> {
    let item = match captured {
        Captured::Kept(item) => {
            notice.readable_again();
            item
        }
        Captured::Refused(_) => {
            let from = here::in_front().unwrap_or_else(|| "an unknown app".to_owned());
            note(&format!(
                "a copy was dropped because the app it came from asked for that; in front was {from}"
            ));
            return None;
        }
        Captured::TooSlow => {
            note("a read of the clipboard never came back, however much we insisted");
            return None;
        }
        Captured::Busy => {
            note("the clipboard was held by another program every time we asked");
            return None;
        }
        Captured::Nothing => {
            notice.unreadable(unreadable());
            return None;
        }
        Captured::Superseded => return None,
    };
    Some(item)
}

#[derive(Default)]
struct Notice {
    told: bool,
    asked: bool,
}

impl Notice {
    fn readable_again(&mut self) {
        if std::mem::take(&mut self.told) {
            crate::note::well(Trouble::ClipboardDenied);
        }
    }

    fn unreadable(&mut self, blocked: Option<Unreadable>) {
        match blocked {
            Some(Unreadable::Denied) if !std::mem::replace(&mut self.told, true) => {
                crate::note::trouble(Trouble::ClipboardDenied, Unreadable::Denied.said());
            }
            Some(Unreadable::Asks) if !std::mem::replace(&mut self.asked, true) => {
                note(Unreadable::Asks.said());
            }
            _ => {}
        }
    }
}

fn keep(store: &Store, item: &Item, at: i64, from: Option<&str>) -> Option<i64> {
    if !item.is_comparable() {
        note("a copy with nothing readable in it was not stored, there was nothing to paste back");
        return None;
    }
    match store.record_capture(item, at, from, jobs_for(item), || {
        let preview = preview_of(item);
        let key = crate::group::key_of(item.kind, &preview);
        (name_for(at, item), preview, key)
    }) {
        Ok(id) => Some(id),
        Err(why) => {
            note(&format!("what was copied could not be stored: {why}"));
            None
        }
    }
}

fn preview_of(item: &Item) -> String {
    let content = here::content_of(item, None);
    if let Some(text) = content.text {
        return text.into_owned();
    }
    if !content.paths.is_empty() {
        return content.paths.join("\n");
    }
    String::new()
}

fn name_for(at: i64, _item: &Item) -> String {
    static TURN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let turn = TURN.fetch_add(1, Ordering::Relaxed);
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |it| it.subsec_nanos());
    format!("{at:x}-{since:08x}{turn:08x}")
}

fn jobs_for(item: &Item) -> &'static [&'static str] {
    match item.kind {
        Some(Kind::Image) if crate::media::first_path_of(item).is_some() => {
            &["thumb", "ocr", "media"]
        }
        Some(Kind::Image) => &["thumb", "ocr"],
        Some(Kind::Video) => &["thumb", "media"],
        Some(Kind::Audio) => &["thumb", "media"],
        Some(Kind::Folder) if here::THUMBNAILS_FILES => &["thumb", "folder"],
        Some(Kind::Folder) => &["folder"],
        Some(Kind::File) if here::THUMBNAILS_FILES => &["thumb"],
        _ => &[],
    }
}

#[cfg(test)]
#[path = "engine_test.rs"]
mod tests;
