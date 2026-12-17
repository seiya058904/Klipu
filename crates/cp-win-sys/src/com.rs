use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};

const VERBATIM: &str = r"\\?\";
const VERBATIM_UNC: &str = r"\\?\UNC\";

pub struct Apartment {
    ours: bool,
}

impl Apartment {
    pub fn enter() -> Self {
        let entered =
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        Self {
            ours: entered.is_ok(),
        }
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        if self.ours {
            unsafe { CoUninitialize() };
        }
    }
}

pub fn shell_path(path: &std::path::Path) -> Option<std::path::PathBuf> {
    let absolute = path.canonicalize().ok()?;
    let text = absolute.to_str()?;
    Some(std::path::PathBuf::from(strip_verbatim(text)))
}

fn strip_verbatim(text: &str) -> String {
    if text.len() >= VERBATIM_UNC.len()
        && text.is_char_boundary(VERBATIM_UNC.len())
        && text[..VERBATIM_UNC.len()].eq_ignore_ascii_case(VERBATIM_UNC)
    {
        format!(r"\\{}", &text[VERBATIM_UNC.len()..])
    } else if let Some(plain) = text.strip_prefix(VERBATIM) {
        plain.to_owned()
    } else {
        text.to_owned()
    }
}

#[cfg(test)]
#[path = "com_test.rs"]
mod tests;
