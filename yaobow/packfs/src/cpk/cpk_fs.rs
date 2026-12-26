use crate::create_reader;
#[cfg(not(any(vita, test)))]
use crate::memory_file::MemoryFile;

use super::{CpkArchive, CpkEntry};
use encoding::{EncoderTrap, Encoding};
use mini_fs::{Entries, Entry, EntryKind, Store};
use std::{cell::RefCell, ffi::OsString, path::Path, rc::Rc};

pub struct CpkFs {
    cpk_archive: RefCell<CpkArchive>,
    entry: Option<CpkEntry>,
    #[cfg(any(vita, test))]
    path: std::path::PathBuf,
}

impl CpkFs {
    pub fn new<P: AsRef<Path>>(cpk_path: P) -> anyhow::Result<CpkFs> {
        #[cfg(not(vita))]
        let reader = create_reader(cpk_path.as_ref())?;
        #[cfg(vita)]
        let reader: Box<dyn common::SeekRead> =
            match crate::vita_reader::ArchiveView::open(cpk_path.as_ref(), None) {
                Ok(view) => Box::new(view),
                Err(_) => create_reader(cpk_path.as_ref())?,
            };
        let cpk_archive = RefCell::new(CpkArchive::load(reader)?);

        #[cfg(any(windows, linux, macos))]
        let entry = Some(cpk_archive.borrow_mut().build_directory()?);

        #[cfg(any(android, vita))]
        let entry = None;

        Ok(CpkFs {
            cpk_archive, entry,
            #[cfg(any(vita, test))]
            path: cpk_path.as_ref().to_owned(),
        })
    }
}

impl Store for CpkFs {
    #[cfg(not(any(vita, test)))]
    type File = MemoryFile;
    #[cfg(any(vita, test))]
    type File = mini_fs::File;

    fn open_path(&self, path: &Path) -> std::io::Result<Self::File> {
        // need ad-hoc conversion to windows path
        // since the crc hashed path was hard-coded with back-slash dir separator
        let path = path.to_string_lossy().replace("/", r"\");
        let path = Path::new(path.chars().as_str());
        let key = encoding::all::GBK
            .encode(&path.to_str().unwrap().to_lowercase(), EncoderTrap::Ignore)
            .unwrap();
        let mut archive = self.cpk_archive.borrow_mut();
        // A stored entry can be read as a bounded file. If an additional
        // descriptor is unavailable, the existing mount remains usable.
        #[cfg(any(vita, test))]
        if let Some(range) = archive.stored_region(&key)
            && let Ok(file) = crate::vita_reader::ArchiveView::open(&self.path, Some(range))
        {
            return Ok(file.into());
        }
        archive.open(&key).map(Into::into)
    }

    fn entries_path(&self, p: &Path) -> std::io::Result<Entries<'_>> {
        if let Some(entry) = self.entry.as_ref() {
            let entries = entry.ls(p)?;
            Ok(Entries::new(CpkEntryIter::new(Box::new(
                entries.into_iter(),
            ))))
        } else {
            let name = p.to_string_lossy().replace('/', "\\").to_lowercase();
            let name = encoding::all::GBK
                .encode(name.trim_matches('\\'), EncoderTrap::Strict)
                .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
            let entries = self.cpk_archive.borrow_mut().list_directory(&name)?;
            Ok(Entries::new(entries.into_iter().map(|(name, directory)| {
                Ok(Entry {
                    name: name.into(),
                    kind: if directory { EntryKind::Dir } else { EntryKind::File },
                })
            })))
        }
    }
}

pub struct CpkEntryIter<'a> {
    entries: Box<dyn Iterator<Item = Rc<RefCell<CpkEntry>>> + 'a>,
}

impl<'a> CpkEntryIter<'a> {
    pub fn new(entries: Box<dyn Iterator<Item = Rc<RefCell<CpkEntry>>> + 'a>) -> Self {
        Self { entries }
    }
}

impl<'a> Iterator for CpkEntryIter<'a> {
    type Item = std::io::Result<Entry>;

    fn next(&mut self) -> Option<Self::Item> {
        self.entries.next().and_then(|e| {
            Some(Ok(Entry {
                name: OsString::from(e.borrow().name()),
                kind: if e.borrow().is_dir() {
                    EntryKind::Dir
                } else {
                    EntryKind::File
                },
            }))
        })
    }
}
