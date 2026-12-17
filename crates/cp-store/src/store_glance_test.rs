use super::*;

#[test]
fn an_empty_history_is_all_zeros() {
    let store = Store::in_memory().expect("store");
    assert_eq!(store.glance(0).expect("glance"), Glance::default());
}

#[test]
fn today_counts_what_was_copied_or_copied_again_since_midnight() {
    let store = Store::in_memory().expect("store");
    let old = store.insert_text("uuid-1", "yesterday", 100).expect("old");
    store
        .insert_text("uuid-2", "this morning", 1_000)
        .expect("new");
    store
        .insert_text("uuid-3", "this afternoon", 1_100)
        .expect("later");
    let gone = store
        .insert_text("uuid-4", "deleted", 1_200)
        .expect("deleted");
    store.mark_deleted(gone, 1_300).expect("marked");
    assert_eq!(store.glance(1_000).expect("glance").today, 2);
    store.reactivate(old, 1_400).expect("again");
    let seen = store.glance(1_000).expect("glance");
    assert_eq!((seen.items, seen.today), (3, 3));
}

#[test]
fn pinned_leaves_out_what_was_deleted() {
    let store = Store::in_memory().expect("store");
    let kept = store.insert_text("uuid-1", "kept", 1).expect("kept");
    let gone = store.insert_text("uuid-2", "gone", 2).expect("gone");
    store.set_pinned(kept, true, 3).expect("pinned");
    store.set_pinned(gone, true, 3).expect("pinned");
    store.mark_deleted(gone, 4).expect("deleted");
    assert_eq!(store.glance(0).expect("glance").pinned, 1);
}

#[test]
fn summary_matches_facets_pinned_and_shown_counts() {
    let store = Store::in_memory().expect("store");
    let a = store.insert_text("u1", "invoice alpha", 1).expect("a");
    let b = store
        .insert_text("u2", "https://example.test/invoice", 2)
        .expect("b");
    let c = store.insert_text("u3", "fn invoice() {}", 3).expect("c");
    store
        .insert_item(
            "u4",
            &cp_core::item::Item {
                kind: None,
                formats: vec![],
            },
            "invoice kindless",
            4,
        )
        .expect("d");
    store.set_pinned(a, true, 5).expect("pin a");
    store.set_pinned(b, true, 5).expect("pin b");
    let _ = c;

    for query in [None, Some("invoice".to_owned()), Some("invoicx".to_owned())] {
        for kinds in [vec![], vec![Kind::Text, Kind::Code], vec![Kind::Link]] {
            for pinned_only in [false, true] {
                let base = Filter {
                    query: query.clone(),
                    ..Default::default()
                };
                let full = Filter {
                    query: query.clone(),
                    kinds: kinds.clone(),
                    pinned_only,
                    ..Default::default()
                };
                let got = store.summary(&base, &full).expect("summary");
                let expected_facets = store.facets(&base).expect("facets");
                let expected_pinned = store
                    .count_matching(&Filter {
                        pinned_only: true,
                        ..base.clone()
                    })
                    .expect("pinned");
                let expected_shown = store.count_matching(&full).expect("shown");
                assert_eq!(got.facets, expected_facets);
                assert_eq!(got.pinned, expected_pinned);
                assert_eq!(got.shown, expected_shown);
            }
        }
    }
}

#[test]
fn pinned_count_uses_its_own_typo_fallback() {
    let store = Store::in_memory().unwrap();
    let id = store.insert_text("one", "invoice", 1).unwrap();
    store.set_pinned(id, true, 2).unwrap();
    store.insert_text("two", "invoicx", 3).unwrap();
    let filter = Filter {
        query: Some("invoicx".into()),
        ..Default::default()
    };
    assert_eq!(store.summary(&filter, &filter).unwrap().pinned, 1);
}
