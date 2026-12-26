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
    file: Option<Box<dyn SeekRead + Send>>,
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

// A CPK is immutable while mounted. Read neighbouring small entries in
// pages and leave the descriptor's recovery cursor independent of virtual
// seeks. A bounded view also lets a large stored entry be read on demand.
const PAGE: usize = 16 * 1024;
pub(crate) struct ArchiveView {
    reader: ArchiveReader,
    start: u64,
    len: u64,
    pos: u64,
    pages: std::collections::VecDeque<(u64, Vec<u8>)>,
    #[cfg(test)]
    reads: usize,
}

impl ArchiveView {
    pub(crate) fn open(path: &Path, range: Option<(u64, u64)>) -> io::Result<Self> {
        let reader = ArchiveReader::open(path)?;
        let size = reader.len.ok_or_else(|| io::Error::other("unknown archive length"))?;
        let (start, len) = range.unwrap_or((0, size));
        if start > size || len > size - start {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(Self {
            reader, start, len, pos: 0, pages: Default::default(),
            #[cfg(test)]
            reads: 0,
        })
    }

    fn direct(&mut self, offset: u64, dst: &mut [u8]) -> io::Result<()> {
        if self.reader.pos != self.start + offset {
            self.reader.seek(SeekFrom::Start(self.start + offset))?;
        }
        #[cfg(test)]
        { self.reads += 1; }
        self.reader.read_exact(dst)
    }
}

impl Read for ArchiveView {
    fn read(&mut self, dst: &mut [u8]) -> io::Result<usize> {
        let n = self.len.saturating_sub(self.pos).min(dst.len() as u64) as usize;
        if n == 0 {
            return Ok(0);
        }
        if n > PAGE / 4 {
            self.direct(self.pos, &mut dst[..n])?;
        } else {
            let mut copied = 0;
            while copied < n {
                let at = self.pos + copied as u64;
                let offset = at / PAGE as u64 * PAGE as u64;
                let within = (at - offset) as usize;
                // At most 64 KiB per mounted archive. Never publish a page
                // after a failed seek/read; a later retry sees the old cursor.
                let bytes = if let Some(i) = self.pages.iter().position(|p| p.0 == offset) {
                    self.pages.remove(i).unwrap().1
                } else {
                    let mut buf = if self.pages.len() == 4 {
                        self.pages.pop_back().unwrap().1
                    } else {
                        Vec::new()
                    };
                    buf.resize((self.len - offset).min(PAGE as u64) as usize, 0);
                    self.direct(offset, &mut buf)?;
                    buf
                };
                let count = (bytes.len() - within).min(n - copied);
                dst[copied..copied + count].copy_from_slice(&bytes[within..within + count]);
                self.pages.push_front((offset, bytes));
                copied += count;
            }
        }
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for ArchiveView {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let pos = match from {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::Current(n) => self.pos.checked_add_signed(n),
            SeekFrom::End(n) => self.len.checked_add_signed(n),
        }.ok_or(io::ErrorKind::InvalidInput)?;
        self.pos = pos;
        Ok(pos)
    }
}

impl mini_fs::UserFile for ArchiveView {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Cursor, sync::{Arc, atomic::{AtomicBool, Ordering}}};

    #[test]
    fn bounded_view_keeps_offsets_and_does_not_read_past_entry() {
        let path = Path::new("Cargo.toml");
        let src = std::fs::read(path).unwrap();
        let mut view = ArchiveView::open(path, Some((3, 45))).unwrap();
        assert!(view.seek(SeekFrom::Current(-1)).is_err());
        assert_eq!(view.seek(SeekFrom::End(-2)).unwrap(), 43);
        let mut dst = [0; 32];
        assert_eq!(view.read(&mut dst).unwrap(), 2);
        assert_eq!(&dst[..2], &src[46..48]);
        assert_eq!(view.read(&mut dst).unwrap(), 0);
        view.rewind().unwrap();
        view.read_exact(&mut dst).unwrap();
        assert_eq!(&dst, &src[3..35]);
        assert_eq!(view.reads, 1);
        assert!(ArchiveView::open(path, Some((3, u64::MAX))).is_err());
    }

