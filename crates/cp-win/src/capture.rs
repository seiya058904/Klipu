pub use cp_core::capture::Captured;
use cp_core::capture::insisting_afresh;
use cp_core::dib;
use cp_core::formats::{Family, Refusal, Take};
use cp_core::item::{BLOB_UP_TO, Format, Item, Payload, SYNTHETIC_IMAGE};
use cp_core::kind::{self, Kind};
use cp_core::reading;
use cp_win_sys::clipboard::{self, Clipboard, ReadBytes};
use cp_win_sys::formats::name_of;
use cp_win_sys::writing::text_of;

pub use crate::drop::paths_in;
use crate::formats::CATALOG;
use crate::virtual_files::{self, CONTENTS, DESCRIPTOR};

pub const PATIENCE: std::time::Duration = std::time::Duration::from_millis(400);

const _: () = assert!(PATIENCE.as_millis() > cp_win_sys::reading::PATIENCE.as_millis());
const _: () = assert!(PATIENCE.as_millis() < 30_000);

pub fn capture_within(patience: std::time::Duration) -> Captured {
    let counted = clipboard::reading();
    reading::anything_within(patience, move || capture_counted(&counted))
        .unwrap_or(Captured::TooSlow)
}

pub fn capture_insisting(patience: std::time::Duration, retry: cp_core::watch::Retry) -> Captured {
    insisting_afresh(
        retry,
        patience,
        std::time::Duration::ZERO,
        sequence_now,
        begin_counted,
    )
}

fn begin_counted() -> reading::Pending<Captured> {
    let counted = clipboard::reading();
    reading::begin(move || capture_counted(&counted))
}

pub fn capture_now() -> Captured {
    let counted = clipboard::reading();
    capture_counted(&counted)
}

fn capture_counted(counted: &clipboard::Reading) -> Captured {
    capture_counted_then(counted, || {})
}

fn capture_counted_then(counted: &clipboard::Reading, after_the_lock: impl FnOnce()) -> Captured {
    let (captured, generation) = match Clipboard::within(counted) {
        Some(clipboard) => {
            let captured = capture(&clipboard);
            (captured, clipboard.generation())
        }
        None => (Captured::Busy, None),
    };
    let Captured::Kept(item) = captured else {
        return captured;
    };
    if !awaits_virtual_contents(&item) {
        return Captured::Kept(item);
    }
    after_the_lock();
    of_one_generation(item, generation, clipboard::sequence, with_virtual_contents)
}

fn of_one_generation(
    item: Item,
    held: Option<i64>,
    now: impl Fn() -> Option<i64>,
    read_contents: impl FnOnce(Item) -> Item,
) -> Captured {
    let unchanged = || held.is_some() && now() == held;
    if !unchanged() {
        return Captured::Superseded;
    }
    let item = read_contents(item);
    if !unchanged() {
        return Captured::Superseded;
    }
    Captured::Kept(item)
}

fn sequence_now() -> i64 {
    clipboard::sequence().unwrap_or(i64::MIN)
}

pub fn capture(clipboard: &Clipboard) -> Captured {
    let ids = clipboard.offered();
    if ids.is_empty() {
        return Captured::Nothing;
    }
    let names: Vec<String> = ids.iter().map(|id| name_of(*id)).collect();
    let offered: Vec<&str> = names.iter().map(String::as_str).collect();

    if let Some(refusal) = CATALOG.refusal(&offered) {
        return Captured::Refused(refusal);
    }
    if let Some(refusal) = asked_not_to_be_kept(clipboard, &ids, &names) {
        return Captured::Refused(refusal);
    }

    let virtual_only = virtual_files::offered_without_a_drop(&offered);
    let family = CATALOG
        .classify(&offered)
        .or_else(|| virtual_only.then_some(Family::Files));
    let mut formats: Vec<Format> = Vec::new();
    for (id, name) in ids.iter().zip(&names) {
        if formats.iter().any(|kept| kept.id == *name) {
            continue;
        }
        let payload = payload_for(family, name, &offered, || {
            clipboard.bytes_up_to(*id, BLOB_UP_TO)
        });
        formats.push(Format {
            id: name.clone(),
            payload,
        });
    }
    if family != Some(Family::Files)
        && let Some(png) = transcoded_image(clipboard, &ids, &names, &offered, &formats)
    {
        formats.push(png);
    }
    if virtual_only {
        announce_virtual_files(clipboard, &ids, &names, &mut formats);
    }

    Captured::Kept(Item {
        kind: refine(family, &formats),
        formats,
    })
}

fn asked_not_to_be_kept(clipboard: &Clipboard, ids: &[u32], names: &[String]) -> Option<Refusal> {
    ids.iter().zip(names).find_map(|(id, name)| {
        if !CATALOG.denied_when_zero.contains(&name.as_str()) {
            return None;
        }
        let value = read(clipboard, *id).unwrap_or_default();
        CATALOG.declines(name, &value)
    })
}

fn payload_for(
    family: Option<Family>,
    name: &str,
    offered: &[&str],
    read_bytes: impl FnOnce() -> ReadBytes,
) -> Payload {
    if CATALOG.decide_in(family, name) != Take::Payload {
        return Payload::Announced { size: None };
    }
    if CATALOG.costlier_twin(name, offered) {
        return Payload::Announced { size: None };
    }
    match read_bytes() {
        ReadBytes::Bytes(bytes) => Payload::stored(bytes),
        ReadBytes::TooBig { size } => Payload::TooBig { size },
        ReadBytes::Missing => Payload::Absent,
    }
}

