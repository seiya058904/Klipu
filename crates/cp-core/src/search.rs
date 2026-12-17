use unicode_normalization::UnicodeNormalization;

pub fn fold(input: &str) -> String {
    if input.is_ascii() {
        return input.to_ascii_lowercase();
    }
    let mut out = String::with_capacity(input.len());
    fold_each(input, |c, _| out.push(c));
    out
}

pub(crate) struct Folded {
    pub chars: Vec<char>,
    pub origin: Vec<usize>,
}

pub(crate) fn fold_mapped(input: &str) -> Folded {
    let mut chars = Vec::with_capacity(input.len());
    let mut origin = Vec::with_capacity(input.len());
    fold_each(input, |c, at| {
        chars.push(c);
        origin.push(at);
    });
    Folded { chars, origin }
}

pub fn is_cjk(c: char) -> bool {
    matches!(
        c as u32,
        0x3040..=0x30FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0x20000..=0x323AF
    )
}

fn fold_each(input: &str, mut push: impl FnMut(char, usize)) {
    for (at, c) in input.char_indices() {
        if c.is_ascii() {
            push(c.to_ascii_lowercase(), at);
            continue;
        }
        if is_cjk(c) {
            push(' ', at);
            push(c, at);
            push(' ', at);
            continue;
        }
        for decomposed in std::iter::once(c).nfkd() {
            if is_combining_mark(decomposed) {
                continue;
            }
            match expand_ligature(decomposed) {
                Some(expanded) => expanded.chars().for_each(|c| push(c, at)),
                None => decomposed.to_lowercase().for_each(|c| push(c, at)),
            }
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Term {
    pub text: String,
    pub whole: bool,
    pub alike: Vec<String>,
}

pub fn terms_of(query: &str) -> Vec<Term> {
    let typing = !query.ends_with(char::is_whitespace);
    let words: Vec<String> = query
        .split_whitespace()
        .flat_map(|typed| phrases_of(&fold(typed)))
        .collect();
    let last = words.len().saturating_sub(1);
    words
        .into_iter()
        .enumerate()
        .filter(|(_, word)| word.chars().any(char::is_alphanumeric))
        .map(|(at, word)| Term {
            text: word,
            whole: at < last || !typing,
            alike: Vec::new(),
        })
        .collect()
}

fn phrases_of(folded: &str) -> Vec<String> {
    let mut phrases: Vec<String> = Vec::new();
    let mut in_phrase = false;
    for word in folded.split_whitespace() {
        let single = word.chars().count() == 1 && word.chars().all(is_cjk);
        match phrases.last_mut() {
            Some(phrase) if single && in_phrase => {
                phrase.push(' ');
                phrase.push_str(word);
            }
            _ => phrases.push(word.to_owned()),
        }
        in_phrase = single;
    }
    phrases
}

pub struct Matcher {
    terms: Vec<PreparedTerm>,
}

struct PreparedTerm {
    variants: Vec<PreparedWord>,
}

enum PreparedWord {
    Alone(String),
    Single(String),
    Phrase(Vec<String>),
}

impl Matcher {
    pub fn new(terms: &[Term]) -> Self {
        let terms = terms
            .iter()
            .map(|term| {
                let variants = std::iter::once(&term.text)
                    .chain(&term.alike)
                    .map(|word| prepare_word(word, term.whole))
                    .collect();
                PreparedTerm { variants }
            })
            .collect();
        Self { terms }
    }

    pub fn holds_folded_parts(&self, parts: &[&str]) -> bool {
        self.terms.iter().all(|term| {
            term.variants.iter().any(|word| {
                parts
                    .iter()
                    .any(|part| !part.is_empty() && part_holds(part, word))
            })
        })
    }
}

fn prepare_word(word: &str, whole: bool) -> PreparedWord {
    if whole && !word.chars().any(is_cjk) {
        return PreparedWord::Alone(word.trim_matches(|c: char| !c.is_alphanumeric()).to_owned());
    }
    let mut parts: Vec<String> = word
        .split(|c: char| !c.is_alphanumeric())
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect();
    if parts.len() == 1 {
        PreparedWord::Single(parts.remove(0))
    } else {
        PreparedWord::Phrase(parts)
    }
}

fn part_holds(part: &str, word: &PreparedWord) -> bool {
    match word {
        PreparedWord::Alone(wanted) => holds_alone(part, wanted),
        PreparedWord::Single(wanted) => holds_single(part, wanted),
        PreparedWord::Phrase(wanted) => holds_phrase(part, wanted),
    }
}

fn holds_alone(part: &str, wanted: &str) -> bool {
    if wanted.is_empty() {
        return false;
    }
    for (pos, _) in part.match_indices(wanted) {
        let left_ok = part[..pos]
            .chars()
            .rev()
            .take_while(|c| !c.is_whitespace())
            .all(|c| !c.is_alphanumeric());
        if !left_ok {
            continue;
        }
        let right_ok = part[pos + wanted.len()..]
            .chars()
            .take_while(|c| !c.is_whitespace())
            .all(|c| !c.is_alphanumeric());
        if right_ok {
            return true;
        }
    }
    false
}

fn holds_single(part: &str, wanted: &str) -> bool {
    if wanted.is_empty() {
        return false;
    }
    for (pos, _) in part.match_indices(wanted) {
        let starts_token = pos == 0
            || !part[..pos]
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric);
        if starts_token {
            return true;
        }
    }
    false
}

fn holds_phrase(part: &str, wanted: &[String]) -> bool {
    let Some((first, rest)) = wanted.split_first() else {
        return false;
    };
    let Some((last, middle)) = rest.split_last() else {
        return holds_single(part, first);
    };
    for (pos, _) in part.match_indices(first.as_str()) {
        let starts_token = pos == 0
            || !part[..pos]
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric);
        if !starts_token {
            continue;
        }
        let after = pos + first.len();
        if part[after..]
            .chars()
            .next()
            .is_some_and(char::is_alphanumeric)
        {
            continue;
        }
        let mut following = part[after..]
            .split(|c: char| !c.is_alphanumeric())
            .filter(|token| !token.is_empty());
        let middle_ok = middle
            .iter()
            .all(|expected| following.next() == Some(expected.as_str()));
        if middle_ok
            && following
                .next()
                .is_some_and(|token| token.starts_with(last))
        {
            return true;
        }
    }
    false
}

pub fn holds_folded_parts(parts: &[&str], terms: &[Term]) -> bool {
    Matcher::new(terms).holds_folded_parts(parts)
}

pub fn holds(text: &str, terms: &[Term]) -> bool {
    let folded = fold(text);
    holds_folded_parts(&[&folded], terms)
}

pub const EXCERPT_CHARS: usize = 160;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub text: String,
    pub matched: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Excerpt {
    pub segments: Vec<Segment>,
}

impl Excerpt {
    pub fn plain(&self) -> String {
        self.segments.iter().map(|one| one.text.as_str()).collect()
    }
}

pub fn excerpt(text: &str, terms: &[Term], width: usize) -> Option<Excerpt> {
    let folded = fold_mapped(text);
    let tokens = tokens_of(&folded.chars);
    let mut hits: Vec<(usize, usize)> = terms
        .iter()
        .flat_map(|term| spots_of(&folded.chars, &tokens, term))
        .map(|(from, to)| {
            let last = folded.origin[to - 1];
            (
                folded.origin[from],
                after_marks(text, last + char_at(text, last).len_utf8()),
            )
        })
        .collect();
    hits.sort_unstable();
    let hits = merged(hits);
    let first = *hits.first()?;

    let start = text[..first.0]
        .char_indices()
        .rev()
        .nth(width / 3)
        .map_or(0, |(at, c)| after_marks(text, at + c.len_utf8()));
    let end = text[start..]
        .char_indices()
        .nth(width.max(1))
        .map_or(text.len(), |(at, _)| after_marks(text, start + at));

    let mut segments = Vec::new();
    if start > 0 {
        segments.push(ellipsis());
    }
    let mut cursor = start;
    for (from, to) in hits {
        if from >= end {
            break;
        }
        let (from, to) = (from.max(start), to.min(end));
        segments.extend(segment(text, cursor, from, false));
        segments.extend(segment(text, from, to, true));
        cursor = to;
    }
    segments.extend(segment(text, cursor, end, false));
    if end < text.len() {
        segments.push(ellipsis());
    }
    Some(Excerpt { segments })
}

fn after_marks(text: &str, mut at: usize) -> usize {
    for c in text[at..].chars() {
        if is_combining_mark(c) || clings_to_previous(c) {
            at += c.len_utf8();
        } else {
            break;
        }
    }
    at
}

fn clings_to_previous(c: char) -> bool {
    matches!(c as u32, 0xFE0E | 0xFE0F | 0x200D | 0x1F3FB..=0x1F3FF)
}

fn char_at(text: &str, at: usize) -> char {
    text[at..]
        .chars()
        .next()
        .expect("an origin points to a character")
}

fn segment(text: &str, from: usize, to: usize, matched: bool) -> Option<Segment> {
    (from < to).then(|| Segment {
        text: text[from..to].into(),
        matched,
    })
}

fn ellipsis() -> Segment {
    Segment {
        text: "…".into(),
        matched: false,
    }
}

fn tokens_of(chars: &[char]) -> Vec<(usize, usize)> {
    let mut tokens = Vec::new();
    let mut open: Option<usize> = None;
    for (at, c) in chars.iter().enumerate() {
        match (c.is_alphanumeric(), open) {
            (true, None) => open = Some(at),
            (false, Some(from)) => {
                tokens.push((from, at));
                open = None;
            }
            _ => {}
        }
    }
    if let Some(from) = open {
        tokens.push((from, chars.len()));
    }
    tokens
}

fn spots_of(chars: &[char], tokens: &[(usize, usize)], term: &Term) -> Vec<(usize, usize)> {
    std::iter::once(&term.text)
        .chain(&term.alike)
        .flat_map(|word| {
            if term.whole && !word.chars().any(is_cjk) {
                alone_of(chars, word)
            } else {
                matches_of(chars, tokens, word)
            }
        })
        .collect()
}

fn alone_of(chars: &[char], word: &str) -> Vec<(usize, usize)> {
    let wanted: Vec<char> = word
        .trim_matches(|c: char| !c.is_alphanumeric())
        .chars()
        .collect();
    if wanted.is_empty() {
        return Vec::new();
    }
    let mut found = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let start = at;
        while at < chars.len() && !chars[at].is_whitespace() {
            at += 1;
        }
        let chunk = &chars[start..at];
        if let (Some(from), Some(to)) = (
            chunk.iter().position(|c| c.is_alphanumeric()),
            chunk.iter().rposition(|c| c.is_alphanumeric()),
        ) && chunk[from..=to] == wanted[..]
        {
            found.push((start + from, start + to + 1));
        }
        at += 1;
    }
    found
}

