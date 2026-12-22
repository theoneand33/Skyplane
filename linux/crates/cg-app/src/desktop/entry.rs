//! The entry in the application menu. The portals take an application's name from it, and grant
//! global shortcuts only to applications that have one.

use std::env::{current_exe, split_paths, var_os};
use std::fs::{create_dir_all, read_to_string, write};
use std::io::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};

/// Writes the entry to the user's `data` folder, unless a package has brought one.
pub fn install(data: &Path, app_id: &str) -> Result<()> {
    let file = Path::new("applications").join(format!("{app_id}.desktop"));
    if system_data().iter().any(|folder| folder.join(&file).exists()) {
        return Ok(());
    }
    let program = current_exe()?;
    let entry = entry(program.to_str().ok_or_else(|| Error::new(ErrorKind::InvalidInput, "its path is not valid text"))?);
    let file = data.join(file);
    if read_to_string(&file).is_ok_and(|written| written == entry) {
        return Ok(());
    }
    create_dir_all(data.join("applications"))?;
    write(file, entry)
}

fn system_data() -> Vec<PathBuf> {
    let folders = var_os("XDG_DATA_DIRS").filter(|folders| !folders.is_empty());
    split_paths(&folders.unwrap_or_else(|| "/usr/local/share:/usr/share".into())).collect()
}

fn entry(program: &str) -> String {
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
        "[Desktop Entry]\nType=Application\nName=Cloudglide\nComment=Desktop assistant\nExec=\"{quoted}\"\n\
         Categories=Utility;\nStartupNotify=false\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_entry_starts_this_program() {
        let data = tempfile::tempdir().unwrap();
        install(data.path(), "dev.cloudglide.Test").unwrap();
        let written = read_to_string(data.path().join("applications/dev.cloudglide.Test.desktop")).unwrap();
        assert!(written.contains(&format!("Exec=\"{}\"\n", current_exe().unwrap().display())), "{written}");
    }

    #[test]
    fn unusual_paths_are_quoted() {
        assert!(entry(r#"/a b/50%/$x/"y"\z"#).contains(r#"Exec="/a b/50%%/\\$x/\\"y\\"\\\\z""#));
    }
}
