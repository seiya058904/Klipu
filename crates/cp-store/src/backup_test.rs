use super::*;

fn quietly(_what: &str) {}
use cp_core::item::{Format, Item, Payload, SYNTHETIC_IMAGE, SYNTHETIC_TEXT};
use cp_core::kind::Kind;

#[test]
fn long_texts_keep_tail_search_and_complete_payloads_after_restoring() {
    let (there, source) = somewhere("history.db");
    let texts = [
        format!("{} uniqueendingmarker", "prefix ".repeat(400)),
        format!("{}中文尾部唯一词", "前文".repeat(25_000)),
    ];
    for (index, value) in texts.iter().enumerate() {
        let item = Item {
            kind: Some(Kind::Text),
            formats: vec![Format {
                id: SYNTHETIC_TEXT.into(),
                payload: Payload::stored(value.as_bytes().to_vec()),
            }],
        };
        source
            .insert_item(&format!("long-{index}"), &item, value, 1000)
            .unwrap();
    }
    let backup = there.path().join("long.cpbackup");
    write(&source, &backup, 2000).unwrap();
    let (_here, target) = somewhere("history.db");
    assert_eq!(bring(&backup, &target, 3000, &quietly).unwrap().added, 2);
    for (query, full) in ["uniqueendingmarker", "尾部唯一"].iter().zip(&texts) {
        let rows = target
            .list(
                &crate::Filter {
                    query: Some((*query).into()),
                    ..Default::default()
                },
                100,
                None,
            )
            .unwrap()
            .rows;
        assert_eq!(rows.len(), 1);
        assert_eq!(
            target
                .payload_of(rows[0].id, SYNTHETIC_TEXT)
                .unwrap()
                .unwrap(),
            full.as_bytes()
        );
        assert_eq!(rows[0].preview.chars().count(), crate::PREVIEW_CHARS);
    }
    assert_eq!(bring(&backup, &target, 4000, &quietly).unwrap().already, 2);
}

#[test]
fn importing_again_repairs_old_truncated_indexes_and_keeps_local_labels() {
    let (there, source) = somewhere("history.db");
    let value = format!("{} 末尾标记", "前文".repeat(1500));
    let item = text(&value);
    source.insert_item("long", &item, &value, 1000).unwrap();
    let backup = there.path().join("long.cpbackup");
    write(&source, &backup, 2000).unwrap();
    let (_here, target) = somewhere("history.db");
    let id = target.insert_item("already", &item, "前文", 500).unwrap();
    target.set_label(id, Some("本地名称"), 600).unwrap();
    target.set_ocr_text(id, "本地识别", 700).unwrap();
    let prepared = Prepared::open(&backup).unwrap();
    assert_eq!(
        prepared
            .preview(&target, &crate::Policy::default(), 3000)
            .unwrap()
            .repaired,
        1
    );
    let result = prepared.bring(&target, 3000, &quietly).unwrap();
    assert_eq!((result.added, result.already, result.repaired), (0, 1, 1));
    assert!(
        target
            .matches(
                &crate::Filter {
                    query: Some("尾标".into()),
                    ..Default::default()
                },
                id
            )
            .unwrap()
    );
    assert_eq!(target.label_of(id).unwrap().as_deref(), Some("本地名称"));
    assert_eq!(target.ocr_text(id).unwrap().as_deref(), Some("本地识别"));
    assert_eq!(only_row(&target).created_at, 500);
}

#[test]
fn an_incomplete_backup_distinguishes_partial_content_from_unrecoverable_items() {
    let (there, source) = somewhere("history.db");
    source.insert_item("image", &heavy(), "", 1000).unwrap();
    let mut mixed = text("readable fallback");
    mixed.formats.push(heavy().formats.remove(0));
    source
        .insert_item("mixed", &mixed, "readable fallback", 1001)
        .unwrap();
    let backup = there.path().join("missing.cpbackup");
    write(&source, &backup, 2000).unwrap();
    let copy = Connection::open(&backup).unwrap();
    copy.execute("UPDATE backup_blobs SET bytes = X'01'", [])
        .unwrap();
    drop(copy);
    let (_here, target) = somewhere("history.db");
    let prepared = Prepared::open(&backup).unwrap();
    let preview = prepared
        .preview(&target, &crate::Policy::default(), 3000)
        .unwrap();
    assert_eq!((preview.added, preview.partial, preview.refused), (1, 1, 1));
    let result = prepared.bring(&target, 3000, &quietly).unwrap();
    assert_eq!((result.added, result.partial, result.refused), (1, 1, 1));
    assert_eq!(
        target
            .payload_of(only_row(&target).id, SYNTHETIC_TEXT)
            .unwrap()
            .unwrap(),
        b"readable fallback"
    );
}

