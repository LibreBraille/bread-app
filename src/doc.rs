//! The firmware's document editor, the stock text and braille editors' own (bread-app-runtime 0.4-1).
//!
//! [`App::doc`] pushes it full screen. The user edits with the firmware's keys: moves, selection,
//! typing, find and replace, copy, cut and paste, routing keys, panning. Exit is always
//! [`crate::Event::Back`] and the document stays until the app pops it, so it can ask to save
//! first; the context-menu key is [`crate::Event::Menu`] with the cursor as `index`. Unsaved
//! changes are [`crate::Event::Changed`], cursor moves [`crate::Event::Cursor`]. The app loads and
//! saves files itself. Positions count code points.
//!
//! Every document call is synchronous, and fails with "document busy" while the firmware is
//! still handling a key after 250 ms, or for a document pushed in the same turn until it is
//! built: retry after the next poll. Text calls take about 1 s per MB, so push a wait screen first
//! for a large file. NLS eReader 3.0.1 has no document.
use crate::app::{check, last_error};
use crate::{App, Error, Result, ScreenId};
use bread_sys as sys;
use std::ffi::c_int;
use std::ops::Range;

/// How a document edits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DocFlags {
    /// The user cannot change the text (the app still can).
    pub read_only: bool,
    /// Six-dot braille, as the braille editor edits: the text is cells U+2800..U+283F and line
    /// breaks, shown untranslated. Refuse dots 7 and 8 with [`App::doc_filter`]; six-key entry on
    /// QWERTY models is [`App::perkins`].
    pub braille: bool,
    /// Computer braille instead of the user's grade.
    pub computer: bool,
    /// The firmware's delete confirmation (the stock "require confirmation").
    pub confirm_delete: bool,
    /// The stock begin and end of text brackets.
    pub brackets: bool,
}
impl DocFlags {
    fn bits(self) -> u32 {
        (self.read_only as u32 * sys::BREAD_DOC_READ_ONLY) | (self.braille as u32 * sys::BREAD_DOC_BRAILLE)
            | (self.computer as u32 * sys::BREAD_DOC_COMPUTER) | (self.confirm_delete as u32 * sys::BREAD_DOC_CONFIRM_DELETE)
            | (self.brackets as u32 * sys::BREAD_DOC_BRACKETS)
    }
}

/// A document's state ([`App::doc_state`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocState {
    /// The text's length in code points.
    pub length: usize,
    pub cursor: usize,
    /// The selection; empty (at the cursor) when there is none.
    pub selection: Range<usize>,
    /// What the display shows.
    pub display: Range<usize>,
    /// The firmware's unsaved flag.
    pub changed: bool,
    pub read_only: bool,
    /// The text last set had Windows line endings (the document keeps `\n`): save it with them.
    pub crlf: bool,
}

/// A firmware editing command, as the stock menus run them ([`App::doc_command`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocCommand {
    /// The firmware's find dialog, over the document, which must be showing.
    Find, FindNext, FindPrevious,
    /// The firmware's replace dialog, as `Find`.
    Replace,
    Copy, Cut, Paste, SelectAll,
    /// Start or end a selection at the cursor.
    Mark,
    CancelSelection, InsertDate, InsertTime,
}
impl DocCommand {
    fn code(self) -> c_int {
        match self {
            DocCommand::Find => sys::BREAD_DOC_FIND, DocCommand::FindNext => sys::BREAD_DOC_FIND_NEXT,
            DocCommand::FindPrevious => sys::BREAD_DOC_FIND_PREVIOUS, DocCommand::Replace => sys::BREAD_DOC_REPLACE,
            DocCommand::Copy => sys::BREAD_DOC_COPY, DocCommand::Cut => sys::BREAD_DOC_CUT, DocCommand::Paste => sys::BREAD_DOC_PASTE,
            DocCommand::SelectAll => sys::BREAD_DOC_SELECT_ALL, DocCommand::Mark => sys::BREAD_DOC_MARK,
            DocCommand::CancelSelection => sys::BREAD_DOC_CANCEL_SELECTION,
            DocCommand::InsertDate => sys::BREAD_DOC_INSERT_DATE, DocCommand::InsertTime => sys::BREAD_DOC_INSERT_TIME,
        }
    }
}

/// A firmware bookmark: numbered 1 to 98, at a position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bookmark { pub number: u32, pub position: usize }

