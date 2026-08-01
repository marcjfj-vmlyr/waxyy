use std::{fs, path::Path};

/// Replaces a small state file without ever exposing a partially written
/// version at its final path. State is intentionally local and non-critical,
/// so a failed replacement leaves the previous file intact.
pub(crate) fn write_atomically(path: &Path, contents: &str) -> std::io::Result<()> {
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&temporary, contents)?;
    if let Err(error) = fs::rename(&temporary, path) {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };

    use super::write_atomically;

    #[test]
    fn replacement_never_leaves_the_temporary_file_as_state() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be after the Unix epoch")
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "waxyy-storage-test-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join("state");
        fs::write(&path, "old").unwrap();

        write_atomically(&path, "new").unwrap();

        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        assert!(!path
            .with_extension(format!("{}.tmp", std::process::id()))
            .exists());
        fs::remove_dir_all(directory).unwrap();
    }
}