#[test]
fn a_prepared_backup_is_the_reviewed_snapshot_even_if_the_file_changes() {
    let (there, source) = somewhere("history.db");
    source
        .insert_item("original", &text("original"), "original", 1)
        .unwrap();
    let backup = there.path().join("snapshot.cpbackup");
    write(&source, &backup, 2).unwrap();
    let prepared = Prepared::open(&backup).unwrap();
    source
        .insert_item("later", &text("later"), "later", 3)
        .unwrap();
    write(&source, &backup, 4).unwrap();
    let (_here, target) = somewhere("history.db");
    assert_eq!(
        prepared
            .preview(&target, &crate::Policy::default(), 5)
            .unwrap()
            .added,
        1
    );
    assert_eq!(prepared.bring(&target, 5, &quietly).unwrap().added, 1);
    assert_eq!(only_row(&target).preview, "original");
}

#[test]
fn the_preview_warns_before_age_and_quota_can_discard_imports() {
    let (there, source) = somewhere("history.db");
    source.insert_item("old", &text("old"), "old", 1).unwrap();
    let pin = source.insert_item("pinned", &heavy(), "", 2).unwrap();
    source.set_pinned(pin, true, 2).unwrap();
    let deleted = source
        .insert_item("deleted", &text("gone"), "gone", 3)
        .unwrap();
    source.mark_deleted(deleted, 4).unwrap();
    let backup = there.path().join("old.cpbackup");
    assert_eq!(write(&source, &backup, 5).unwrap().items, 2);
    let (_here, target) = somewhere("history.db");
    let prepared = Prepared::open(&backup).unwrap();
    let policy = crate::Policy {
        keep_for: Some(30 * crate::A_DAY),
        bytes_at_most: Some(1),
        ..Default::default()
    };
    let preview = prepared
        .preview(&target, &policy, 40 * crate::A_DAY)
        .unwrap();
    assert_eq!((preview.added, preview.expires), (2, 1));
    assert!(preview.bytes_after > preview.quota.unwrap());
    assert_eq!(target.count().unwrap(), 0);
    prepared
        .bring(&target, 40 * crate::A_DAY, &quietly)
        .unwrap();
    assert_eq!(target.sweep(&policy, 40 * crate::A_DAY).unwrap().expired, 1);
    assert_eq!(target.count().unwrap(), 1);
    assert!(only_row(&target).pinned);
}

#[test]
fn a_preview_only_needs_renewed_consent_when_the_risk_increases() {
    let before = Preview {
        bytes_after: 10,
        quota: Some(100),
        keep_for: Some(30),
        ..Default::default()
    };
    assert!(
        !Preview {
            bytes_after: 20,
            ..before
        }
        .needs_review_after(&before)
    );
    assert!(
        Preview {
            bytes_after: 101,
            ..before
        }
        .needs_review_after(&before)
    );
    assert!(
        Preview {
            expires: 1,
            ..before
        }
        .needs_review_after(&before)
    );
    assert!(
        Preview {
            keep_for: Some(7),
            ..before
        }
        .needs_review_after(&before)
    );
    let warned = Preview {
        bytes_after: 101,
        ..before
    };
    assert!(
        !Preview {
            bytes_after: 102,
            ..warned
        }
        .needs_review_after(&warned)
    );
}

fn text(what: &str) -> Item {
    Item {
        kind: Some(Kind::Text),
        formats: vec![Format {
            id: SYNTHETIC_TEXT.into(),
            payload: Payload::Inline(what.as_bytes().to_vec()),
        }],
    }
}

fn heavy() -> Item {
    Item {
        kind: Some(Kind::Image),
        formats: vec![Format {
            id: SYNTHETIC_IMAGE.into(),
            payload: Payload::Blob(vec![7u8; cp_core::item::INLINE_UP_TO + 64]),
        }],
    }
}

