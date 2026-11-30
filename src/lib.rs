//! Safe Rust for the Bread SDK: apps on HumanWare braille readers (NLS eReader 3.1, Braille Reader
//! 2.6) through Cellshock's `libbread-app.so`.
//!
//! [`App`] owns the app: its screens (the firmware's own lists, widgets and dialogs, or surfaces
//! the app draws), speech, and its input. [`Loop`] runs it, with timers and file descriptors
//! alongside. Screens are named by [`ScreenId`]; screen 0, [`ROOT`], is the app's root.
//!
//! The app must stay on the thread that opened it, which the types enforce: [`App`] is neither
//! `Send` nor `Sync`.

mod app;
mod braille;
mod device;
mod doc;
mod event_loop;
mod files;
mod types;

pub use app::{App, Options, Presented};
pub use braille::{Braille, TextAt};
pub use device::{Device, Encoding};
pub use doc::{Bookmark, DocCommand, DocFlags, DocState, PagePosition};
pub use event_loop::{Flow, Loop, TimerId, Token, Wake};
pub use files::{EncodingList, FileChange, FileSort, NameCheck, Pick, PickMode, Picked, Storage};
pub use types::{Command, Event, Frame, Input, Row, State, SurfaceFlags, System, SystemKind, Text, TextFlags, WaitFlags};
/// The raw bindings, for anything this crate does not wrap yet.
pub use bread_sys as sys;

/// A screen of the app, named by the app. Screen 0 is the root.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ScreenId(pub u32);
/// The root screen: a widget list (an app opened with [`Options::widgets`]) or a surface.
pub const ROOT: ScreenId = ScreenId(0);

/// What went wrong, in the runtime's words where it said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(pub String);
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(&self.0) }
}
impl std::error::Error for Error {}
pub type Result<T> = std::result::Result<T, Error>;

/// The firmware's message ids: shown and spoken in the device's language wherever a [`Text`] is
/// accepted (see `bread-sys` for the full list, as `BREAD_TEXT_*`).
pub mod text {
    use std::ffi::CStr;
    pub const OK: &CStr = bread_sys::BREAD_TEXT_OK;
    pub const CANCEL: &CStr = bread_sys::BREAD_TEXT_CANCEL;
    pub const YES: &CStr = bread_sys::BREAD_TEXT_YES;
    pub const NO: &CStr = bread_sys::BREAD_TEXT_NO;
    pub const CLOSE: &CStr = bread_sys::BREAD_TEXT_CLOSE;
    pub const SAVE: &CStr = bread_sys::BREAD_TEXT_SAVE;
    pub const DELETE: &CStr = bread_sys::BREAD_TEXT_DELETE;
    pub const ON: &CStr = bread_sys::BREAD_TEXT_ON;
    pub const OFF: &CStr = bread_sys::BREAD_TEXT_OFF;
    pub const PLEASE_WAIT: &CStr = bread_sys::BREAD_TEXT_PLEASE_WAIT;
    pub const COMPLETED: &CStr = bread_sys::BREAD_TEXT_COMPLETED;
    pub const FAILED: &CStr = bread_sys::BREAD_TEXT_FAILED;
    pub const SAVED: &CStr = bread_sys::BREAD_TEXT_SAVED;
}
