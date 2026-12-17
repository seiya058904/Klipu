use super::{decode, encode, fts_expression};
use cp_core::search::{Term, terms_of};

#[test]
fn the_terms_travel_to_the_database_and_back_unchanged() {
    let mut terms = terms_of("jira cormanillo abr");
    terms[1].alike = vec!["cormanilo".into(), "cormanito".into()];
    assert_eq!(decode(&encode(&terms)), terms);
    assert!(decode("").is_empty());
}

#[test]
fn a_word_being_typed_weighs_its_exact_spelling_above_its_prefix() {
    assert_eq!(
        fts_expression(&terms_of("jira abr")).as_deref(),
        Some(r#""jira" AND ("abr" OR "abr"*)"#)
    );
}

#[test]
fn a_guess_joins_the_word_it_stands_for() {
    let terms = [Term {
        text: "cormanillo".into(),
        whole: true,
        alike: vec!["cormanilo".into()],
    }];
    assert_eq!(
        fts_expression(&terms).as_deref(),
        Some(r#"("cormanillo" OR "cormanilo")"#)
    );
}

#[test]
fn a_quote_inside_a_word_is_escaped() {
    assert_eq!(
        fts_expression(&terms_of("it's\"x ")).as_deref(),
        Some(r#""it's""x""#)
    );
}

#[test]
fn ranked_pages_do_not_materialize_the_entire_match_set() {
    let store = crate::Store::in_memory().unwrap();
    let filter = crate::Filter {
        query: Some("invoice".into()),
        ..Default::default()
    };
    let terms = terms_of("invoice");
    let clauses = super::Clauses::of(&filter, &terms, true, true).unwrap();
    let rank = super::rank_of(&filter, &terms).unwrap();
    for resumed in [false, true] {
        let sql = super::ranked_sql(&clauses, "items.modified_at", &rank, resumed);
        let mut stmt = store
            .raw()
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap();
        let mut rows = stmt.raw_query();
        let mut plan = Vec::new();
        while let Some(row) = rows.next().unwrap() {
            plan.push(row.get::<_, String>(3).unwrap());
        }
        println!("{plan:?}");
        assert!(!plan.iter().any(|line| line.contains("MATERIALIZE found")));
    }
}