#[cfg(target_os = "windows")]
fn files(paths: &[&str]) -> Item {
    Item {
        kind: Some(Kind::File),
        formats: vec![Format {
            id: "CF_HDROP".into(),
            payload: Payload::Inline(paths.join("\0").into_bytes()),
        }],
    }
}

fn somewhere(name: &str) -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().expect("a folder");
    let store = Store::open(&dir.path().join(name)).expect("opened");
    (dir, store)
}

#[test]
fn a_fake_secret_crosses_a_backup_without_being_redacted() {
    let (there, store) = somewhere("history.db");
    let secret = "AKIAFAKEFAKEFAKEFAKE";
    store
        .insert_item("uuid-secret", &text(secret), secret, 1_000)
        .expect("stored");
    let backup = there.path().join("mine.cpbackup");
    write(&store, &backup, 1_000).expect("exported");
    drop(store);

    let (_here, landed) = somewhere("history.db");
    let brought = bring(&backup, &landed, 5_000, &quietly).expect("imported");
    assert_eq!(brought.added, 1);
    let id = landed
        .find_by_hash(&text(secret))
        .expect("searched")
        .expect("is here");
    let payload = landed
        .payload_of(id, SYNTHETIC_TEXT)
        .expect("read")
        .expect("the text is there");
    assert_eq!(
        payload,
        secret.as_bytes(),
        "a backup is a full, unfiltered copy; nothing here recognises or strips a secret \
         before it is written to the .cpbackup file"
    );
}

#[test]
fn what_was_kept_travels_whole_from_one_machine_to_another() {
    let (there, store) = somewhere("history.db");
    store
        .insert_item("one", &text("the first thing"), "the first thing", 1_000)
        .expect("stored");
    let heavy_id = store
        .insert_item("two", &heavy(), "", 2_000)
        .expect("stored");
    store.set_pinned(heavy_id, true, 2_000).expect("pinned");
    let backup = there.path().join("mine.cpbackup");
    let made = write(&store, &backup, 3_000).expect("exported");
    assert_eq!(made.items, 2);
    assert_eq!(made.blobs, 1, "the blob had to travel along");
    assert!(made.bytes > 0);
    drop(store);

    let taken = read(&backup).expect("read");
    assert_eq!(taken.format, FORMAT);
    assert_eq!(taken.items, 2);
    assert_eq!(taken.written_at, 3_000);

    let (_here, landed) = somewhere("history.db");
    let brought = bring(&backup, &landed, 4_000, &quietly).expect("imported");
    assert_eq!(brought.added, 2);
    assert_eq!(brought.already, 0);
    assert_eq!(landed.count().expect("counted"), 2);
    let page = landed
        .list(&crate::Filter::default(), 10, None)
        .expect("listed");
    let picture = page
        .rows
        .iter()
        .find(|one| one.kind == Some(Kind::Image))
        .expect("the image arrived");
    assert!(picture.pinned, "what was pinned is still pinned");
    let payload = landed
        .payload_of(picture.id, SYNTHETIC_IMAGE)
        .expect("read")
        .expect("the blob is there");
    assert_eq!(payload.len(), cp_core::item::INLINE_UP_TO + 64);
}

#[test]
fn importing_adds_and_never_takes_away_what_was_already_there() {
    let (there, store) = somewhere("history.db");
    store
        .insert_item("one", &text("from the backup"), "from the backup", 1_000)
        .expect("stored");
    let backup = there.path().join("mine.cpbackup");
    write(&store, &backup, 1_000).expect("exported");
    drop(store);

    let (_here, landed) = somewhere("history.db");
    for (at, what) in [(1, "one"), (2, "two"), (3, "three")] {
        landed
            .insert_item(&format!("v{at}"), &text(what), what, at)
            .expect("stored");
    }
    let brought = bring(&backup, &landed, 5_000, &quietly).expect("imported");
    assert_eq!(brought.added, 1);
    assert_eq!(
        landed.count().expect("counted"),
        4,
        "none of what was already there went away"
    );
}

