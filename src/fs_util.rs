//! File writes that never leave a half-written file behind.

use std::{fs, io, path::Path};

use anyhow::Context;

/// Replaces the file at `path` with `contents` in one rename, creating its directory
/// if needed. A symlink is followed, so the link survives and its target is replaced;
/// an existing file keeps its permissions. Returns the metadata of the new file.
pub fn replace_atomically(path: &Path, contents: &[u8]) -> anyhow::Result<fs::Metadata> {
    let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let dir = path.parent().context("path has no parent directory")?;
    fs::create_dir_all(dir)?;
    let mut tmp_name = path.file_name().context("path has no file name")?.to_os_string();
    tmp_name.push(format!(".tmp{}", std::process::id()));
    let tmp = dir.join(tmp_name);
    write_then_rename(&path, &tmp, contents).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

fn write_then_rename(path: &Path, tmp: &Path, contents: &[u8]) -> anyhow::Result<fs::Metadata> {
    fs::write(tmp, contents)?;
    match fs::metadata(path) {
        Ok(existing) => fs::set_permissions(tmp, existing.permissions())?,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err.into()),
    }
    // The temporary file becomes `path`, so this is the new file's metadata
    // whatever else touches the path afterwards.
    let written = fs::metadata(tmp)?;
    fs::rename(tmp, path)?;
    Ok(written)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{PermissionsExt, symlink};

    use super::*;

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("faro-fs-util-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_new_file_and_its_missing_directory_are_created() {
        let dir = temp_dir("new");
        let path = dir.join("a/b/file");
        replace_atomically(&path, b"hello").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "hello");
        let leftovers: Vec<_> = fs::read_dir(path.parent().unwrap()).unwrap().collect();
        assert_eq!(leftovers.len(), 1, "no temporary file stays behind");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_existing_files_mode_is_kept() {
        let dir = temp_dir("mode");
        let path = dir.join("file");
        fs::write(&path, "old").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        let written = replace_atomically(&path, b"new").unwrap();
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o640);
        assert_eq!(written.permissions().mode() & 0o777, 0o640);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_symlink_stays_and_its_target_is_replaced() {
        let dir = temp_dir("link");
        let real = dir.join("real");
        let link = dir.join("link");
        fs::write(&real, "old").unwrap();
        symlink(&real, &link).unwrap();
        replace_atomically(&link, b"new").unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(fs::read_to_string(&real).unwrap(), "new");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_write_leaves_no_temporary_file() {
        let dir = temp_dir("fail");
        // A directory at the target makes the final rename fail.
        let path = dir.join("target");
        fs::create_dir(&path).unwrap();
        fs::write(path.join("inside"), "x").unwrap();
        assert!(replace_atomically(&path, b"new").is_err());
        let names: Vec<_> = fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(names, ["target"]);
        let _ = fs::remove_dir_all(&dir);
    }
}
