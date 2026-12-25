use std::fs::rename;
use std::io;
use std::path::{Path, PathBuf};

/// Puts each new file or folder in the place of the old one, or none of them. The old ones go to `aside`, an empty
/// folder. Everything has to be on one disk.
pub fn swap(pairs: &[(PathBuf, PathBuf)], aside: &Path) -> io::Result<()> {
    let mut moved: Vec<(PathBuf, &Path)> = Vec::new();
    for (number, (new, old)) in pairs.iter().enumerate() {
        let kept = aside.join(number.to_string());
        let swapped = rename(old, &kept).and_then(|()| {
            moved.push((kept, old));
            rename(new, old)
        });
        if let Err(error) = swapped {
            for (kept, old) in moved.iter().rev() {
                // What is there by now is the new one.
                let _ = rename(old, aside.join("new"));
                let _ = std::fs::remove_dir_all(aside.join("new")).or_else(|_| std::fs::remove_file(aside.join("new")));
                rename(kept, old)?;
            }
            return Err(error);
        }
    }
    Ok(())
}