#[test]
fn the_same_copy_brought_twice_does_not_double_anything() {
    let (there, store) = somewhere("history.db");
    store
        .insert_item("one", &text("something"), "something", 1_000)
        .expect("stored");
    store
        .insert_item("two", &text("something else"), "something else", 2_000)
        .expect("stored");
    let backup = there.path().join("mine.cpbackup");
    write(&store, &backup, 1_000).expect("exported");
    drop(store);

    let (_here, landed) = somewhere("history.db");
    let first = bring(&backup, &landed, 3_000, &quietly).expect("imported");
    let again = bring(&backup, &landed, 4_000, &quietly).expect("imported again");
    assert_eq!(first.added, 2);
    assert_eq!(again.added, 0);
    assert_eq!(again.already, 2);
    assert_eq!(landed.count().expect("counted"), 2);
}

#[test]
fn a_uuid_already_used_by_different_content_arrives_under_a_fresh_one() {
    let (there, store) = somewhere("history.db");
    store
        .insert_item(
            "shared-uuid",
            &text("from the backup"),
            "from the backup",
            1_000,
        )
        .expect("stored");
    let backup = there.path().join("mine.cpbackup");
    write(&store, &backup, 1_000).expect("exported");
    drop(store);

    let (_here, landed) = somewhere("history.db");
    landed
        .insert_item(
            "shared-uuid",
            &text("already here, but different"),
            "already here, but different",
            500,
        )
        .expect("stored");

    let brought = bring(&backup, &landed, 5_000, &quietly).expect("imported");
    assert_eq!(
        brought.refused, 0,
        "a name that is taken is not a reason to lose a copy"
    );
    assert_eq!(brought.added, 1);
    assert_eq!(
        landed.count().expect("counted"),
        2,
        "they are different copies and both are kept"
    );
    let names: Vec<String> = landed
        .raw()
        .prepare("SELECT uuid FROM items ORDER BY uuid")
        .expect("prepared")
        .query_map([], |row| row.get(0))
        .expect("queried")
        .collect::<rusqlite::Result<_>>()
        .expect("read");
    assert!(names.contains(&"shared-uuid".to_owned()));
    assert!(
        names.iter().any(|one| one != "shared-uuid"),
        "the one that arrived got an identity of its own: {names:?}"
    );
}

#[test]
fn a_backup_truncated_halfway_is_refused_not_read_as_garbage() {
    let (there, store) = somewhere("history.db");
    store
        .insert_item("one", &text("something"), "something", 1_000)
        .expect("stored");
    let backup = there.path().join("mine.cpbackup");
    write(&store, &backup, 1_000).expect("exported");
    drop(store);

    let full_len = std::fs::metadata(&backup).expect("metadata").len();
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open(&backup)
        .expect("opened");
    file.set_len(full_len / 2).expect("truncated");
    drop(file);

    assert!(
        read(&backup).is_err(),
        "a backup cut in half must be refused, not read as a shorter history"
    );
}

#[test]
fn a_copy_refuses_to_be_written_over_the_history_it_is_copying() {
    let (there, store) = somewhere("history.db");
    store
        .insert_item("one", &text("what is there"), "what is there", 1_000)
        .expect("stored");
    let live = there.path().join("history.db");
    assert!(
        matches!(write(&store, &live, 2_000), Err(Error::OntoItself)),
        "the history cannot be its own copy"
    );
    assert_eq!(store.count().expect("counted"), 1, "and it is still whole");
    drop(store);
    assert_eq!(
        Store::open(&live)
            .expect("reopened")
            .count()
            .expect("counted"),
        1,
        "reopening it from disk confirms it"
    );
}

#[test]
fn a_file_that_can_no_longer_be_found_still_travels_and_still_arrives() {
    let (there, store) = somewhere("history.db");
    let id = store
        .insert_item("one", &files(&["/tmp/gone.txt"]), "/tmp/gone.txt", 1_000)
        .expect("stored");
    store.mark_broken(id, 2_000).expect("marked broken");
    let backup = there.path().join("mine.cpbackup");
    assert_eq!(write(&store, &backup, 3_000).expect("exported").items, 1);
    drop(store);

    let (_here, landed) = somewhere("history.db");
    let brought = bring(&backup, &landed, 4_000, &quietly).expect("imported");
    assert_eq!(
        brought.added, 1,
        "what is broken does not get left out silently"
    );
    assert_eq!(landed.count().expect("counted"), 1);
}

