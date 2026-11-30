//! The stock editors' file screens and the firmware's file rules (bread-app-runtime 0.4-2).
//!
//! [`App::pick_file`] pushes the file picker the stock text and braille editors use: the reader's
//! own rows, dialogs and messages, its storages (internal storage, then each USB stick or SD card
//! as it comes and goes), its sort order and its shortcut keys. It only chooses a path: the app
//! reads and writes the file.
use crate::app::{check, cstring, read_text};
use crate::{App, Error, Result, ScreenId};
use bread_sys as sys;
use std::ffi::{c_char, c_int, CString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// What the picker chooses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickMode {
    /// An existing file: folders first, then the files the filter admits; Enter on a file
    /// answers.
    Open,
    /// A folder: "select folder" answers with the folder shown.
    Folder,
    /// A file to write, in the stock Save As form: a name, "save", "cancel", "change path" and
    /// the destination. It answers with a legal name on writable storage, new or confirmed for
    /// overwriting.
    Save,
}

/// Which of the firmware's encoding lists the picker's "select encoding" offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncodingList {
    /// Text files' encodings, as the stock text editor offers them.
    Text,
    /// Braille files' (BRF) encodings.
    Braille,
}

/// A file picker request ([`App::pick_file`]). `None` leaves a choice to the firmware's default.
#[derive(Clone, Copy, Debug)]
pub struct Pick<'a> {
    pub mode: PickMode,
    /// The folder to open in, absolute; by default the documents folder. Pass the folder of the
    /// file last opened or saved, as the stock editors do. One on no storage, or gone, opens the
    /// documents folder.
    pub start: Option<&'a Path>,
    /// The name to put the cursor on in `start`.
    pub select: Option<&'a str>,
    /// [`PickMode::Save`]'s destination; by default the documents folder. Pass where the app last
    /// browsed ([`Picked::folder`]) to follow it, as the stock editors do.
    pub folder: Option<&'a Path>,
    /// [`PickMode::Save`]'s initial name, without its extension.
    pub name: Option<&'a str>,
    /// [`PickMode::Save`]: required, without the dot; added unless the name already ends with it.
    pub extension: Option<&'a str>,
    /// [`PickMode::Open`]: the extensions shown (without the dot, any case); `None` shows every
    /// file. With a filter, a name without an extension is hidden.
    pub filter: Option<&'a [&'a str]>,
    /// The browser's context menu, as the stock editors have it: info, rename, sort, where am I,
    /// select drive and delete. A rename or delete is [`crate::Event::FileChanged`].
    pub manage: bool,
    /// The menu also offers "select encoding", from this list; the choice is
    /// [`Picked::encoding`].
    pub encodings: Option<EncodingList>,
    /// With `encodings`, the current encoding's name, where the cursor starts.
    pub encoding: Option<&'a str>,
}
impl<'a> Pick<'a> {
    fn new(mode: PickMode) -> Self {
        Pick { mode, start: None, select: None, folder: None, name: None, extension: None, filter: None, manage: false, encodings: None, encoding: None }
    }
    /// Open an existing file.
    pub fn open() -> Self { Pick::new(PickMode::Open) }
    /// Choose a folder.
    pub fn folder() -> Self { Pick::new(PickMode::Folder) }
    /// Save a file named `name` (without its extension) with `extension`.
    pub fn save(name: &'a str, extension: &'a str) -> Self { Pick { name: Some(name), extension: Some(extension), ..Pick::new(PickMode::Save) } }
}

/// The shared file manager sort order: how the stock file manager and editors list files
/// (folders always first, by name).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileSort { Name, Size, Date, Type }
impl FileSort {
    fn from_sys(order: c_int) -> FileSort {
        match order { sys::BREAD_SORT_SIZE => FileSort::Size, sys::BREAD_SORT_DATE => FileSort::Date, sys::BREAD_SORT_TYPE => FileSort::Type, _ => FileSort::Name }
    }
    fn to_sys(self) -> c_int {
        match self { FileSort::Name => sys::BREAD_SORT_NAME, FileSort::Size => sys::BREAD_SORT_SIZE, FileSort::Date => sys::BREAD_SORT_DATE, FileSort::Type => sys::BREAD_SORT_TYPE }
    }
}

/// A picker's answer ([`App::picked`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Picked {
    /// The chosen file (a folder for [`PickMode::Folder`]), absolute; `None` when cancelled.
    pub path: Option<PathBuf>,
    /// The folder the browser was left in, also when cancelled, to start the next picker in;
    /// `None` at the storage list.
    pub folder: Option<PathBuf>,
    /// The chosen name, to select next time.
    pub name: String,
    /// The encoding chosen in the menu, else the one the picker was given; `None` without.
    pub encoding: Option<String>,
    /// The file exists: opened, or confirmed for overwriting.
    pub exists: bool,
    /// The user confirmed overwriting it.
    pub overwrite: bool,
    /// It is on a USB stick or SD card.
    pub removable: bool,
    /// Its storage is read-only.
    pub read_only: bool,
    /// The order the picker listed by, if it answered.
    pub sort: Option<FileSort>,
    /// An existing file's size in bytes and when it was modified.
    pub size: Option<u64>,
    pub modified: Option<SystemTime>,
}

