use crate::Result;
use crate::store::{Clauses, Filter, Order};
use cp_core::search::{Matcher, Term, terms_of};
use cp_core::typo::{TypoQuery, tolerance};
use rusqlite::functions::FunctionFlags;
use rusqlite::{Connection, params_from_iter};
use std::cell::RefCell;

pub(crate) const EVERYWHERE: &str =
    "items.search_text, items.search_label, items.search_app, items.search_ocr";

const WORDLESS: &str =
    "(items.search_label = '' AND (items.kind IS 'image' OR items.search_text = ''))";

const WEIGHED: &str = "bm25(items_fts, 1.0, 2.0, 0.3, 0.5)";

const GUESSES: usize = 8;

const PHRASE_GAP: &str = "\u{1F}";

const MAX_BUCKET: usize = 64;
const VOCAB_CAP: usize = 200_000;

pub(crate) struct VocabCache {
    data_version: i64,
    total_changes: u64,
    buf: String,
    buckets: Vec<Vec<(u32, u32, i64)>>,
}

impl VocabCache {
    fn search(&self, queries: &[Option<TypoQuery>], near: &mut [Vec<(usize, i64, String)>]) {
        for (query, found) in queries.iter().zip(near.iter_mut()) {
            let Some(query) = query else {
                continue;
            };
            let lo = query.min_chars().min(MAX_BUCKET);
            let hi = query.max_chars().map_or(MAX_BUCKET, |m| m.min(MAX_BUCKET));
            for bucket in &self.buckets[lo..=hi] {
                for &(start, len, docs) in bucket {
                    let word = &self.buf[start as usize..(start + len) as usize];
                    if let Some(off) = query.distance_to(word)
                        && off > 0
                    {
                        found.push((off, -docs, word.to_owned()));
                    }
                }
            }
        }
    }
}

pub(crate) fn teach(db: &Connection) -> Result<()> {
    db.create_scalar_function(
        "cp_holds",
        5,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            let matcher = match ctx.get_aux::<Matcher>(4)? {
                Some(cached) => cached,
                None => {
                    let raw = ctx.get_raw(4).as_str()?;
                    ctx.set_aux(4, Matcher::new(&decode(raw)))?;
                    ctx.get_aux::<Matcher>(4)?
                        .ok_or_else(|| rusqlite::Error::UserFunctionError("matcher".into()))?
                }
            };
            let p0 = ctx.get_raw(0).as_str().unwrap_or("");
            let p1 = ctx.get_raw(1).as_str().unwrap_or("");
            let p2 = ctx.get_raw(2).as_str().unwrap_or("");
            let p3 = ctx.get_raw(3).as_str().unwrap_or("");
            Ok(matcher.holds_folded_parts(&[p0, p1, p2, p3]))
        },
    )?;
    db.execute_batch(
        "CREATE VIRTUAL TABLE IF NOT EXISTS temp.items_vocab
             USING fts5vocab(main, items_fts, row);",
    )?;
    Ok(())
}

pub(crate) fn fts_expression(terms: &[Term]) -> Option<String> {
    let quoted = |word: &str| format!("\"{}\"", word.replace('"', "\"\""));
    let groups: Vec<String> = terms
        .iter()
        .map(|term| {
            let mut ways = vec![quoted(&term.text)];
            if !term.whole {
                ways.push(quoted(&term.text) + "*");
            }
            ways.extend(term.alike.iter().map(|word| quoted(word)));
            if ways.len() == 1 {
                ways.remove(0)
            } else {
                format!("({})", ways.join(" OR "))
            }
        })
        .collect();
    (!groups.is_empty()).then(|| groups.join(" AND "))
}

