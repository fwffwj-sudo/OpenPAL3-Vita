use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// The log is opened once at startup. A stale handle on wake must not
/// hide the resource failure, or truncate the pre-suspend session.
pub(super) struct VitaLog {
    path: PathBuf,
    file: File,
}

impl VitaLog {
    pub(super) fn create(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = path.as_ref().to_owned();
        Ok(Self { file: File::create(&path)?, path })
    }

    fn reopen(&mut self) -> io::Result<()> {
        // Never log from inside simplelog's writer lock.
        self.file = OpenOptions::new().create(true).append(true).open(&self.path)?;
        Ok(())
    }
}

impl Write for VitaLog {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self.file.write(buf) {
            Ok(0) if !buf.is_empty() => {}
            Err(_) => {}
            ok => return ok,
        }
        self.reopen()?;
        self.file.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.file.flush().is_err() {
            self.reopen()?;
            self.file.flush()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_write_reopens_in_append_mode() {
        let path = std::env::temp_dir().join(format!("pal3-log-{}.txt", std::process::id()));
        let mut log = VitaLog::create(&path).unwrap();
        log.write_all(b"before").unwrap();
        log.file = File::open(&path).unwrap(); // Simulate a failed write.
        log.write_all(b" after").unwrap();
        log.flush().unwrap();
        drop(log);
        assert_eq!(std::fs::read(&path).unwrap(), b"before after");
        std::fs::remove_file(path).unwrap();
    }
}