/// A file or folder a picker renamed or deleted while it was open ([`App::file_change`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileChange {
    /// Follow an open document to its new path.
    Renamed { from: PathBuf, to: PathBuf },
    /// An open document there has no file any more.
    Deleted { path: PathBuf },
}

/// Whether a file or folder name is acceptable, as the stock editors judge it ([`App::file_name`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameCheck {
    Ok,
    /// Nothing but spaces.
    Empty,
    /// One of the firmware's illegal characters, such as `? * : / \ | < > "`.
    InvalidCharacter,
    /// A reserved name such as "con" or "LPT1.txt", only dots, or no name before the extension.
    Invalid,
}

/// A storage medium ([`App::storage`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Storage {
    /// Its root, without a trailing slash.
    pub path: PathBuf,
    /// A firmware message id such as "Mess_USB" (see [`App::translate`]), or a medium's own
    /// volume label.
    pub label: String,
    pub removable: bool,
    pub read_only: bool,
}

fn path_c(path: &Path) -> Result<CString> {
    CString::new(path.as_os_str().as_bytes()).map_err(|_| Error(format!("path contains a NUL byte: {}", path.display())))
}
fn path_of(text: String) -> Option<PathBuf> { (!text.is_empty()).then(|| PathBuf::from(text)) }
fn opt_ptr(s: &Option<CString>) -> *const c_char { s.as_ref().map_or(std::ptr::null(), |s| s.as_ptr()) }

impl App {
    /// Push the file picker as `screen`. It is answered once with [`crate::Event::Answered`]
    /// (value 1 chosen, 0 cancelled) and popped; read the answer with [`App::picked`] before the
    /// next poll. Until then its own screens report nothing else but renames and deletes, and
    /// [`App::pop`] closes it without an answer. One at a time.
    pub fn pick_file(&mut self, screen: ScreenId, pick: &Pick) -> Result<()> {
        let paths = |p: Option<&Path>| p.map(path_c).transpose();
        let texts = |t: Option<&str>| t.map(cstring).transpose();
        let (start, folder) = (paths(pick.start)?, paths(pick.folder)?);
        let (select, name, extension, encoding) = (texts(pick.select)?, texts(pick.name)?, texts(pick.extension)?, texts(pick.encoding)?);
        let filter = pick.filter.map(|f| f.iter().map(|e| cstring(e)).collect::<Result<Vec<_>>>()).transpose()?;
        let mut filter_ptrs: Option<Vec<*const c_char>> = filter.as_ref().map(|f| f.iter().map(|e| e.as_ptr()).collect());
        if let Some(ptrs) = &mut filter_ptrs { ptrs.push(std::ptr::null()); }
        let mode = match pick.mode { PickMode::Open => sys::BREAD_PICK_OPEN, PickMode::Folder => sys::BREAD_PICK_FOLDER, PickMode::Save => sys::BREAD_PICK_SAVE };
        let flags = (pick.manage as u32 * sys::BREAD_PICK_MANAGE)
            | match pick.encodings { None => 0, Some(EncodingList::Text) => sys::BREAD_PICK_ENCODING, Some(EncodingList::Braille) => sys::BREAD_PICK_ENCODING | sys::BREAD_PICK_BRAILLE };
        let raw = sys::BreadPick {
            size: std::mem::size_of::<sys::BreadPick>(), mode, flags,
            start: opt_ptr(&start), select: opt_ptr(&select), folder: opt_ptr(&folder),
            name: opt_ptr(&name), extension: opt_ptr(&extension),
            filter: filter_ptrs.as_ref().map_or(std::ptr::null(), |p| p.as_ptr()),
            encoding: opt_ptr(&encoding),
        };
        check(unsafe { sys::bread_app_pick_file(self.raw(), screen.0, &raw) }).map(drop)
    }