#[test]
fn a_backup_that_cannot_be_written_does_not_take_the_previous_one_with_it() {
    let (there, store) = somewhere("history.db");
    store
        .insert_item(
            "one",
            &text("what was already there"),
            "what was already there",
            1_000,
        )
        .expect("stored");
    let backup = there.path().join("mine.cpbackup");
    write(&store, &backup, 1_000).expect("exported");
    let before = std::fs::read(&backup).expect("read");

    let nowhere = there.path().join("dead-end");
    std::fs::write(&nowhere, b"I am not a folder").expect("written");
    assert!(
        write(&store, &nowhere.join("another.cpbackup"), 2_000).is_err(),
        "writing inside a file cannot end well"
    );
    assert_eq!(
        std::fs::read(&backup).expect("read"),
        before,
        "the previous copy is still whole"
    );
}

#[test]
fn a_half_written_backup_never_takes_the_name_of_the_good_one() {
    let (there, store) = somewhere("history.db");
    store
        .insert_item("one", &text("something"), "something", 1_000)
        .expect("stored");
    let backup = there.path().join("mine.cpbackup");
    write(&store, &backup, 1_000).expect("exported");
    assert!(backup.exists());
    assert!(
        !there.path().join("mine.cpbackup.part").exists(),
        "the half-written file does not stick around"
    );
    assert!(read(&backup).is_ok(), "what is left behind is readable");
}

#[test]
fn a_backup_says_where_it_was_made_so_the_other_system_can_warn() {
    let (there, store) = somewhere("history.db");
    store
        .insert_item("one", &text("something"), "something", 1_000)
        .expect("stored");
    let backup = there.path().join("mine.cpbackup");
    write(&store, &backup, 1_000).expect("exported");
    assert_eq!(
        read(&backup).expect("read").platform.as_deref(),
        Some(WHERE_IT_WAS_MADE)
    );

    let (_here, landed) = somewhere("history.db");
    let brought = bring(&backup, &landed, 2_000, &quietly).expect("imported");
    assert!(!brought.from_elsewhere, "it comes from this very platform");
}

#[test]
fn a_blob_the_sweep_took_before_it_could_travel_is_counted_and_not_hidden() {
    let (there, store) = somewhere("history.db");
    store
        .insert_item("one", &heavy(), "", 1_000)
        .expect("stored");
    for digest in std::fs::read_dir(there.path().join("blobs"))
        .expect("blobs")
        .filter_map(|one| one.ok())
    {
        let _ = std::fs::remove_dir_all(digest.path());
    }
    let backup = there.path().join("mine.cpbackup");
    let made = write(&store, &backup, 2_000).expect("exported");
    assert_eq!(made.blobs, 0);
    assert_eq!(
        made.missing, 1,
        "what went missing gets counted, not hidden"
    );
}

#[test]
fn what_was_opened_to_read_a_backup_is_swept_when_it_is_done() {
    let (there, store) = somewhere("history.db");
    store
        .insert_item("one", &text("something"), "something", 1_000)
        .expect("stored");
    let backup = there.path().join("mine.cpbackup");
    write(&store, &backup, 1_000).expect("exported");
    drop(store);

    let dir = {
        let opened = Opened::of(&backup).expect("opened");
        assert!(
            opened.db.exists(),
            "the copy gets materialised so it can be read"
        );
        opened.dir.clone()
    };
    assert!(!dir.exists(), "the opened copy stayed on disk");
}

#[test]
fn what_is_brought_in_is_a_history_and_not_a_backup() {
    let (there, store) = somewhere("history.db");
    store
        .insert_item("one", &text("something"), "something", 1_000)
        .expect("stored");
    let backup = there.path().join("mine.cpbackup");
    write(&store, &backup, 1_000).expect("exported");
    drop(store);

    let (_here, landed) = somewhere("history.db");
    bring(&backup, &landed, 2_000, &quietly).expect("imported");
    let left: i64 = landed
        .raw()
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE name LIKE 'backup_%'",
            [],
            |row| row.get(0),
        )
        .expect("counted");
    assert_eq!(left, 0);
}

