use xxhash_rust::xxh3::{Xxh3, xxh3_64};

const WHOLE_UP_TO: usize = 256 * 1024;
const BLOCKS: usize = 16;
const BLOCK: usize = 4 * 1024;

const _: () = assert!(WHOLE_UP_TO >= BLOCKS * BLOCK);
const _: () = assert!(BLOCK.is_power_of_two() && WHOLE_UP_TO.is_power_of_two());

pub fn content_hash(bytes: &[u8]) -> u64 {
    if bytes.len() <= WHOLE_UP_TO {
        return xxh3_64(bytes);
    }
    let mut hasher = Xxh3::new();
    hasher.update(&(bytes.len() as u64).to_le_bytes());
    for block in 0..BLOCKS {
        let start = bytes.len().saturating_sub(BLOCK) * block / (BLOCKS - 1);
        let end = (start + BLOCK).min(bytes.len());
        hasher.update(&bytes[start..end]);
    }
    hasher.digest()
}

pub fn content_hash_slices(slices: &[&[u8]]) -> u64 {
    let total: usize = slices.iter().map(|slice| slice.len()).sum();
    let mut hasher = Xxh3::new();
    if total <= WHOLE_UP_TO {
        for slice in slices {
            hasher.update(slice);
        }
        return hasher.digest();
    }
    hasher.update(&(total as u64).to_le_bytes());
    let mut index = 0;
    let mut base = 0;
    for block in 0..BLOCKS {
        let start = total.saturating_sub(BLOCK) * block / (BLOCKS - 1);
        let end = (start + BLOCK).min(total);
        while index < slices.len() && base + slices[index].len() <= start {
            base += slices[index].len();
            index += 1;
        }
        let mut cursor = index;
        let mut cursor_base = base;
        let mut pos = start;
        while pos < end && cursor < slices.len() {
            let slice = slices[cursor];
            let local_start = pos - cursor_base;
            let take = (end - pos).min(slice.len() - local_start);
            hasher.update(&slice[local_start..local_start + take]);
            pos += take;
            if local_start + take >= slice.len() {
                cursor_base += slice.len();
                cursor += 1;
            }
        }
    }
    hasher.digest()
}

#[cfg(test)]
#[path = "hash_test.rs"]
mod tests;