fn read(clipboard: &Clipboard, id: u32) -> Option<Vec<u8>> {
    match clipboard.bytes_up_to(id, BLOB_UP_TO) {
        ReadBytes::Bytes(bytes) => Some(bytes),
        ReadBytes::TooBig { .. } | ReadBytes::Missing => None,
    }
}

fn transcoded_image(
    clipboard: &Clipboard,
    ids: &[u32],
    names: &[String],
    offered: &[&str],
    formats: &[Format],
) -> Option<Format> {
    let chosen = CATALOG.preferred_image(offered)?;
    if !chosen.starts_with("CF_DIB") {
        return None;
    }
    if let Some(existing) = formats.iter().find(|one| one.id == chosen) {
        match &existing.payload {
            Payload::Inline(raw) | Payload::Blob(raw) => {
                let png = dib::to_png(raw)?;
                return Some(Format {
                    id: SYNTHETIC_IMAGE.into(),
                    payload: Payload::stored(png),
                });
            }
            Payload::TooBig { size } if *size <= dib::LARGEST_BITMAP => {}
            _ => return None,
        }
    }
    let id = ids
        .iter()
        .zip(names)
        .find(|(_, name)| name.as_str() == chosen)
        .map(|(id, _)| *id)?;
    let ReadBytes::Bytes(raw) = clipboard.bytes_up_to(id, dib::LARGEST_BITMAP) else {
        return None;
    };
    let png = dib::to_png(&raw)?;
    Some(Format {
        id: SYNTHETIC_IMAGE.into(),
        payload: Payload::stored(png),
    })
}

fn announce_virtual_files(
    clipboard: &Clipboard,
    ids: &[u32],
    names: &[String],
    formats: &mut Vec<Format>,
) {
    let descriptor_id = ids
        .iter()
        .zip(names)
        .find(|(_, name)| name.as_str() == DESCRIPTOR)
        .map(|(id, _)| *id);
    let Some(descriptor) = descriptor_id.and_then(|id| read(clipboard, id)) else {
        return;
    };
    let described = virtual_files::described_in(&descriptor);
    if described.is_empty() {
        return;
    }
    if let Some(slot) = formats.iter_mut().find(|one| one.id == DESCRIPTOR) {
        slot.payload = Payload::stored(descriptor);
    }
    for (index, one) in described.iter().enumerate() {
        if one.is_dir {
            continue;
        }
        formats.push(Format {
            id: virtual_files::contents_id(index),
            payload: match one.size {
                Some(size) if size > BLOB_UP_TO as u64 => Payload::TooBig {
                    size: usize::try_from(size).unwrap_or(usize::MAX),
                },
                _ => Payload::Absent,
            },
        });
    }
}

fn awaits_virtual_contents(item: &Item) -> bool {
    item.formats.iter().any(|one| {
        matches!(one.payload, Payload::Absent) && virtual_files::index_of(&one.id).is_some()
    })
}

fn with_virtual_contents(item: Item) -> Item {
    let Some(described) = bytes_of(&item.formats, DESCRIPTOR).map(virtual_files::described_in)
    else {
        return item;
    };
    let Some(contents_id) = cp_win_sys::formats::id_of(CONTENTS) else {
        return item;
    };
    let wanted: Vec<usize> = item
        .formats
        .iter()
        .filter(|one| matches!(one.payload, Payload::Absent))
        .filter_map(|one| virtual_files::index_of(&one.id))
        .collect();
    if wanted.is_empty() {
        return item;
    }
    let delivered =
        cp_win_sys::ole::indexed_contents_for(contents_id, described.len(), &wanted, BLOB_UP_TO);
    filled_with(item, &described, &delivered)
}

fn filled_with(
    mut item: Item,
    described: &[virtual_files::Described],
    delivered: &[Option<Vec<u8>>],
) -> Item {
    for format in &mut item.formats {
        if !matches!(format.payload, Payload::Absent) {
            continue;
        }
        let Some(index) = virtual_files::index_of(&format.id) else {
            continue;
        };
        let Some(bytes) = delivered.get(index).and_then(Clone::clone) else {
            continue;
        };
        let promised_more = bytes.is_empty()
            && described
                .get(index)
                .and_then(|one| one.size)
                .is_some_and(|size| size > 0);
        if !promised_more {
            format.payload = Payload::stored(bytes);
        }
    }
    item
}

fn refine(family: Option<Family>, formats: &[Format]) -> Option<Kind> {
    match family? {
        Family::Image => Some(Kind::Image),
        Family::Text => {
            let text = bytes_of(formats, "CF_UNICODETEXT").and_then(text_of);
            Some(text.as_deref().map_or(Kind::Text, kind::classify_text))
        }
        Family::Files => Some(match first_path(formats) {
            Some(path) => {
                let name = path.rsplit(['\\', '/']).next().unwrap_or(&path).to_owned();
                kind::classify_file(&name, path.ends_with('\\'))
            }
            None => first_described(formats)
                .map_or(Kind::File, |one| kind::classify_file(&one.name, one.is_dir)),
        }),
    }
}

fn first_described(formats: &[Format]) -> Option<virtual_files::Described> {
    let descriptor = bytes_of(formats, DESCRIPTOR)?;
    virtual_files::described_in(descriptor).into_iter().next()
}

fn bytes_of<'a>(formats: &'a [Format], id: &str) -> Option<&'a [u8]> {
    formats
        .iter()
        .find(|one| one.id == id)
        .and_then(|one| match &one.payload {
            Payload::Inline(bytes) | Payload::Blob(bytes) => Some(bytes.as_slice()),
            _ => None,
        })
}

fn first_path(formats: &[Format]) -> Option<String> {
    let drop = bytes_of(formats, "CF_HDROP")?;
    paths_in(drop).into_iter().next()
}

#[cfg(test)]
#[path = "capture_test.rs"]
mod tests;
