use super::{More, Store};
use crate::Result;
use cp_core::item::Item;
use rusqlite::OptionalExtension;

impl Store {
    pub fn record_capture(
        &self,
        item: &Item,
        at: i64,
        source: Option<&str>,
        jobs: &[&str],
        describe: impl FnOnce() -> (String, String, String),
    ) -> Result<i64> {
        let hash = item.fingerprint() as i64;
        if item.is_comparable()
            && let Some(id) = self.id_for_hash(hash)?
        {
            self.reactivate(id, at)?;
            return Ok(id);
        }
        let (uuid, preview, group) = describe();
        self.insert_hashed(
            &uuid,
            item,
            &preview,
            at,
            &More {
                app: source,
                group: &group,
                jobs,
                ..Default::default()
            },
            hash,
        )
    }

    pub fn find_by_hash(&self, item: &Item) -> Result<Option<i64>> {
        if !item.is_comparable() {
            return Ok(None);
        }
        self.id_for_hash(item.fingerprint() as i64)
    }

    fn id_for_hash(&self, hash: i64) -> Result<Option<i64>> {
        Ok(self
            .db
            .prepare_cached(
                "SELECT id FROM items WHERE content_hash = ?1 AND deleted_at IS NULL LIMIT 1",
            )?
            .query_row([hash], |row| row.get(0))
            .optional()?)
    }
}
