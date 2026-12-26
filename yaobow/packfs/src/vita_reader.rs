//! A mounted archive can outlive a Vita suspend/resume cycle. Keep its
//! logical cursor independent of the OS descriptor and retry one failed
//! operation on a fresh descriptor. Do not rebuild the archive index.
use common::SeekRead;
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

pub(super) struct ArchiveReader {
    path: PathBuf,
    file: Option<Box<dyn SeekRead>>,
    pos: u64,
    len: Option<u64>,
}

impl ArchiveReader {
    pub(super) fn open(path: &Path) -> io::Result<Self> {
        let file = File::open(path)?;
        let len = file.metadata().ok().map(|meta| meta.len());
        Ok(Self {
            path: path.to_owned(),
            file: Some(Box::new(file)),
            pos: 0,
            len,
        })
    }

    fn with_file<T>(&mut self, mut op: impl FnMut(&mut dyn SeekRead) -> io::Result<T>) -> io::Result<T> {
        if let Some(file) = self.file.as_deref_mut() {
            match op(file) {
                Ok(value) => return Ok(value),
                Err(e) => {
                    log::warn!("vita: reopening {} at {} after {e}", self.path.display(), self.pos);
                }
            }
        }
        // Close the old handle first, even if the device is still unavailable.
        // If recovery fails, the next operation starts from the last good cursor.
        self.file = None;
        let mut file = File::open(&self.path)?;
        if let Some(len) = self.len
            && file.metadata()?.len() != len
        {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "mounted archive changed size"));
        }
        if file.seek(SeekFrom::Start(self.pos))? != self.pos {
            return Err(io::Error::other("could not restore archive offset"));
        }
        let value = op(&mut file)?;
        self.file = Some(Box::new(file));
        log::info!("vita: resumed archive {}", self.path.display());
        Ok(value)
    }
}

impl Read for ArchiveReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let more = !buf.is_empty() && self.len.is_some_and(|len| self.pos < len);
        let n = self.with_file(|file| match file.read(buf)? {
            0 if more => Err(io::ErrorKind::UnexpectedEof.into()),
            n => Ok(n),
        })?;
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for ArchiveReader {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let pos = self.with_file(|file| {
            let pos = file.seek(from)?;
            if let SeekFrom::Start(expected) = from
                && pos != expected
            {
                return Err(io::Error::other("archive seek did not reach requested offset"));
            }
            Ok(pos)
        })?;
        self.pos = pos;
        Ok(pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, io::Cursor, rc::Rc};

    // Model a descriptor that stops accepting both reads and seeks on wake.
    struct Suspended<R>(R, Rc<Cell<bool>>);

    impl<R: Read> Read for Suspended<R> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.1.get() {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            self.0.read(buf)
        }
    }
    impl<R: Seek> Seek for Suspended<R> {
        fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
            if self.1.get() {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            self.0.seek(from)
        }
    }

    fn suspend(reader: &mut ArchiveReader) -> Rc<Cell<bool>> {
        let flag = Rc::new(Cell::new(false));
        reader.file = Some(Box::new(Suspended(reader.file.take().unwrap(), flag.clone())));
        flag
    }

    #[test]
    fn resume_reads_and_relative_seeks_at_last_successful_offset() {
        let mut r = ArchiveReader::open(Path::new("Cargo.toml")).unwrap();
        let expected = std::fs::read("Cargo.toml").unwrap();
        r.seek(SeekFrom::Start(7)).unwrap();
        suspend(&mut r).set(true);
        let mut buf = [0; 11];
        r.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, &expected[7..18]);
        suspend(&mut r).set(true);
        assert_eq!(r.seek(SeekFrom::Current(-3)).unwrap(), 15);
        r.file = Some(Box::new(Cursor::new(Vec::<u8>::new())));
        r.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, &expected[15..26]);
        r.seek(SeekFrom::End(0)).unwrap();
        assert_eq!(r.read(&mut buf).unwrap(), 0);
    }

    #[test]
    fn unavailable_device_returns_an_error_then_allows_a_later_retry() {
        let mut r = ArchiveReader::open(Path::new("Cargo.toml")).unwrap();
        r.seek(SeekFrom::Start(1)).unwrap();
        suspend(&mut r).set(true);
        r.path = PathBuf::from("missing-archive-dir/test.cpk");
        assert!(r.seek(SeekFrom::Start(6)).is_err());
        assert_eq!(r.pos, 1);
        r.path = PathBuf::from("Cargo.toml");
        let mut buf = [0; 3];
        r.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, &std::fs::read("Cargo.toml").unwrap()[1..4]);
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH"]
    fn shipped_q01_reopens_on_first_exit_from_yn10a_after_suspend() {
        let path = PathBuf::from(std::env::var_os("PAL3_ASSET_PATH").unwrap()).join("scene/Q01.cpk");
        let mut r = ArchiveReader::open(&path).unwrap();
        let wake = suspend(&mut r);
        let mut archive = crate::cpk::CpkArchive::load(Box::new(r)).unwrap();
        let mut before = Vec::new();
        archive.open_str("y.scn").unwrap().read_to_end(&mut before).unwrap();
        assert!(before.starts_with(b"SCN\0"));
        archive.open_str("yn10a.scn").unwrap();
        wake.set(true);
        let mut after = Vec::new();
        archive.open_str("y.scn").unwrap().read_to_end(&mut after).unwrap();
        assert_eq!(before, after);
    }
}
