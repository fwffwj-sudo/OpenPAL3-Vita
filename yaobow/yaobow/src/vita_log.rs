use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// simplelog streams timestamp, level and format arguments independently.
/// Coalesce fragments *above* the reopenable handle, but write every complete
/// record immediately. Keep the last line available on suspend and crash.
pub(super) fn records<W: Write>(sink: W) -> io::LineWriter<W> {
    io::LineWriter::with_capacity(2048, sink)
}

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

    #[derive(Default)]
    struct Counter {
        bytes: Vec<u8>,
        writes: usize,
    }

    impl Write for Counter {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            self.writes += 1;
            self.bytes.extend_from_slice(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn simultaneous_hits_emit_one_write_per_record_without_waiting_for_flush() {
        let hits = |out: &mut dyn Write| -> io::Result<()> {
            for slot in [7, 10] {
                out.write_all(b"07:46:49")?;
                out.write_all(b" [INFO] ")?;
                writeln!(out, "PAL3 melee {slot}(Some(7305)) -> 0: Hp(-15), hp_after_update=67")?;
            }
            Ok(())
        };
        let mut raw = Counter::default();
        hits(&mut raw).unwrap();
        let mut buffered = records(Counter::default());
        hits(&mut buffered).unwrap();
        assert_eq!(buffered.get_ref().bytes, raw.bytes);
        assert_eq!(buffered.get_ref().writes, 2);
        assert!(raw.writes > 2);
    }

    #[test]
    fn incomplete_line_survives_handle_loss_and_explicit_flush() {
        let path = std::env::temp_dir().join(format!("pal3-buffered-{}.txt", std::process::id()));
        let mut log = records(VitaLog::create(&path).unwrap());
        writeln!(log, "before").unwrap();
        log.write_all(b"after ").unwrap();
        log.get_mut().file = File::open(&path).unwrap();
        writeln!(log, "wake").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"before\nafter wake\n");
        log.write_all(b"tail").unwrap();
        log.flush().unwrap();
        drop(log);
        assert_eq!(std::fs::read(&path).unwrap(), b"before\nafter wake\ntail");
        std::fs::remove_file(path).unwrap();
    }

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