#[test]
fn a_file_that_is_not_a_backup_is_refused_before_anything_is_touched() {
    let dir = tempfile::tempdir().expect("a folder");
    let stranger = dir.path().join("anything.cpbackup");
    std::fs::write(&stranger, b"I am not a database").expect("written");
    assert!(read(&stranger).is_err());

    let plain = dir.path().join("plain.db");
    let store = Store::open(&plain).expect("opened");
    store
        .insert_item("one", &text("something"), "something", 1_000)
        .expect("stored");
    drop(store);
    assert!(
        matches!(read(&plain), Err(Error::NotABackup)),
        "a loose database is not a backup"
    );

    let (_here, landed) = somewhere("history.db");
    landed
        .insert_item("mine", &text("mine"), "mine", 1_000)
        .expect("stored");
    assert!(bring(&plain, &landed, 2_000, &quietly).is_err());
    assert_eq!(
        landed.count().expect("counted"),
        1,
        "what was theirs is still there"
    );
}

#[test]
fn exporting_twice_over_the_same_file_simply_writes_it_again() {
    let (there, store) = somewhere("history.db");
    store
        .insert_item("one", &text("something"), "something", 1_000)
        .expect("stored");
    let backup = there.path().join("mine.cpbackup");
    let first = write(&store, &backup, 1_000).expect("exported");
    store
        .insert_item("two", &text("something else"), "something else", 2_000)
        .expect("stored");
    let again = write(&store, &backup, 2_000).expect("exported again");
    assert_eq!(first.items, 1);
    assert_eq!(again.items, 2);
    assert_eq!(read(&backup).expect("read").items, 2);
}

#[test]
fn an_empty_history_still_makes_a_backup_that_can_be_brought_back() {
    let (there, store) = somewhere("history.db");
    let backup = there.path().join("empty.cpbackup");
    let made = write(&store, &backup, 1_000).expect("exported");
    assert_eq!(made.items, 0);
    assert_eq!(made.blobs, 0);
    drop(store);

    let (_here, landed) = somewhere("history.db");
    let brought = bring(&backup, &landed, 2_000, &quietly).expect("imported");
    assert_eq!(brought.added, 0);
    assert_eq!(landed.count().expect("counted"), 0);
}

fn a_backup_saying(key: &str, value: u32) -> (tempfile::TempDir, std::path::PathBuf) {
    let (there, store) = somewhere("history.db");
    store
        .insert_item(
            "one",
            &text("from a later version"),
            "from a later version",
            1_000,
        )
        .expect("stored");
    let at = there.path().join("later.cpbackup");
    write(&store, &at, 2_000).expect("exported");
    drop(store);
    let db = Connection::open(&at).expect("opened");
    db.execute(
        "UPDATE backup_note SET value = ?1 WHERE key = ?2",
        rusqlite::params![value.to_string(), key],
    )
    .expect("aged");
    drop(db);
    (there, at)
}

#[test]
fn a_backup_from_a_later_format_is_refused_instead_of_half_read() {
    let (_there, at) = a_backup_saying("format", FORMAT + 1);
    match read(&at) {
        Err(Error::BackupFromTheFuture { found, supported }) => {
            assert_eq!(found, FORMAT + 1);
            assert_eq!(supported, FORMAT);
        }
        other => panic!("a backup written by a later version gave {other:?}"),
    }
}

#[test]
fn a_backup_whose_schema_is_ahead_is_refused_before_anything_is_written() {
    let (_there, at) = a_backup_saying("schema", crate::SCHEMA_VERSION + 1);
    let (_here, landed) = somewhere("landing.db");
    match bring(&at, &landed, 3_000, &quietly) {
        Err(Error::FromTheFuture { found, supported }) => {
            assert_eq!(found, crate::SCHEMA_VERSION + 1);
            assert_eq!(supported, crate::SCHEMA_VERSION);
        }
        other => panic!("a backup from a later schema gave {other:?}"),
    }
    assert_eq!(
        landed
            .list(&crate::Filter::default(), 10, None)
            .expect("listed")
            .rows
            .len(),
        0,
        "and the history it would have landed in is untouched"
    );
}

