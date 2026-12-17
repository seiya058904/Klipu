use super::{Clauses, Facet, Filter, Store};
use crate::Result;
use crate::seek::terms_for;
use cp_core::kind::Kind;
use rusqlite::params_from_iter;
use std::cmp::Reverse;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize)]
pub struct Glance {
    pub items: i64,
    pub today: i64,
    pub pinned: i64,
    pub bytes: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Summary {
    pub facets: Vec<Facet>,
    pub pinned: i64,
    pub shown: i64,
}

impl Store {
    pub fn glance(&self, since: i64) -> Result<Glance> {
        let usage = self.usage()?;
        let today: i64 = self
            .db
            .prepare_cached(
                "SELECT COUNT(*) FROM items WHERE modified_at >= ?1 AND deleted_at IS NULL",
            )?
            .query_row([since], |row| row.get(0))?;
        let pinned: i64 = self
            .db
            .prepare_cached("SELECT COUNT(*) FROM items WHERE pinned = 1 AND deleted_at IS NULL")?
            .query_row([], |row| row.get(0))?;
        Ok(Glance {
            items: usage.items,
            today,
            pinned,
            bytes: usage.bytes,
        })
    }

    pub fn summary(&self, base: &Filter, full: &Filter) -> Result<Summary> {
        let Some(terms) = terms_for(&self.db, &self.vocab, base)? else {
            return Ok(Summary::default());
        };
        let Some(clauses) = Clauses::of(base, &terms, false, true) else {
            return Ok(Summary::default());
        };
        let sql = format!(
            "SELECT items.kind, items.pinned, COUNT(*) {} GROUP BY items.kind, items.pinned",
            clauses.source()
        );
        let mut stmt = self.db.prepare_cached(&sql)?;
        let mut rows = stmt.query(params_from_iter(clauses.bound.iter()))?;
        let mut by_kind = [0i64; Kind::ALL.len()];
        let mut pinned = 0i64;
        let mut shown = 0i64;
        while let Some(row) = rows.next()? {
            let kind_name = row
                .get_ref(0)?
                .as_str_or_null()
                .map_err(rusqlite::Error::from)?;
            let kind = kind_name.and_then(Kind::from_name);
            let is_pinned = row.get::<_, i64>(1)? == 1;
            let count: i64 = row.get(2)?;
            if is_pinned {
                pinned += count;
            }
            if let Some(kind) = kind {
                by_kind[kind as usize] += count;
            }
            let kind_matches =
                full.kinds.is_empty() || kind.is_some_and(|k| full.kinds.contains(&k));
            let pin_matches = !full.pinned_only || is_pinned;
            if kind_matches && pin_matches {
                shown += count;
            }
        }
        drop(rows);
        drop(stmt);
        if pinned == 0 && !base.pinned_only && base.query.is_some() {
            pinned = self.count_matching(&Filter {
                pinned_only: true,
                ..base.clone()
            })?;
        }
        if full.pinned_only && !base.pinned_only && shown == 0 && full.query.is_some() {
            shown = self.count_matching(full)?;
        }
        let mut facets: Vec<Facet> = Kind::ALL
            .into_iter()
            .filter_map(|kind| {
                let count = by_kind[kind as usize];
                (count > 0).then_some(Facet { kind, count })
            })
            .collect();
        facets.sort_by_key(|facet| (Reverse(facet.count), facet.kind.as_str()));
        Ok(Summary {
            facets,
            pinned,
            shown,
        })
    }
}
