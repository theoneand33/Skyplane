//! The entry in the application menu. The portals take an application's name from it, and grant
//! global shortcuts only to applications that have one.

use std::env::{current_exe, split_paths, var_os};
use std::fs::{create_dir_all, read_to_string, write};
use std::io::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};

const ICON: &str = include_str!("../../../../../../assets/icon.svg");

/// What starts Skyplane. The files of an AppImage are only there while it runs, so that is the AppImage.
pub fn program() -> Result<PathBuf> {
    var_os("APPIMAGE").map_or_else(current_exe, |image| Ok(image.into()))
}

/// Writes the entry and its icon to the user's `data` folder, unless a package has brought them.
pub fn install(data: &Path, app_id: &str, program: &Path) -> Result<()> {
    let file = Path::new("applications").join(format!("{app_id}.desktop"));
    if system_data().iter().any(|folder| folder.join(&file).exists()) {
        return Ok(());
    }
    let program = program.to_str().ok_or_else(|| Error::new(ErrorKind::InvalidInput, "its path is not valid text"))?;
    keep(&data.join("icons/hicolor/scalable/apps").join(format!("{app_id}.svg")), ICON)?;
    keep(&data.join(file), &entry(app_id, program))
}

/// Writes the file unless it is there already.
fn keep(file: &Path, content: &str) -> Result<()> {
    if read_to_string(file).is_ok_and(|written| written == content) {
        return Ok(());
    }
    file.parent().map_or(Ok(()), create_dir_all)?;
    write(file, content)
}

fn system_data() -> Vec<PathBuf> {
    let folders = var_os("XDG_DATA_DIRS").filter(|folders| !folders.is_empty());
    split_paths(&folders.unwrap_or_else(|| "/usr/local/share:/usr/share".into())).collect()
}

fn entry(app_id: &str, program: &str) -> String {
    // The specification has two layers: one for text, and one for quoted arguments.
    let mut quoted = String::new();
    for letter in program.chars() {
        match letter {
            '"' | '`' | '$' => quoted.extend(['\\', '\\', letter]),
            '\\' => quoted.push_str(r"\\\\"),
            '%' => quoted.push_str("%%"),
            _ => quoted.push(letter),
        }
    }
    format!(
        "[Desktop Entry]\nType=Application\nName=Skyplane\nComment=Desktop assistant\nExec=\"{quoted}\"\n\
         Icon={app_id}\n\
         Categories=Utility;\nStartupNotify=false\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_entry_starts_this_program() {
        let data = tempfile::tempdir().unwrap();
        install(data.path(), "io.github.theoneand33.Skyplane.Test", &program().unwrap()).unwrap();
        assert!(data.path().join("icons/hicolor/scalable/apps/io.github.theoneand33.Skyplane.Test.svg").exists());
        let written = read_to_string(data.path().join("applications/io.github.theoneand33.Skyplane.Test.desktop")).unwrap();
        assert!(written.contains(&format!("Exec=\"{}\"\n", current_exe().unwrap().display())), "{written}");
        assert!(written.contains("Icon=io.github.theoneand33.Skyplane.Test\n"), "{written}");
    }

    #[test]
    fn unusual_paths_are_quoted() {
        assert!(
            entry("io.github.theoneand33.Skyplane.Test", r#"/a b/50%/$x/"y"\z"#)
                .contains(r#"Exec="/a b/50%%/\\$x/\\"y\\"\\\\z""#)
        );
    }
}