#[test]
fn everything_the_schema_knows_how_to_keep_crosses_a_backup() {
    let (there, store) = somewhere("history.db");
    let id = store
        .insert_item(
            "uuid-rich",
            &text("worth keeping whole"),
            "worth keeping",
            1_000,
        )
        .expect("stored");
    store.set_source(id, "explorer", 1_100).expect("app");
    store
        .set_label(id, Some("the one I reuse"), 1_200)
        .expect("label");
    store.set_color(id, 3, 1_300).expect("colour");
    store.set_pinned(id, true, 1_400).expect("pinned");
    store.set_group(id, "example.com").expect("group");
    store
        .set_ocr_text(id, "words read inside it", 1_500)
        .expect("ocr");
    store.set_meta(id, "width", "1920").expect("meta");
    store.set_meta(id, "height", "1080").expect("meta");
    store.record_paste(id, 1_600).expect("pasted");
    store.record_paste(id, 1_700).expect("pasted again");
    let before = only_row(&store);

    let backup = there.path().join("mine.cpbackup");
    write(&store, &backup, 2_000).expect("exported");
    drop(store);

    let (_here, landed) = somewhere("history.db");
    let brought = bring(&backup, &landed, 5_000, &quietly).expect("imported");
    assert_eq!(brought.added, 1);

    let after = only_row(&landed);
    assert_eq!(after.app, before.app, "where it was copied from");
    assert_eq!(after.label, before.label, "the name the person gave it");
    assert_eq!(after.color, before.color, "its colour");
    assert_eq!(after.pinned, before.pinned, "that it was pinned");
    assert_eq!(after.group, before.group, "the group it belongs to");
    assert_eq!(
        after.paste_count, before.paste_count,
        "how often it was used"
    );
    assert_eq!(
        after.last_used_at, before.last_used_at,
        "when it was last used"
    );
    assert_eq!(
        after.modified_at, before.modified_at,
        "when it last changed"
    );
    assert_eq!(after.created_at, before.created_at, "when it was copied");
    let id = after.id;
    assert_eq!(
        landed.ocr_text(id).expect("read").as_deref(),
        Some("words read inside it"),
        "what was read inside the image"
    );
    assert_eq!(
        landed.all_meta(id).expect("read"),
        vec![
            ("height".to_owned(), "1080".to_owned()),
            ("width".to_owned(), "1920".to_owned())
        ],
        "its measurements"
    );
}

#[test]
fn an_imported_image_that_already_has_ocr_does_not_queue_ocr_again() {
    let (there, store) = somewhere("ocr-src.db");
    let img = cp_core::item::Item {
        kind: Some(cp_core::kind::Kind::Image),
        formats: vec![cp_core::item::Format {
            id: cp_core::item::SYNTHETIC_IMAGE.into(),
            payload: cp_core::item::Payload::Inline(vec![0x89, b'P', b'N', b'G']),
        }],
    };
    let id = store.insert_item("img-ocr", &img, "", 1_000).expect("img");
    store
        .set_ocr_text(id, "already recognised text", 1_100)
        .expect("ocr");
    let backup = there.path().join("ocr.klipubak");
    write(&store, &backup, 2_000).expect("exported");
    drop(store);

    let (_here, landed) = somewhere("ocr-dst.db");
    let brought = bring(&backup, &landed, 3_000, &quietly).expect("imported");
    assert_eq!(brought.added, 1);
    assert!(
        landed
            .take_pending("ocr", 4_000, 10)
            .expect("ocr queue")
            .is_empty(),
        "ocr is already present and must not be queued again"
    );
    assert_eq!(
        landed
            .take_pending("thumb", 4_000, 10)
            .expect("thumb queue")
            .len(),
        1
    );
}

fn only_row(store: &Store) -> crate::Listed {
    let page = store
        .list(&everything(), Store::PAGE, None)
        .expect("listed");
    assert_eq!(page.rows.len(), 1);
    page.rows.into_iter().next().expect("one row")
}