fn matches_of(chars: &[char], tokens: &[(usize, usize)], term: &str) -> Vec<(usize, usize)> {
    let wanted: Vec<Vec<char>> = term
        .split(|c: char| !c.is_alphanumeric())
        .filter(|part| !part.is_empty())
        .map(|part| part.chars().collect())
        .collect();
    let Some((last, head)) = wanted.split_last() else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for window in tokens.windows(wanted.len()) {
        let whole = head
            .iter()
            .zip(window)
            .all(|(part, (from, to))| chars[*from..*to] == part[..]);
        let (from, to) = window[wanted.len() - 1];
        if whole && chars[from..to].starts_with(last) {
            found.push((window[0].0, from + last.len()));
        }
    }
    found
}

fn merged(sorted: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (from, to) in sorted {
        match out.last_mut() {
            Some(last) if from <= last.1 => last.1 = last.1.max(to),
            _ => out.push((from, to)),
        }
    }
    out
}

fn is_combining_mark(c: char) -> bool {
    matches!(c as u32, 0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x20D0..=0x20FF)
}

fn expand_ligature(c: char) -> Option<&'static str> {
    match c {
        'ß' => Some("ss"),
        'æ' | 'Æ' => Some("ae"),
        'œ' | 'Œ' => Some("oe"),
        'ø' | 'Ø' => Some("o"),
        'ł' | 'Ł' => Some("l"),
        'đ' | 'Đ' => Some("d"),
        'þ' | 'Þ' => Some("th"),
        _ => None,
    }
}

#[cfg(test)]
#[path = "search_test.rs"]
mod tests;
