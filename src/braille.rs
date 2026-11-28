//! A line translated as the display shows it, with the positions an editor needs: which cell a
//! character starts, and which characters a cell (a routing key) belongs to.
use crate::app::last_error;
use crate::{App, Error, Result};
use bread_sys as sys;
use std::cell::Cell;
use std::ffi::c_uint;
use std::ptr::NonNull;
use std::rc::Rc;

/// A line of text in braille, with its positions (bread-app-runtime 0.3-6). Text indices count
/// characters (code points), each control character one, from 0 to [`Braille::len`], the end.
///
/// It is fixed: translate again when the text changes, or when [`App::translation_revision`] no
/// longer equals [`Braille::revision`]. Positions not yet known ask the app's translator, so
/// they fail once the app is closed.
pub struct Braille {
    raw: NonNull<sys::BreadBraille>,
    open: Rc<Cell<bool>>,
}

/// Where a cell is in the text ([`Braille::text_of`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextAt {
    /// The first text index whose cell is at least the cell: for a later cell of a group (the
    /// letter after a capital sign), the group after it.
    pub index: usize,
    /// The group of characters that produced the cell, `first..=last`; for the cell past the
    /// last, `index` and the end.
    pub first: usize,
    pub last: usize,
}

impl Braille {
    /// Translate `text` as a frame's text would be shown: with the table the firmware uses for the
    /// display, or computer braille. `cursor` is a text index, clamped to the end; the cells do not
    /// depend on it. Two translator calls, about 2 ms each on the device.
    pub fn new(app: &mut App, text: &str, computer: bool, cursor: usize) -> Result<Braille> {
        let flags: c_uint = if computer { sys::BREAD_BRAILLE_COMPUTER } else { 0 };
        let raw = unsafe { sys::bread_app_braille(app.raw(), text.as_ptr().cast(), text.len(), flags, cursor) };
        Ok(Braille { raw: NonNull::new(raw).ok_or_else(last_error)?, open: app.open.clone() })
    }

    /// The cells (bit 0 dot 1 ... bit 7 dot 8).
    pub fn cells(&self) -> &[u8] {
        let mut count = 0;
        let cells = unsafe { sys::bread_app_braille_cells(self.raw.as_ptr(), &mut count) };
        if cells.is_null() || count == 0 { &[] } else { unsafe { std::slice::from_raw_parts(cells, count) } }
    }
    /// The text's length in characters: the end index.
    pub fn len(&self) -> usize { unsafe { sys::bread_app_braille_length(self.raw.as_ptr()) } }
    pub fn is_empty(&self) -> bool { self.len() == 0 }
    /// The cursor's cell, known without a further call.
    pub fn cursor_cell(&self) -> usize { unsafe { sys::bread_app_braille_cursor_cell(self.raw.as_ptr()) } }
    /// 0 for computer braille, else the table's grade, 1 or 2.
    pub fn grade(&self) -> u8 { unsafe { sys::bread_app_braille_grade(self.raw.as_ptr()) }.clamp(0, 2) as u8 }
    /// The firmware's translation revision when it was translated.
    pub fn revision(&self) -> u32 { unsafe { sys::bread_app_braille_revision(self.raw.as_ptr()) } }
    /// Every position comes from the firmware's translator.
    pub fn exact(&self) -> bool { unsafe { sys::bread_app_braille_exact(self.raw.as_ptr()) != 0 } }

    /// The first cell of text index `index` (0 to [`Braille::len`]; the end is the cell count).
    /// Characters translated together (a contraction, a capital sign and its letter) share their
    /// group's first cell, so it never decreases with `index` but may stay the same.
    pub fn cell_of(&mut self, index: usize) -> Result<usize> {
        self.check_open()?;
        let cell = unsafe { sys::bread_app_braille_cell_of(self.raw.as_ptr(), index) };
        usize::try_from(cell).map_err(|_| last_error())
    }
    /// Where cell `cell` (0 to the cell count) is in the text, such as the cell a routing key
    /// pressed: `pan` plus the key's cell.
    pub fn text_of(&mut self, cell: usize) -> Result<TextAt> {
        self.check_open()?;
        let (mut first, mut last) = (0, 0);
        let index = unsafe { sys::bread_app_braille_text_of(self.raw.as_ptr(), cell, &mut first, &mut last) };
        Ok(TextAt { index: usize::try_from(index).map_err(|_| last_error())?, first, last })
    }

    fn check_open(&self) -> Result<()> {
        if self.open.get() { Ok(()) } else { Err(Error("the app is closed: translate again in an open app".into())) }
    }
}

impl Drop for Braille {
    fn drop(&mut self) { unsafe { sys::bread_app_braille_free(self.raw.as_ptr()) } }
}