pub(crate) fn encode(terms: &[Term]) -> String {
    terms
        .iter()
        .map(|term| {
            let mark = if term.whole { "w" } else { "o" };
            let text = term.text.replace(' ', PHRASE_GAP);
            [mark, text.as_str()]
                .into_iter()
                .chain(term.alike.iter().map(String::as_str))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn decode(text: &str) -> Vec<Term> {
    text.lines()
        .filter_map(|line| {
            let mut words = line.split(' ');
            let whole = words.next()? == "w";
            let text = words.next()?.replace(PHRASE_GAP, " ");
            Some(Term {
                text,
                whole,
                alike: words.map(str::to_owned).collect(),
            })
        })
        .collect()
}

pub(crate) fn rank_of(filter: &Filter, terms: &[Term]) -> Option<String> {
    if terms.is_empty() {
        return None;
    }
    Some(if filter.order == Order::Recent {
        format!("(CASE WHEN {WORDLESS} THEN 1000000.0 ELSE 0.0 END + {WEIGHED})")
    } else {
        WORDLESS.into()
    })
}

pub(crate) fn has_exact_match(db: &Connection, filter: &Filter, typed: &[Term]) -> Result<bool> {
    let Some(clauses) = Clauses::of(filter, typed, false, true) else {
        return Ok(true);
    };
    let sql = format!("SELECT EXISTS (SELECT 1 {})", clauses.source());
    let mut stmt = db.prepare_cached(&sql)?;
    Ok(stmt.query_row(params_from_iter(clauses.bound.iter()), |row| row.get(0))?)
}

pub(crate) fn terms_for(
    db: &Connection,
    cache: &RefCell<Option<VocabCache>>,
    filter: &Filter,
) -> Result<Option<Vec<Term>>> {
    let typed = filter.query.as_deref().map(terms_of).unwrap_or_default();
    if typed.iter().all(|term| tolerance(&term.text) == 0) {
        return Ok(Some(typed));
    }
    if has_exact_match(db, filter, &typed)? {
        return Ok(Some(typed));
    }
    guessed(db, cache, typed)
}

pub(crate) fn guessed(
    db: &Connection,
    cache: &RefCell<Option<VocabCache>>,
    mut terms: Vec<Term>,
) -> Result<Option<Vec<Term>>> {
    let queries: Vec<Option<TypoQuery>> = terms
        .iter()
        .map(|term| TypoQuery::new(&term.text, !term.whole))
        .collect();
    if queries.iter().all(Option::is_none) {
        return Ok(None);
    }
    let mut near: Vec<Vec<(usize, i64, String)>> = vec![Vec::new(); terms.len()];
    let data_version: i64 = db
        .prepare_cached("PRAGMA data_version")?
        .query_row([], |row| row.get(0))?;
    let total_changes = db.total_changes();
    let hit = {
        let held = cache.borrow();
        if let Some(vocab) = held.as_ref()
            && vocab.data_version == data_version
            && vocab.total_changes == total_changes
        {
            vocab.search(&queries, &mut near);
            true
        } else {
            false
        }
    };
    if !hit {
        let mut buf = String::new();
        let mut buckets: Vec<Vec<(u32, u32, i64)>> = vec![Vec::new(); MAX_BUCKET + 1];
        let mut kept = 0usize;
        let mut cacheable = true;
        let mut stmt =
            db.prepare_cached("SELECT term, doc FROM temp.items_vocab WHERE length(term) >= 3")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let word = row.get_ref(0)?.as_str().map_err(rusqlite::Error::from)?;
            let docs: i64 = row.get(1)?;
            for (query, found) in queries.iter().zip(near.iter_mut()) {
                if let Some(query) = query
                    && let Some(off) = query.distance_to(word)
                    && off > 0
                {
                    found.push((off, -docs, word.to_owned()));
                }
            }
            if cacheable {
                if kept >= VOCAB_CAP || buf.len() + word.len() > 16 * 1024 * 1024 {
                    cacheable = false;
                    buf = String::new();
                    buckets = Vec::new();
                } else {
                    let start = buf.len() as u32;
                    buf.push_str(word);
                    let char_len = if word.is_ascii() {
                        word.len()
                    } else {
                        word.chars().count()
                    };
                    buckets[char_len.min(MAX_BUCKET)].push((start, word.len() as u32, docs));
                    kept += 1;
                }
            }
        }
        *cache.borrow_mut() = cacheable.then_some(VocabCache {
            data_version,
            total_changes,
            buf,
            buckets,
        });
    }
    for (term, mut found) in terms.iter_mut().zip(near) {
        found.sort();
        term.alike = found
            .into_iter()
            .take(GUESSES)
            .map(|(_, _, word)| word)
            .collect();
    }
    let any = terms.iter().any(|term| !term.alike.is_empty());
    Ok(any.then_some(terms))
}

pub(crate) fn preview_chars(text: &str) -> String {
    if text.len() <= crate::PREVIEW_CHARS {
        return text.to_owned();
    }
    match text.char_indices().nth(crate::PREVIEW_CHARS) {
        Some((end, _)) => text[..end].to_owned(),
        None => text.to_owned(),
    }
}

pub(crate) fn bound_key(order: Order, key: &str) -> Box<dyn rusqlite::types::ToSql> {
    match order {
        Order::ByGroup => Box::new(key.to_owned()),
        Order::Recent | Order::MostPasted | Order::LastUsed => {
            Box::new(key.parse::<i64>().unwrap_or(i64::MIN))
        }
    }
}

fn page_columns(preview: &str) -> String {
    format!(
        "items.id, items.modified_at, items.created_at, items.kind,
         {preview}, items.app_source, items.label,
         items.card_color, items.thumb_path, items.paste_count, items.last_used_at,
         items.broken_since, items.pinned"
    )
}

pub(crate) fn page_sql(clauses: &Clauses, key: &str) -> String {
    let preview = format!("SUBSTR(items.preview_text, 1, {})", crate::PREVIEW_CHARS);
    format!(
        "SELECT {}, '', page.key, '', items.group_key, 0
         FROM (SELECT items.id AS id, {key} AS key {}
               ORDER BY {key} DESC, items.id DESC LIMIT ?) AS page
         JOIN items ON items.id = page.id
         ORDER BY page.key DESC, page.id DESC",
        page_columns(&preview),
        clauses.source()
    )
}

pub(crate) fn ranked_sql(clauses: &Clauses, key: &str, rank: &str, resumed: bool) -> String {
    let cols = page_columns("''");
    if resumed {
        format!(
            "SELECT {cols}, COALESCE(items.ocr_text, items.search_ocr), page.key,
                    items.preview_text, items.group_key, page.rank
             FROM (SELECT id, key, rank
                   FROM (SELECT items.id AS id, {key} AS key, {rank} AS rank {} LIMIT -1 OFFSET 0) AS found
                   WHERE rank > ? OR (rank = ? AND (key < ? OR (key = ? AND id < ?)))
                   ORDER BY rank, key DESC, id DESC LIMIT ?) AS page
             JOIN items ON items.id = page.id
             ORDER BY page.rank, page.key DESC, page.id DESC",
            clauses.source()
        )
    } else {
        format!(
            "SELECT {cols}, COALESCE(items.ocr_text, items.search_ocr), page.key,
                    items.preview_text, items.group_key, page.rank
             FROM (SELECT items.id AS id, {key} AS key, {rank} AS rank {}
                   ORDER BY rank, key DESC, id DESC LIMIT ?) AS page
             JOIN items ON items.id = page.id
             ORDER BY page.rank, page.key DESC, page.id DESC",
            clauses.source()
        )
    }
}

#[cfg(test)]
#[path = "seek_test.rs"]
mod tests;
