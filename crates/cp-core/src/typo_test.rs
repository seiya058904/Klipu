use super::{distance, tolerance};

#[test]
fn short_words_are_never_guessed() {
    assert_eq!(tolerance("sop"), 0);
    assert_eq!(distance("sop", "sopa", false), None);
    assert_eq!(distance("sop", "sopa", true), None);
}

#[test]
fn the_longer_the_word_the_more_mistakes_it_forgives() {
    assert_eq!(tolerance("sopa"), 1);
    assert_eq!(tolerance("cormanil"), 2);
    assert_eq!(distance("sopas", "sopa", false), Some(1));
    assert_eq!(distance("sopxyz", "sopa", false), None);
    assert_eq!(distance("cormanillo", "cormanilo", false), Some(1));
    assert_eq!(distance("cromanilo", "cormanilo", false), Some(1));
    assert_eq!(distance("kormanyllo", "cormanilo", false), None);
}

#[test]
fn a_swap_of_two_letters_is_one_mistake() {
    assert_eq!(distance("piza", "pzia", false), Some(1));
    assert_eq!(distance("reunoin", "reunion", false), Some(1));
}

#[test]
fn a_word_being_typed_is_compared_with_the_start_of_the_other() {
    assert_eq!(distance("cormanill", "cormanilo", true), Some(1));
    assert_eq!(distance("cormanil", "cormanilo", true), Some(0));
    assert_eq!(distance("cromani", "cormanilo", true), Some(1));
    assert_eq!(distance("cromani", "cormanilo", false), None);
    assert_eq!(distance("zzzzz", "cormanilo", true), None);
}

#[test]
fn letters_beyond_the_basic_alphabet_count_as_one() {
    assert_eq!(distance("ñandú", "ñandu", false), Some(1));
    assert_eq!(distance("привет", "привёт", false), Some(1));
}

fn reference_distance(typed: &str, word: &str, prefix: bool) -> Option<usize> {
    let limit = tolerance(typed);
    if limit == 0 {
        return None;
    }
    let a: Vec<char> = typed.chars().collect();
    let b: Vec<char> = word.chars().collect();
    let reach = if prefix {
        b.len().min(a.len() + limit)
    } else {
        b.len()
    };
    if reach + limit < a.len() || reach > a.len() + limit {
        return None;
    }
    let b = &b[..reach];
    let mut rows = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (j, cell) in rows[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        rows[i][0] = i;
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (rows[i - 1][j] + 1)
                .min(rows[i][j - 1] + 1)
                .min(rows[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(rows[i - 2][j - 2] + 1);
            }
            rows[i][j] = best;
        }
    }
    let last = &rows[a.len()];
    let found = if prefix {
        let from = a.len().saturating_sub(limit).min(b.len());
        last[from..].iter().copied().min()?
    } else {
        last[b.len()]
    };
    (found <= limit).then_some(found)
}

#[test]
fn banded_distance_matches_full_matrix_for_every_case() {
    let corpus = [
        "sopa",
        "sopas",
        "spoa",
        "piza",
        "pzia",
        "reunion",
        "reunoin",
        "cormanilo",
        "cormanillo",
        "cromanilo",
        "cromani",
        "cormanil",
        "kormanyllo",
        "nonexistent",
        "encyclopaedia",
        "ñandú",
        "ñandu",
        "привет",
        "привёт",
        "invoice",
        "invoic",
        "invocie",
        "invoce",
        "xinvoice",
        "invoices",
        "abc",
        "abcd",
        "abdc",
        "bacd",
        "dcba",
        "abcdefghij",
        "bacdefghji",
    ];
    for typed in corpus {
        for word in corpus {
            for prefix in [false, true] {
                assert_eq!(
                    distance(typed, word, prefix),
                    reference_distance(typed, word, prefix),
                    "typed={typed:?} word={word:?} prefix={prefix}"
                );
            }
        }
    }
}

proptest::proptest! {
    #[test]
    fn banded_distance_matches_reference_randomly(
        typed in "[a-eñ]{3,14}",
        word in "[a-eñ]{1,18}",
        prefix in proptest::prelude::any::<bool>(),
    ) {
        proptest::prop_assert_eq!(
            distance(&typed, &word, prefix),
            reference_distance(&typed, &word, prefix)
        );
    }
}