/// Where the cursor is on the BRF page ([`App::doc_position`]), each from 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PagePosition { pub page: u32, pub line: u32, pub column: u32 }

fn number(n: u32) -> Result<c_int> { c_int::try_from(n).map_err(|_| Error(format!("no bookmark {n}"))) }

impl App {
    /// Push the firmware's document editor as `screen`, empty; fill it with [`App::doc_set_text`].
    pub fn doc(&mut self, screen: ScreenId, flags: DocFlags) -> Result<()> {
        check(unsafe { sys::bread_app_doc(self.raw(), screen.0, flags.bits()) }).map(drop)
    }
    /// Replace the whole text, the cursor at `cursor` and the display from `display` (`None`: the
    /// cursor's line). It clears the changed state.
    pub fn doc_set_text(&mut self, screen: ScreenId, text: &str, cursor: usize, display: Option<usize>) -> Result<()> {
        check(unsafe { sys::bread_app_doc_set_text(self.raw(), screen.0, text.as_ptr().cast(), text.len(), cursor, display.unwrap_or(usize::MAX)) }).map(drop)
    }
    /// The whole text.
    pub fn doc_text(&self, screen: ScreenId) -> Result<String> {
        let mut size = 0;
        let text = unsafe { sys::bread_app_doc_text(self.raw(), screen.0, &mut size) };
        if text.is_null() { return Err(last_error()); }
        let owned = String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(text.cast::<u8>(), size) }).into_owned();
        unsafe { libc::free(text.cast()) };
        Ok(owned)
    }
    pub fn doc_state(&self, screen: ScreenId) -> Result<DocState> {
        let mut s = sys::BreadDocState { size: std::mem::size_of::<sys::BreadDocState>(), ..Default::default() };
        check(unsafe { sys::bread_app_doc_state(self.raw(), screen.0, &mut s) })?;
        Ok(DocState { length: s.length, cursor: s.cursor, selection: s.selection_start..s.selection_end,
            display: s.display_start..s.display_end, changed: s.changed != 0, read_only: s.read_only != 0, crlf: s.crlf != 0 })
    }
    /// Move the cursor (dropping the selection) and the display; `None` keeps either.
    pub fn doc_set_cursor(&mut self, screen: ScreenId, cursor: Option<usize>, display: Option<usize>) -> Result<()> {
        check(unsafe { sys::bread_app_doc_set_cursor(self.raw(), screen.0, cursor.unwrap_or(usize::MAX), display.unwrap_or(usize::MAX)) }).map(drop)
    }
    /// Select `range` (empty: none, the cursor at it); the cursor goes to its end.
    pub fn doc_select(&mut self, screen: ScreenId, range: Range<usize>) -> Result<()> {
        check(unsafe { sys::bread_app_doc_select(self.raw(), screen.0, range.start, range.end) }).map(drop)
    }
    /// Replace the selection, or insert at the cursor, also in a read-only document; it sets the
    /// changed state.
    pub fn doc_replace(&mut self, screen: ScreenId, text: &str) -> Result<()> {
        check(unsafe { sys::bread_app_doc_replace(self.raw(), screen.0, text.as_ptr().cast(), text.len()) }).map(drop)
    }
    /// Set or clear the changed state, as after a save.
    pub fn doc_set_changed(&mut self, screen: ScreenId, changed: bool) -> Result<()> {
        check(unsafe { sys::bread_app_doc_set_changed(self.raw(), screen.0, changed as c_int) }).map(drop)
    }
    /// Change all the document's flags.
    pub fn doc_set_flags(&mut self, screen: ScreenId, flags: DocFlags) -> Result<()> {
        let all = DocFlags { read_only: true, braille: true, computer: true, confirm_delete: true, brackets: true }.bits();
        check(unsafe { sys::bread_app_doc_set_flags(self.raw(), screen.0, flags.bits(), all) }).map(drop)
    }
    pub fn doc_command(&mut self, screen: ScreenId, command: DocCommand) -> Result<()> {
        check(unsafe { sys::bread_app_doc_command(self.raw(), screen.0, command.code()) }).map(drop)
    }
    /// The BRF page layout: `cells` 10 to 42 per line and `lines` 4 to 30 per page, or `None`.
    pub fn doc_brf(&mut self, screen: ScreenId, layout: Option<(u32, u32)>) -> Result<()> {
        let (cells, lines) = layout.unwrap_or((0, 0));
        let fit = |n: u32| c_int::try_from(n).unwrap_or(c_int::MAX);
        check(unsafe { sys::bread_app_doc_brf(self.raw(), screen.0, fit(cells), fit(lines)) }).map(drop)
    }
    /// Show the text paginated as it will be saved (read it then for a BRF save), or not.
    pub fn doc_paginate(&mut self, screen: ScreenId, paginate: bool) -> Result<()> {
        check(unsafe { sys::bread_app_doc_paginate(self.raw(), screen.0, paginate as c_int) }).map(drop)
    }
    /// Where the cursor is on the BRF page, as the firmware's "where am I" says: only in a
    /// braille document with a page layout.
    pub fn doc_position(&self, screen: ScreenId) -> Result<PagePosition> {
        let (mut page, mut line, mut column) = (0, 0, 0);
        check(unsafe { sys::bread_app_doc_position(self.raw(), screen.0, &mut page, &mut line, &mut column) })?;
        Ok(PagePosition { page: page as u32, line: line as u32, column: column as u32 })
    }
    /// Typed cells with any of `dots` (bit n-1 for dot n: 0xC0 is dots 7 and 8) are not typed but
    /// arrive as [`crate::Event::Key`] with the cell (U+2800 plus its dots) as code: refuse them,
    /// or type them with [`App::doc_replace`].
    pub fn doc_filter(&mut self, screen: ScreenId, dots: u8) -> Result<()> {
        check(unsafe { sys::bread_app_doc_filter(self.raw(), screen.0, dots as u32) }).map(drop)
    }
    /// Insert a bookmark: `number` (`None`: the lowest free) at `position` (`None`: the start of
    /// the word at the cursor, as the stock editors put it). Its number.
    pub fn doc_bookmark(&mut self, screen: ScreenId, number: Option<u32>, position: Option<usize>) -> Result<u32> {
        let number = number.map(self::number).transpose()?.unwrap_or(0);
        check(unsafe { sys::bread_app_doc_bookmark(self.raw(), screen.0, number, position.unwrap_or(usize::MAX)) }).map(|n| n as u32)
    }
    /// Put the cursor at a bookmark.
    pub fn doc_bookmark_go(&mut self, screen: ScreenId, number: u32) -> Result<()> {
        check(unsafe { sys::bread_app_doc_bookmark_go(self.raw(), screen.0, self::number(number)?) }).map(drop)
    }
    pub fn doc_bookmark_remove(&mut self, screen: ScreenId, number: u32) -> Result<()> {
        check(unsafe { sys::bread_app_doc_bookmark_remove(self.raw(), screen.0, self::number(number)?) }).map(drop)
    }
    /// The bookmarks, in the firmware's order. The firmware keeps one list for the app, which its
    /// documents share, and none for a file: save them with the file to restore them with
    /// [`App::doc_set_bookmarks`].
    pub fn doc_bookmarks(&self, screen: ScreenId) -> Result<Vec<Bookmark>> {
        let mut list = vec![sys::BreadBookmark::default(); 98];
        let count = check(unsafe { sys::bread_app_doc_bookmarks(self.raw(), screen.0, list.as_mut_ptr(), list.len()) })? as usize;
        list.truncate(count.min(list.len()));
        Ok(list.iter().map(|b| Bookmark { number: b.number as u32, position: b.position }).collect())
    }
    /// Replace every bookmark (numbers and positions unique, positions within the text).
    pub fn doc_set_bookmarks(&mut self, screen: ScreenId, bookmarks: &[Bookmark]) -> Result<()> {
        let list = bookmarks.iter().map(|b| Ok(sys::BreadBookmark { number: number(b.number)?, position: b.position })).collect::<Result<Vec<_>>>()?;
        check(unsafe { sys::bread_app_doc_set_bookmarks(self.raw(), screen.0, list.as_ptr(), list.len()) }).map(drop)
    }
    /// The firmware's six-key (Perkins) entry on a QWERTY keyboard, on or off, as the stock
    /// braille editor switches it. It applies to the whole device: turn it off when the app loses
    /// focus. Closing the app turns it off (bread-app-runtime 0.4-1).
    pub fn perkins(&mut self, on: bool) -> Result<()> {
        check(unsafe { sys::bread_app_perkins(self.raw(), on as c_int) }).map(drop)
    }
}
