use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

static SAVE_ACCESS: Mutex<()> = Mutex::new(());
static SAVE_SEQUENCE: AtomicU32 = AtomicU32::new(0);

fn backup_path(path: &Path) -> PathBuf {
    path.with_extension("json.bak")
}

pub(super) fn load<T>(path: &Path, read: impl Fn(&Path) -> io::Result<T>) -> io::Result<T> {
    let _access = SAVE_ACCESS.lock().unwrap();
    match read(path) {
        Err(primary) if matches!(primary.kind(), ErrorKind::NotFound | ErrorKind::InvalidData) => {
            match read(&backup_path(path)) {
                Ok(backup) => Ok(backup),
                Err(backup)
                    if primary.kind() == ErrorKind::NotFound
                        && backup.kind() != ErrorKind::NotFound =>
                {
                    Err(backup)
                }
                Err(_) => Err(primary),
            }
        }
        result => result,
    }
}

pub(super) fn save<T>(
    path: &Path,
    bytes: &[u8],
    read: impl FnOnce(&Path) -> io::Result<T>,
) -> io::Result<()> {
    let _access = SAVE_ACCESS.lock().unwrap();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    let (temporary, mut file) = loop {
        let sequence = SAVE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let temporary = path.with_extension(format!("json.{}.{sequence}.tmp", std::process::id()));
        match OpenOptions::new().write(true).create_new(true).open(&temporary) {
            Ok(file) => break (temporary, file),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    };
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);

    let published = written.and_then(|()| {
        // VitaSDK's rename unlinks an existing destination before moving the source.
        // Retain a readable version throughout that sequence, even after a retry.
        if cfg!(any(target_os = "vita", test)) {
            match read(path) {
                Ok(_) => fs::rename(path, backup_path(path))?,
                Err(error)
                    if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::InvalidData) => {}
                // An I/O error does not imply the primary is expendable.
                Err(error) => return Err(error),
            }
        }
        fs::rename(&temporary, path)
    });
    if published.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    published
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch() -> PathBuf {
        let sequence = SAVE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let folder = std::env::temp_dir().join(format!("pal3-save-{}-{sequence}", std::process::id()));
        fs::create_dir(&folder).unwrap();
        folder
    }

    fn read(path: &Path) -> io::Result<u32> {
        fs::read_to_string(path)?
            .parse()
            .map_err(|error| io::Error::new(ErrorKind::InvalidData, error))
    }

    fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
        save(path, bytes, read)
    }

    #[test]
    fn keeps_previous_save_and_recovers_after_interrupted_overwrite() {
        let scratch = scratch();
        let path = scratch.join("36.json");
        assert_eq!(load(&path, read).unwrap_err().kind(), ErrorKind::NotFound);
        write(&path, b"1").unwrap();
        write(&path, b"2").unwrap();
        assert_eq!(load(&path, read).unwrap(), 2);
        assert_eq!(read(&backup_path(&path)).unwrap(), 1);

        fs::rename(&path, backup_path(&path)).unwrap();
        fs::write(path.with_extension("json.interrupted.tmp"), b"3").unwrap();
        assert_eq!(load(&path, read).unwrap(), 2);

        write(&path, b"4").unwrap();
        assert_eq!(load(&path, read).unwrap(), 4);
        assert_eq!(read(&backup_path(&path)).unwrap(), 2);
        fs::remove_dir_all(scratch).unwrap();
    }

    #[test]
    fn reports_damaged_slots_and_never_replaces_a_valid_backup_with_a_damaged_save() {
        let scratch = scratch();
        let path = scratch.join("5.json");
        let backup = backup_path(&path);
        fs::write(&backup, b"invalid backup").unwrap();
        assert_eq!(load(&path, read).unwrap_err().kind(), ErrorKind::InvalidData);

        fs::write(&backup, b"8").unwrap();
        fs::write(&path, b"invalid primary").unwrap();
        assert_eq!(load(&path, read).unwrap(), 8);
        write(&path, b"9").unwrap();
        assert_eq!(load(&path, read).unwrap(), 9);
        assert_eq!(read(&backup).unwrap(), 8);
        fs::remove_dir_all(scratch).unwrap();
    }

    #[test]
    fn failed_primary_read_preserves_both_versions_and_allows_retry() {
        let scratch = scratch();
        let path = scratch.join("1.json");
        write(&path, b"1").unwrap();
        write(&path, b"2").unwrap();
        let failed = save(&path, b"3", |_| {
            Err::<u32, _>(io::Error::from(ErrorKind::PermissionDenied))
        });
        assert_eq!(failed.unwrap_err().kind(), ErrorKind::PermissionDenied);
        assert_eq!(read(&path).unwrap(), 2);
        assert_eq!(read(&backup_path(&path)).unwrap(), 1);
        assert_eq!(fs::read_dir(&scratch).unwrap().count(), 2);

        write(&path, b"4").unwrap();
        assert_eq!(read(&path).unwrap(), 4);
        assert_eq!(read(&backup_path(&path)).unwrap(), 2);
        fs::remove_dir_all(scratch).unwrap();
    }

    #[test]
    fn failed_backup_rotation_leaves_the_original_file_and_cleans_up_the_temporary_file() {
        let scratch = scratch();
        let path = scratch.join("1.json");
        write(&path, b"10").unwrap();
        fs::create_dir(backup_path(&path)).unwrap();
        assert!(write(&path, b"11").is_err());
        assert_eq!(load(&path, read).unwrap(), 10);
        assert_eq!(fs::read_dir(&scratch).unwrap().count(), 2);
        fs::remove_dir_all(scratch).unwrap();
    }
}