#[test]
#[ignore = "needs a real history: CP_REAL_DB=<path to history.db> cargo test -p cp-store -- --ignored"]
fn a_real_history_crosses_a_backup_without_losing_what_it_knows() {
    let Ok(said) = std::env::var("CP_REAL_DB") else {
        panic!("point CP_REAL_DB at a copy of a real history.db");
    };
    let mine = std::path::PathBuf::from(said);
    let source = Store::open(&mine).expect("the history opens");
    let before = measured(&source);
    assert!(
        before.items > 100,
        "this is meant for a history with some life in it"
    );

    let dir = tempfile::tempdir().expect("a folder");
    let backup = dir.path().join("mine.cpbackup");
    write(&source, &backup, 9_000).expect("exported");
    drop(source);

    let landed = Store::open(&dir.path().join("brought").join("history.db")).expect("a fresh one");
    let brought = bring(&backup, &landed, 9_100, &|what| println!("    {what}")).expect("imported");
    let after = measured(&landed);

    println!("    items {} -> {}", before.items, after.items);
    println!("    con grupo {} -> {}", before.grouped, after.grouped);
    println!("    con recencia {} -> {}", before.used, after.used);
    println!("    pegados {} -> {}", before.pastes, after.pastes);
    println!("    fijados {} -> {}", before.pinned, after.pinned);
    println!("    con nombre {} -> {}", before.labelled, after.labelled);
    println!(
        "    con procedencia {} -> {}",
        before.sourced, after.sourced
    );
    println!("    con medidas {} -> {}", before.meta, after.meta);
    println!("    con texto leido {} -> {}", before.ocr, after.ocr);
    println!("    rechazados {}", brought.refused);

    assert_eq!(
        brought.refused, 0,
        "nothing may be dropped without a reason"
    );
    assert_eq!(after.items, before.items, "every item arrives");
    assert_eq!(after.grouped, before.grouped, "the groups arrive");
    assert_eq!(
        after.used, before.used,
        "when each one was last used arrives"
    );
    assert_eq!(
        after.pastes, before.pastes,
        "how often each was used arrives"
    );
    assert_eq!(after.pinned, before.pinned, "what was pinned stays pinned");
    assert_eq!(after.labelled, before.labelled, "the names arrive");
    assert_eq!(
        after.sourced, before.sourced,
        "where each came from arrives"
    );
    assert_eq!(after.meta, before.meta, "the measurements arrive");
    assert_eq!(after.ocr, before.ocr, "what was read inside arrives");
}

#[cfg(test)]
struct Counted {
    items: i64,
    grouped: i64,
    used: i64,
    pastes: i64,
    pinned: i64,
    labelled: i64,
    sourced: i64,
    meta: i64,
    ocr: i64,
}

#[cfg(test)]
fn measured(store: &Store) -> Counted {
    let one = |sql: &str| -> i64 {
        store
            .raw()
            .query_row(sql, [], |row| row.get(0))
            .expect("counted")
    };
    Counted {
        items: one("SELECT COUNT(*) FROM items WHERE deleted_at IS NULL"),
        grouped: one("SELECT COUNT(*) FROM items WHERE deleted_at IS NULL AND group_key <> ''"),
        used: one(
            "SELECT COUNT(*) FROM items WHERE deleted_at IS NULL AND last_used_at IS NOT NULL",
        ),
        pastes: one("SELECT COALESCE(SUM(paste_count), 0) FROM items WHERE deleted_at IS NULL"),
        pinned: one("SELECT COUNT(*) FROM items WHERE deleted_at IS NULL AND pinned = 1"),
        labelled: one("SELECT COUNT(*) FROM items WHERE deleted_at IS NULL AND label IS NOT NULL"),
        sourced: one(
            "SELECT COUNT(*) FROM items WHERE deleted_at IS NULL AND app_source IS NOT NULL",
        ),
        meta: one("SELECT COUNT(*) FROM item_meta"),
        ocr: one("SELECT COUNT(*) FROM items WHERE deleted_at IS NULL AND ocr_text IS NOT NULL"),
    }
}

#[test]
fn repeated_content_in_one_backup_is_accounted_for_without_refusals() {
    let (dir, source) = somewhere("history.db");
    for i in 0..3 {
        source
            .insert_item(&format!("u{i}"), &text("same"), "same", i)
            .unwrap();
    }
    let path = dir.path().join("repeated.klipubak");
    assert_eq!(write(&source, &path, 10).unwrap().items, 3);
    let (_dest, landed) = somewhere("history.db");
    let brought = bring(&path, &landed, 20, &quietly).unwrap();
    assert_eq!((brought.added, brought.already, brought.refused), (1, 2, 0));
    assert_eq!(landed.count().unwrap(), 1);
}
