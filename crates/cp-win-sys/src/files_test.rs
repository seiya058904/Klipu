use super::*;

#[test]
fn what_would_run_is_revealed_instead_of_opened() {
    for name in [
        "setup.exe",
        "script.BAT",
        "run.cmd",
        "tool.ps1",
        "install.msi",
        "atajo.lnk",
        "viejo.com",
        "fondo.scr",
    ] {
        assert!(runs_when_opened(Path::new(name)), "{name} se ejecuta");
    }
    for name in [
        "informe.pdf",
        "foto.png",
        "nota.txt",
        "sin-extension",
        "carpeta.d",
    ] {
        assert!(!runs_when_opened(Path::new(name)), "{name} se abre");
    }
}

#[test]
fn a_path_that_is_not_there_is_neither_opened_nor_revealed() {
    let missing = Path::new(r"C:\no-existe-nada-de-nada\ni-esto.txt");
    assert!(!open(missing));
    assert!(!reveal(missing));
    assert_eq!(wide_of(missing), None);
}

#[test]
fn the_wide_path_is_absolute_and_ends_in_a_terminator() {
    let wide = wide_of(Path::new(".")).expect("ruta");
    assert_eq!(wide.last(), Some(&0));
    let text = String::from_utf16_lossy(&wide[..wide.len() - 1]);
    assert!(text.contains(':'), "{text} no es absoluta");
    assert!(
        !text.starts_with(r"\\?\"),
        "{text} lleva el prefijo que el shell no entiende"
    );
}

#[test]
fn expanded_script_and_shell_types_are_intercepted_case_insensitively() {
    for name in [
        "dropper.vbs",
        "DROPPER.VBE",
        "payload.Js",
        "payload.JSE",
        "task.wsf",
        "task.WSH",
        "panel.hta",
        "keys.REG",
        "shortcut.url",
        "help.chm",
        "archive.jar",
        "package.msix",
        "update.msp",
        "module.psm1",
        "clickonce.application",
        "link.appref-ms",
        "search.searchConnector-ms",
        "old.pif",
        "desk.scf",
        "control.cpl",
        "console.msc",
        "setup.inf",
    ] {
        assert!(runs_when_opened(Path::new(name)), "{name} must be revealed");
    }
}

#[test]
fn malformed_and_evasive_paths_are_intercepted_safely() {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;

    for tricky in [
        "setup.exe.",
        "setup.EXE   ",
        "script.vbs. . ",
        "C:\\dir\\evil.exe\\",
        "C:/dir/evil.bat/",
        "C:evil.exe",
        "\\\\server\\share\\tool.PS1",
        ".exe",
        "invoice.pdf.exe",
        "benign.txt:evil.exe",
        "evil.exe::$DATA",
        "C:benign.txt:hidden",
        "folder.{20D04FE0-3AEA-1069-A2D8-08002B30309D}",
        "invoice\u{202E}fdp.exe",
        "bad\0name.txt",
        "bad\nname.txt",
    ] {
        assert!(
            runs_when_opened(Path::new(tricky)),
            "{tricky:?} must never be launched directly"
        );
    }

    let unpaired = OsString::from_wide(&[b'a' as u16, 0xD800, b'.' as u16, b't' as u16]);
    assert!(runs_when_opened(Path::new(&unpaired)));

    for safe in [
        "C:readme.txt",
        "C:\\docs\\report.pdf",
        "\\\\server\\share\\photo.PNG",
        ".gitignore",
        "archive.tar.gz",
        "notes.md",
        ".",
        "..",
    ] {
        assert!(
            !runs_when_opened(Path::new(safe)),
            "{safe:?} should open normally"
        );
    }
}

#[test]
fn open_link_rejects_non_web_and_malformed_urls() {
    assert!(is_safe_web_link("https://example.com/path?a=1"));
    assert!(is_safe_web_link("HTTP://example.com"));
    for bad in [
        "",
        "   ",
        "file:///C:/Windows/System32/calc.exe",
        "javascript:alert(1)",
        "https://",
        "https://example.com\0evil",
        "https://example.com\ncalc.exe",
        "https://example.com with spaces",
        "C:\\Windows\\notepad.exe",
    ] {
        assert!(!is_safe_web_link(bad), "{bad:?} must be refused");
        assert!(!open_link(bad), "{bad:?} must not launch");
    }
}