    /// The answer of the picker `screen`, until the next poll.
    pub fn picked(&self, screen: ScreenId) -> Result<Picked> {
        let text = |what| read_text(|buffer, size| unsafe { sys::bread_app_picked_text(self.raw(), screen.0, what, buffer, size) });
        let path = read_text(|buffer, size| unsafe { sys::bread_app_picked_path(self.raw(), screen.0, buffer, size) })?;
        let mut raw = sys::BreadPicked { size: std::mem::size_of::<sys::BreadPicked>(), ..Default::default() };
        check(unsafe { sys::bread_app_picked(self.raw(), screen.0, &mut raw) })?;
        let path = path_of(path);
        let has = |flag| raw.flags & flag != 0;
        let exists = has(sys::BREAD_PICKED_EXISTS);
        Ok(Picked {
            exists, overwrite: has(sys::BREAD_PICKED_OVERWRITE), removable: has(sys::BREAD_PICKED_REMOVABLE), read_only: has(sys::BREAD_PICKED_READ_ONLY),
            sort: path.is_some().then(|| FileSort::from_sys(raw.sort as c_int)),
            size: (exists && raw.file_size >= 0).then_some(raw.file_size as u64),
            modified: (exists && raw.modified > 0).then(|| SystemTime::UNIX_EPOCH + Duration::from_secs(raw.modified as u64)),
            path,
            folder: path_of(text(sys::BREAD_PICKED_FOLDER)?),
            name: text(sys::BREAD_PICKED_NAME)?,
            encoding: Some(text(sys::BREAD_PICKED_ENCODING)?).filter(|e| !e.is_empty()),
        })
    }

    /// What the picker `screen` renamed or deleted ([`crate::Event::FileChanged`]), until the next
    /// poll.
    pub fn file_change(&self, screen: ScreenId) -> Result<Option<FileChange>> {
        let mut size = 4096;
        loop {
            let (mut from, mut to) = (vec![0u8; size], vec![0u8; size]);
            let kind = check(unsafe { sys::bread_app_file_change(self.raw(), screen.0, from.as_mut_ptr().cast(), size, to.as_mut_ptr().cast(), size) })?;
            let text = |b: &[u8]| b.iter().position(|&c| c == 0).map(|end| PathBuf::from(std::ffi::OsStr::from_bytes(&b[..end])));
            // Like snprintf, but returning the kind: a path that filled its buffer may be cut short.
            let (Some(from), Some(to)) = (text(&from[..size - 1]), text(&to[..size - 1])) else { size *= 4; continue };
            return Ok(match kind {
                sys::BREAD_FILE_RENAMED => Some(FileChange::Renamed { from, to }),
                sys::BREAD_FILE_DELETED => Some(FileChange::Deleted { path: from }),
                _ => None,
            });
        }
    }

    /// Whether `name` (a file or folder name, no `/`) is acceptable, as the stock editors judge it.
    pub fn file_name(&self, name: &str) -> Result<NameCheck> {
        let name = cstring(name)?;
        Ok(match check(unsafe { sys::bread_app_file_name(self.raw(), name.as_ptr()) })? {
            sys::BREAD_NAME_OK => NameCheck::Ok, sys::BREAD_NAME_EMPTY => NameCheck::Empty,
            sys::BREAD_NAME_INVALID_CHARACTER => NameCheck::InvalidCharacter, _ => NameCheck::Invalid,
        })
    }
    /// The shared file manager sort order.
    pub fn file_sort(&self) -> Result<FileSort> { check(unsafe { sys::bread_app_file_sort(self.raw()) }).map(FileSort::from_sys) }
    /// Change the shared sort order for every app that shares it, as the stock "sort" does.
    /// Braille Reader 2.6's editors share it; the NLS eReader's file manager keeps its own.
    pub fn set_file_sort(&mut self, order: FileSort) -> Result<()> {
        check(unsafe { sys::bread_app_set_file_sort(self.raw(), order.to_sys()) }).map(drop)
    }
    /// The storage media now: internal storage, then each USB stick or SD card mounted.
    pub fn storage(&self) -> Result<Vec<Storage>> {
        let mut media = Vec::new();
        loop {
            let (mut path, mut label) = (vec![0u8; 4096], vec![0u8; 256]);
            let mut flags = 0;
            let found = check(unsafe {
                sys::bread_app_storage(self.raw(), media.len(), path.as_mut_ptr().cast(), path.len(), label.as_mut_ptr().cast(), label.len(), &mut flags)
            })?;
            if found == 0 { return Ok(media); }
            let text = |b: &[u8]| String::from_utf8_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]).into_owned();
            media.push(Storage { path: text(&path).into(), label: text(&label),
                removable: flags & sys::BREAD_PICKED_REMOVABLE != 0, read_only: flags & sys::BREAD_PICKED_READ_ONLY != 0 });
        }
    }
    /// `path` as the stock editors show and speak it: "storage/documents/a.txt", a folder with a
    /// trailing slash, a medium's root as its label alone.
    pub fn file_alias(&self, path: &Path) -> Result<String> {
        let path = path_c(path)?;
        read_text(|buffer, size| unsafe { sys::bread_app_file_alias(self.raw(), path.as_ptr(), buffer, size) })
    }
}
