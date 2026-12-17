use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows::Win32::UI::Shell::{
    ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{PCWSTR, w};

use crate::com::{Apartment, shell_path};

const MAX_EXT: usize = 32;

const RUNS_WHEN_OPENED: &[&str] = &[
    "application",
    "appref-ms",
    "appx",
    "appxbundle",
    "bat",
    "cdxml",
    "chm",
    "cmd",
    "com",
    "cpl",
    "diagcab",
    "exe",
    "gadget",
    "hta",
    "inf",
    "ins",
    "isp",
    "jar",
    "jnlp",
    "js",
    "jse",
    "library-ms",
    "lnk",
    "msc",
    "msh",
    "msh1",
    "msh1xml",
    "msh2",
    "msh2xml",
    "mshxml",
    "msi",
    "msix",
    "msixbundle",
    "msp",
    "mst",
    "msu",
    "pif",
    "ps1",
    "ps1xml",
    "ps2",
    "ps2xml",
    "psc1",
    "psc2",
    "psd1",
    "psm1",
    "reg",
    "scf",
    "scr",
    "sct",
    "search-ms",
    "searchconnector-ms",
    "settingcontent-ms",
    "shb",
    "shs",
    "url",
    "vb",
    "vbe",
    "vbs",
    "website",
    "wsc",
    "wsf",
    "wsh",
];

const _: () = {
    let mut i = 0;
    while i < RUNS_WHEN_OPENED.len() {
        assert!(RUNS_WHEN_OPENED[i].len() <= MAX_EXT);
        if i > 0 {
            let prev = RUNS_WHEN_OPENED[i - 1].as_bytes();
            let curr = RUNS_WHEN_OPENED[i].as_bytes();
            let mut k = 0;
            let mut ordered = false;
            while k < prev.len() && k < curr.len() {
                if prev[k] < curr[k] {
                    ordered = true;
                    break;
                }
                assert!(prev[k] == curr[k]);
                k += 1;
            }
            assert!(ordered || prev.len() < curr.len());
        }
        i += 1;
    }
};

const LAUNCHED: usize = 32;

fn is_bidi_override(c: char) -> bool {
    matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

pub fn runs_when_opened(path: &Path) -> bool {
    let Some(raw) = path.to_str() else {
        return true;
    };
    if raw.chars().any(|c| c.is_control() || is_bidi_override(c)) {
        return true;
    }
    let trimmed = raw.trim_end_matches(['\\', '/']);
    let has_separator = trimmed.contains(['\\', '/']);
    let mut name = trimmed.rsplit(['\\', '/']).next().unwrap_or(trimmed);
    if !has_separator
        && name.len() >= 2
        && name.as_bytes()[0].is_ascii_alphabetic()
        && name.as_bytes()[1] == b':'
    {
        name = &name[2..];
    }
    if name.contains(':') {
        return true;
    }
    let clean = name.trim_end_matches(|c: char| c == '.' || c.is_whitespace());
    let Some((_, ext)) = clean.rsplit_once('.') else {
        return false;
    };
    if ext.starts_with('{') && ext.ends_with('}') {
        return true;
    }
    if ext.is_empty() || ext.len() > MAX_EXT || !ext.is_ascii() {
        return false;
    }
    let mut lower = [0u8; MAX_EXT];
    for (dst, src) in lower.iter_mut().zip(ext.bytes()) {
        *dst = src.to_ascii_lowercase();
    }
    let Ok(key) = std::str::from_utf8(&lower[..ext.len()]) else {
        return false;
    };
    RUNS_WHEN_OPENED.binary_search(&key).is_ok()
}

pub fn open(path: &Path) -> bool {
    if runs_when_opened(path) {
        return reveal(path);
    }
    let Some(absolute) = shell_path(path) else {
        return false;
    };
    if runs_when_opened(&absolute) {
        return reveal_absolute(&absolute);
    }
    let wide = encode_wide(&absolute);
    let _apartment = Apartment::enter();

    let instance = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    instance.0 as usize > LAUNCHED
}

fn is_safe_web_link(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    let Some((scheme, rest)) = trimmed.split_once("://") else {
        return false;
    };
    !rest.is_empty()
        && (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
}

pub fn open_link(url: &str) -> bool {
    if !is_safe_web_link(url) {
        return false;
    }
    let wide: Vec<u16> = url
        .trim()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let _apartment = Apartment::enter();
    let instance = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    instance.0 as usize > LAUNCHED
}

pub fn reveal(path: &Path) -> bool {
    let Some(absolute) = shell_path(path) else {
        return false;
    };
    reveal_absolute(&absolute)
}

fn reveal_absolute(absolute: &Path) -> bool {
    let wide = encode_wide(absolute);
    let _apartment = Apartment::enter();

    let list = unsafe { ILCreateFromPathW(PCWSTR(wide.as_ptr())) };
    if list.is_null() {
        return false;
    }

    let selected = unsafe { SHOpenFolderAndSelectItems(list, None, 0) };

    unsafe { ILFree(Some(list)) };
    selected.is_ok()
}

fn encode_wide(absolute: &Path) -> Vec<u16> {
    absolute
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

#[cfg(test)]
fn wide_of(path: &Path) -> Option<Vec<u16>> {
    shell_path(path).map(|absolute| encode_wide(&absolute))
}

#[cfg(test)]
#[path = "files_test.rs"]
mod tests;