    #[test]
    fn pages_cross_boundaries_and_recover_after_suspend() {
        let path = std::env::temp_dir().join(format!("packfs-pages-{}.tmp", std::process::id()));
        let src: Vec<u8> = (0..PAGE * 3).map(|i| (i % 251) as u8).collect();
        let mut file = File::create_new(&path).unwrap();
        std::io::Write::write_all(&mut file, &src).unwrap();
        drop(file);
        let mut view = ArchiveView::open(&path, None).unwrap();
        let mut dst = [0; 16];
        view.read_exact(&mut dst).unwrap();
        suspend(&mut view.reader).store(true, Ordering::Relaxed);
        view.seek(SeekFrom::Start((PAGE - 8) as u64)).unwrap();
        view.read_exact(&mut dst).unwrap();
        assert_eq!(&dst, &src[PAGE-8..PAGE+8]);
        assert_eq!(view.reads, 2);
        view.seek(SeekFrom::Start(17)).unwrap();
        let mut direct = vec![0; PAGE / 2];
        view.read_exact(&mut direct).unwrap();
        assert_eq!(&direct, &src[17..17 + PAGE / 2]);
        drop(view);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH"]
    fn shipped_m02_lightmaps_match_individual_reads() {
        use crate::cpk::CpkArchive;
        use std::collections::HashSet;
        struct Counted(ArchiveView, RcCount);
        type RcCount = std::rc::Rc<std::cell::Cell<usize>>;
        impl Seek for Counted {
            fn seek(&mut self, p: SeekFrom) -> io::Result<u64> { self.0.seek(p) }
        }
        impl Read for Counted {
            fn read(&mut self, dst: &mut [u8]) -> io::Result<usize> {
                let r = self.0.read(dst);
                self.1.set(self.0.reads);
                r
            }
        }
        let path = PathBuf::from(std::env::var_os("PAL3_ASSET_PATH").unwrap()).join("scene/M02.cpk");
        let calls = RcCount::default();
        let mut cached = CpkArchive::load(Box::new(Counted(
            ArchiveView::open(&path, None).unwrap(), calls.clone(),
        ))).unwrap();
        let mut reference = CpkArchive::load(Box::new(ArchiveReader::open(&path).unwrap())).unwrap();
        let mut pol = reference.open_str(r"1\1.pol").unwrap();
        let model = fileformats::pol::read_pol(&mut pol).unwrap();
        let mut seen = HashSet::new();
        let start = calls.get();
        for mesh in model.meshes {
            for info in mesh.material_info {
                for name in info.texture_names {
                    let path = Path::new(&name.as_str().unwrap()).with_extension("dds");
                    let key = format!("1\\{}", path.display()).to_lowercase();
                    if !seen.insert(key.clone()) { continue; }
                    let expected = reference.open_str(&key).unwrap().content();
                    assert_eq!(cached.open_str(&key).unwrap().content(), expected, "{key}");
                }
            }
        }
        eprintln!("M02 ground: {} textures, {} backing reads",seen.len(),calls.get()-start);
        assert!(seen.len() > 2000 && calls.get() - start < seen.len()/3);
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH"]
    fn shipped_flexeff_reads_only_packed_prefix() {
        use crate::cpk::CpkFs;
        use mini_fs::Store;
        let path = PathBuf::from(std::env::var_os("PAL3_ASSET_PATH").unwrap()).join("basedata/basedata.cpk");
        let fs = CpkFs::new(&path).unwrap();
        let mut file = fs.open_path(Path::new("cbdata/flexeff.data")).unwrap();
        let len = file.seek(SeekFrom::End(0)).unwrap();
        assert_eq!(len, 9297120);
        file.rewind().unwrap();
        let mut prefix = vec![0; 0x2c047];
        file.read_exact(&mut prefix).unwrap();
        let mini_fs::File::User(view) = &file else { panic!() };
        let view = (view.as_ref() as &dyn std::any::Any).downcast_ref::<ArchiveView>().unwrap();
        assert_eq!(view.reads, 1);
        assert_eq!(view.pos, prefix.len() as u64);
        assert!(view.pages.is_empty());
        fileformats::pal3::effect::EffectCatalog::read(&prefix).unwrap();
        let mut reference = crate::cpk::CpkArchive::load(Box::new(ArchiveReader::open(&path).unwrap())).unwrap();
        let full = reference.open_str(r"cbdata\flexeff.data").unwrap().content();
        assert_eq!(&full[..prefix.len()], &prefix);
        assert_eq!(file.seek(SeekFrom::End(-13)).unwrap(), len - 13);
        let mut tail = vec![];
        file.read_to_end(&mut tail).unwrap();
        assert_eq!(tail,full[full.len()-13..]);
    }

    // Model a descriptor that stops accepting both reads and seeks on wake.
    struct Suspended<R>(R, Arc<AtomicBool>);

    impl<R: Read> Read for Suspended<R> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.1.load(Ordering::Relaxed) {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            self.0.read(buf)
        }
    }
    impl<R: Seek> Seek for Suspended<R> {
        fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
            if self.1.load(Ordering::Relaxed) {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            self.0.seek(from)
        }
    }

    fn suspend(reader: &mut ArchiveReader) -> Arc<AtomicBool> {
        let flag = Arc::new(AtomicBool::new(false));
        reader.file = Some(Box::new(Suspended(reader.file.take().unwrap(), flag.clone())));
        flag
    }

    #[test]
    fn resume_reads_and_relative_seeks_at_last_successful_offset() {
        let mut r = ArchiveReader::open(Path::new("Cargo.toml")).unwrap();
        let expected = std::fs::read("Cargo.toml").unwrap();
        r.seek(SeekFrom::Start(7)).unwrap();
        suspend(&mut r).store(true, Ordering::Relaxed);
        let mut buf = [0; 11];
        r.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, &expected[7..18]);
        suspend(&mut r).store(true, Ordering::Relaxed);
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
        suspend(&mut r).store(true, Ordering::Relaxed);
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
        wake.store(true, Ordering::Relaxed);
        let mut after = Vec::new();
        archive.open_str("y.scn").unwrap().read_to_end(&mut after).unwrap();
        assert_eq!(before, after);
    }
}
