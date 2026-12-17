const STACK_BAND: usize = 64;

pub struct TypoQuery {
    chars: Vec<char>,
    limit: usize,
    prefix: bool,
}

impl TypoQuery {
    pub fn new(typed: &str, prefix: bool) -> Option<Self> {
        let limit = tolerance(typed);
        if limit == 0 {
            return None;
        }
        Some(Self {
            chars: typed.chars().collect(),
            limit,
            prefix,
        })
    }

    pub fn min_chars(&self) -> usize {
        self.chars.len().saturating_sub(self.limit)
    }

    pub fn max_chars(&self) -> Option<usize> {
        (!self.prefix).then_some(self.chars.len() + self.limit)
    }

    pub fn distance_to(&self, word: &str) -> Option<usize> {
        let min_chars = self.min_chars();
        if word.len() < min_chars {
            return None;
        }
        if !self.prefix && word.len() > (self.chars.len() + self.limit) * 4 {
            return None;
        }
        let cap = self.chars.len() + self.limit;
        if word.is_ascii() {
            let bytes = word.as_bytes();
            let reach = if self.prefix {
                bytes.len().min(cap)
            } else {
                bytes.len()
            };
            if reach < min_chars || reach > cap {
                return None;
            }
            return banded_ascii(&self.chars, &bytes[..reach], self.limit, self.prefix);
        }
        let mut stack = ['\0'; STACK_BAND];
        if cap <= STACK_BAND {
            let mut len = 0;
            for c in word.chars() {
                if len == cap {
                    if self.prefix {
                        break;
                    }
                    return None;
                }
                stack[len] = c;
                len += 1;
            }
            if len < min_chars {
                return None;
            }
            return banded_chars(&self.chars, &stack[..len], self.limit, self.prefix);
        }
        let mut buf = Vec::with_capacity(cap);
        for c in word.chars() {
            if buf.len() == cap {
                if self.prefix {
                    break;
                }
                return None;
            }
            buf.push(c);
        }
        if buf.len() < min_chars {
            return None;
        }
        banded_chars(&self.chars, &buf, self.limit, self.prefix)
    }
}

pub fn tolerance(typed: &str) -> usize {
    if typed.chars().any(crate::search::is_cjk) {
        return 0;
    }
    match typed.chars().count() {
        0..=3 => 0,
        4..=7 => 1,
        _ => 2,
    }
}

pub fn distance(typed: &str, word: &str, prefix: bool) -> Option<usize> {
    TypoQuery::new(typed, prefix)?.distance_to(word)
}

fn banded_ascii(a: &[char], b: &[u8], limit: usize, prefix: bool) -> Option<usize> {
    banded(a.len(), b.len(), limit, prefix, |i, j| {
        a[i] == char::from(b[j])
    })
}

fn banded_chars(a: &[char], b: &[char], limit: usize, prefix: bool) -> Option<usize> {
    banded(a.len(), b.len(), limit, prefix, |i, j| a[i] == b[j])
}

fn banded(
    m: usize,
    n: usize,
    limit: usize,
    prefix: bool,
    eq: impl Fn(usize, usize) -> bool,
) -> Option<usize> {
    let inf = limit + 1;
    let width = n + 1;
    let mut stack_p2 = [0usize; STACK_BAND + 1];
    let mut stack_p1 = [0usize; STACK_BAND + 1];
    let mut stack_cur = [0usize; STACK_BAND + 1];
    let mut heap_p2 = Vec::new();
    let mut heap_p1 = Vec::new();
    let mut heap_cur = Vec::new();
    let (mut prev2, mut prev1, mut cur): (&mut [usize], &mut [usize], &mut [usize]) =
        if width <= STACK_BAND + 1 {
            (
                &mut stack_p2[..width],
                &mut stack_p1[..width],
                &mut stack_cur[..width],
            )
        } else {
            heap_p2.resize(width, inf);
            heap_p1.resize(width, inf);
            heap_cur.resize(width, inf);
            (&mut heap_p2, &mut heap_p1, &mut heap_cur)
        };
    prev2.fill(inf);
    prev1.fill(inf);
    for (j, cell) in prev1.iter_mut().enumerate().take((limit + 1).min(width)) {
        *cell = j;
    }
    for i in 1..=m {
        let low = i.saturating_sub(limit).max(1);
        let high = (i + limit).min(n);
        if low > 1 {
            cur[low - 1] = inf;
        }
        cur[0] = if i <= limit { i } else { inf };
        let mut row_min = cur[0];
        for j in low..=high {
            let cost = usize::from(!eq(i - 1, j - 1));
            let mut best = (prev1[j] + 1).min(cur[j - 1] + 1).min(prev1[j - 1] + cost);
            if i > 1 && j > 1 && eq(i - 1, j - 2) && eq(i - 2, j - 1) {
                best = best.min(prev2[j - 2] + 1);
            }
            cur[j] = best;
            if best < row_min {
                row_min = best;
            }
        }
        if high < n {
            cur[high + 1] = inf;
        }
        if row_min > limit {
            return None;
        }
        std::mem::swap(&mut prev2, &mut prev1);
        std::mem::swap(&mut prev1, &mut cur);
    }
    let found = if prefix {
        let from = m.saturating_sub(limit).min(n);
        prev1[from..=n].iter().copied().min()?
    } else {
        prev1[n]
    };
    (found <= limit).then_some(found)
}

#[cfg(test)]
#[path = "typo_test.rs"]
mod tests;
