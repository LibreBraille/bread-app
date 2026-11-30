//! Typed forms of what the SDK passes as integers and C strings.
use crate::{Error, Result, ScreenId};
use bread_sys as sys;
use std::borrow::Cow;
use std::ffi::{CStr, CString};

/// A label or message: plain text, or one of the firmware's message ids (see [`crate::text`]),
/// which the firmware shows and speaks in the device's language.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Text<'a> { Str(&'a str), Id(&'a CStr) }
impl<'a> From<&'a str> for Text<'a> { fn from(s: &'a str) -> Self { Text::Str(s) } }
impl<'a> From<&'a String> for Text<'a> { fn from(s: &'a String) -> Self { Text::Str(s) } }
impl<'a> From<&'a CStr> for Text<'a> { fn from(s: &'a CStr) -> Self { Text::Id(s) } }
impl<'a> Text<'a> {
    pub(crate) fn c(self) -> Result<Cow<'a, CStr>> {
        match self {
            Text::Id(id) => Ok(Cow::Borrowed(id)),
            Text::Str(s) => CString::new(s).map(Cow::Owned)
                .map_err(|_| Error(format!("text contains a NUL byte: {s:?}"))),
        }
    }
}

/// A list row: the id the app gets back when it is activated, and its label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row<'a> { pub id: u32, pub label: Text<'a> }
impl<'a> Row<'a> {
    pub fn new(id: u32, label: impl Into<Text<'a>>) -> Self { Row { id, label: label.into() } }
}

/// How a surface takes keys (see [`crate::App::push_surface`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SurfaceFlags {
    /// Exit is the app's [`Command::Back`] instead of closing the screen.
    pub can_back: bool,
    /// Any key but panning is [`Command::Dismiss`].
    pub dismiss_any: bool,
    /// Keys with no meaning here arrive as [`Input::Raw`] instead of going to the firmware.
    pub raw_terminal: bool,
    /// Editing keys (Backspace, Delete, Tab, Enter, Space) are commands and text.
    pub editing: bool,
    /// Typed cells arrive untranslated, as [`Input::Text`] in the braille block (U+2800 plus the
    /// dots), for [`crate::App::backtranslate_cells`] to translate together (bread-app-runtime 0.3-5).
    pub raw_cells: bool,
    /// With `editing`, the firmware's editing keys arrive as [`Input::Raw`], to name with
    /// [`crate::App::input_command`] (bread-app-runtime 0.3-5).
    pub edit_keys: bool,
    /// More than 128 unread keys are dropped with an [`Input::State`] instead of failing every
    /// later poll (bread-app-runtime 0.3-5).
    pub recover_overflow: bool,
}
impl SurfaceFlags {
    pub(crate) fn bits(self) -> u32 {
        (self.can_back as u32 * sys::BRT_CAN_BACK) | (self.dismiss_any as u32 * sys::BRT_DISMISS_ANY)
            | (self.raw_terminal as u32 * sys::BRT_RAW_TERMINAL) | (self.editing as u32 * sys::BRT_EDITING)
            | (self.raw_cells as u32 * sys::BRT_RAW_CELLS) | (self.edit_keys as u32 * sys::BRT_EDIT_KEYS)
            | (self.recover_overflow as u32 * sys::BRT_RECOVER_OVERFLOW)
    }
}

/// What a system dialog is ([`crate::App::system`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemKind {
    /// A message that takes the user's keys until they dismiss it (unlike a toast); no answer.
    Message,
    /// A question with two answers: the first answers 1, the second 0.
    Question,
}
/// A system dialog from the firmware's notification centre: shown over whatever is current,
/// this app's screens or another app's, so also while the app is in the background.
#[derive(Clone, Copy, Debug)]
pub struct System<'a> {
    pub kind: SystemKind,
    pub text: Text<'a>,
    /// A question's two answers, in place of the firmware's own.
    pub answers: Option<(Text<'a>, Text<'a>)>,
    /// A question's extra message: a row named by the first that opens the second.
    pub details: Option<(Text<'a>, Text<'a>)>,
    /// A firmware sound (FeedbackType; 0 none).
    pub feedback: i32,
    /// The centre's priority: 1 (as the firmware's apps pass) goes ahead of notifications
    /// waiting there at 0, toasts among them; 0 waits its turn. The runtime refuses the centre's
    /// 2, its fatal level.
    pub priority: i32,
    /// Drop this app's dialogs and toasts still queued at the centre.
    pub flush: bool,
    /// Keep it in the centre's log.
    pub log: bool,
    /// A question's "forced".
    pub forced: bool,
}
impl<'a> System<'a> {
    pub fn new(kind: SystemKind, text: impl Into<Text<'a>>) -> Self {
        System { kind, text: text.into(), answers: None, details: None, feedback: 0, priority: 1, flush: false, log: false, forced: false }
    }
}

/// What a wait screen shows besides its message.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WaitFlags { pub percent: bool, pub step: bool }
impl WaitFlags {
    pub(crate) fn bits(self) -> u32 {
        (self.percent as u32 * sys::BRT_WAIT_PERCENT) | (self.step as u32 * sys::BRT_WAIT_STEP)
    }
}

/// How a text field takes its text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextFlags {
    /// No speech echo of typing or the value (braille still shows it).
    pub silent: bool,
    /// The firmware refuses to commit anything but digits.
    pub numeric: bool,
    pub computer_braille: bool,
    pub uncontracted: bool,
    pub contracted: bool,
}
impl TextFlags {
    pub(crate) fn bits(self) -> u32 {
        (self.silent as u32 * sys::BRT_TEXT_SILENT) | (self.numeric as u32 * sys::BRT_TEXT_NUMERIC)
            | (self.computer_braille as u32 * sys::BRT_TEXT_COMPUTER_BRAILLE)
            | (self.uncontracted as u32 * sys::BRT_TEXT_UNCONTRACTED)
            | (self.contracted as u32 * sys::BRT_TEXT_CONTRACTED)
    }
}

/// Something that happened on one of the app's widget screens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// An action row, a toggle flip, a text-field commit or a choice change: its id.
    Activated { screen: ScreenId, id: u32 },
    /// Exit on the root, or on a screen pushed with manual back: the app decides.
    Back { screen: ScreenId },
    /// Closed (and popped): by the user, or a message's timeout.
    Closed { screen: ScreenId, timed_out: bool },
    /// Answered (and popped): a question's answer as `value` 1 or 0; a choice's row id and index.
    Answered { screen: ScreenId, id: u32, value: i32 },
    /// The row now focused on the display: its id, and its index.
    Focused { screen: ScreenId, id: u32, index: Option<usize> },
    /// The context-menu key, on the focused row (index `None` on an empty screen); in a document
    /// ([`crate::App::doc`]), id 0 with the cursor as `index`.
    Menu { screen: ScreenId, id: u32, index: Option<usize> },
    /// A key the screen takes ([`crate::App::keys`]): the focused row's id (0 when none) and the
    /// key's code as the firmware gives it.
    Key { screen: ScreenId, id: u32, code: u32 },
    /// A system question's answer ([`crate::App::system`]): 1 (the first answer), 0 (the second,
    /// or closed), -1 (the centre refused it).
    System { id: u32, answer: i32 },
    /// A document's unsaved state changed ([`crate::App::doc`]).
    Changed { screen: ScreenId, changed: bool },
    /// A document's cursor after a key moved it, in code points; only the latest is kept.
    Cursor { screen: ScreenId, position: usize },
    /// A file picker renamed or deleted a file or folder: read it with
    /// [`crate::App::file_change`] before the next poll.
    FileChanged { screen: ScreenId },
}
impl Event {
    pub(crate) fn from_sys(e: &sys::BreadEvent) -> Option<Event> {
        let screen = ScreenId(e.screen);
        let index = usize::try_from(e.value).ok();
        Some(match e.kind {
            sys::BREAD_EVENT_ACTIVATED => Event::Activated { screen, id: e.row },
            sys::BREAD_EVENT_BACK => Event::Back { screen },
            sys::BREAD_EVENT_CLOSED => Event::Closed { screen, timed_out: e.value == 1 },
            sys::BREAD_EVENT_ANSWERED => Event::Answered { screen, id: e.row, value: e.value },
            sys::BREAD_EVENT_FOCUSED => Event::Focused { screen, id: e.row, index },
            sys::BREAD_EVENT_MENU => Event::Menu { screen, id: e.row, index },
            sys::BREAD_EVENT_KEY => Event::Key { screen, id: e.row, code: e.value as u32 },
            sys::BREAD_EVENT_SYSTEM => Event::System { id: e.row, answer: e.value },
            sys::BREAD_EVENT_CHANGED => Event::Changed { screen, changed: e.value != 0 },
            sys::BREAD_EVENT_CURSOR => Event::Cursor { screen, position: e.value.max(0) as usize },
            sys::BREAD_EVENT_FILE => Event::FileChanged { screen },
            _ => return None,
        })
    }
}

/// A key the firmware resolved to a command, on a surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command { Previous, Next, First, Last, Select, Back, PanLeft, PanRight, Dismiss, Backspace, Delete, Tab }

/// A surface's input (see [`crate::App::poll`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Command(Command),
    /// A typed character, back-translated from braille with the user's table.
    Text(char),
    /// A routing key: the zero-based cell. Check it against what the frame showed.
    Route(usize),
    /// A key with no meaning here (surfaces with `raw_terminal`): the firmware's key metadata.
    Raw { key_type: u8, state: u8, aux: u8, source: u8, value: u32 },
    /// Focus or the current screen changed: draw the top screen again if it is a surface.
    State,
}
impl Input {
    pub(crate) fn from_sys(i: &sys::BrtInput) -> Option<Input> {
        Some(match i.kind {
            sys::BRT_INPUT_STATE => Input::State,
            sys::BRT_INPUT_ROUTE => Input::Route(i.value as usize),
            sys::BRT_INPUT_TEXT => Input::Text(char::from_u32(i.value)?),
            sys::BRT_INPUT_RAW => Input::Raw { key_type: i.type_, state: i.state, aux: i.aux, source: i.source, value: i.value },
            sys::BRT_INPUT_COMMAND => Input::Command(match i.command {
                sys::BRT_COMMAND_PREVIOUS => Command::Previous, sys::BRT_COMMAND_NEXT => Command::Next,
                sys::BRT_COMMAND_FIRST => Command::First, sys::BRT_COMMAND_LAST => Command::Last,
                sys::BRT_COMMAND_SELECT => Command::Select, sys::BRT_COMMAND_BACK => Command::Back,
                sys::BRT_COMMAND_PAN_LEFT => Command::PanLeft, sys::BRT_COMMAND_PAN_RIGHT => Command::PanRight,
                sys::BRT_COMMAND_DISMISS => Command::Dismiss, sys::BRT_COMMAND_BACKSPACE => Command::Backspace,
                sys::BRT_COMMAND_DELETE => Command::Delete, sys::BRT_COMMAND_TAB => Command::Tab,
                _ => return None,
            }),
            _ => return None,
        })
    }
}

/// The app's focus, as the runtime sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct State {
    /// The app is in the foreground.
    pub focused: bool,
    /// The root screen is current.
    pub root_current: bool,
    /// A surface (the app's own drawing) is current.
    pub surface_current: bool,
    /// The current screen, when it is one of the app's.
    pub current: Option<ScreenId>,
}
impl State {
    pub(crate) fn from_sys(s: &sys::BrtState) -> State {
        State { focused: s.focused != 0, root_current: s.root_current != 0, surface_current: s.surface_current != 0,
            current: (s.current != sys::BRT_NO_PARENT).then_some(ScreenId(s.current)) }
    }
}

/// One line of a surface (see [`crate::App::present`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Frame<'a> {
    /// Translated with the user's braille settings (`computer`: computer braille). Empty: the
    /// frame is its `dots` alone.
    pub text: &'a str,
    /// Spoken when it changes or `context` does; `None` speaks `text`, `Some("")` nothing.
    pub speech: Option<&'a str>,
    pub computer: bool,
    /// Translated cells to skip, for panning.
    pub pan: usize,
    pub context: u32,
    /// A cell marked with dots 7 and 8.
    pub cursor: Option<usize>,
    /// One byte per display cell (the full width): dots added after translation and panning
    /// (bit 0 dot 1 ... bit 7 dot 8).
    pub dots: Option<&'a [u8]>,
}
impl<'a> Frame<'a> {
    pub fn text(text: &'a str) -> Self { Frame { text, ..Frame::default() } }
    /// The checked C frame; the strings it points to live in `owned`.
    pub(crate) fn to_sys(self, width: usize, owned: &mut (CString, Option<CString>)) -> Result<sys::BreadAppFrame> {
        if let Some(dots) = self.dots {
            if dots.len() != width { return Err(Error(format!("dots has {} cells; the display has {width}", dots.len()))); }
        }
        let nul = |s: &str| CString::new(s).map_err(|_| Error(format!("frame text contains a NUL byte: {s:?}")));
        *owned = (nul(self.text)?, self.speech.map(nul).transpose()?);
        Ok(sys::BreadAppFrame {
            text: owned.0.as_ptr(), speech_text: owned.1.as_ref().map_or(std::ptr::null(), |s| s.as_ptr()),
            computer: self.computer as _, pan: self.pan, context: self.context as _,
            cursor: self.cursor.unwrap_or(0), cursor_visible: self.cursor.is_some() as _,
            dots: self.dots.map_or(std::ptr::null(), |d| d.as_ptr()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_keeps_message_ids_and_rejects_nul() {
        assert_eq!(Text::from(crate::text::CLOSE).c().unwrap().as_ref(), c"Mess_Close");
        assert_eq!(Text::from("hello").c().unwrap().as_ref(), c"hello");
        assert!(Text::from("a\0b").c().is_err());
    }

    #[test]
    fn events_and_inputs_convert() {
        let e = sys::BreadEvent { kind: sys::BREAD_EVENT_FOCUSED, screen: 5, row: 7, value: -1 };
        assert_eq!(Event::from_sys(&e), Some(Event::Focused { screen: ScreenId(5), id: 7, index: None }));
        let e = sys::BreadEvent { kind: sys::BREAD_EVENT_CLOSED, screen: 8, row: 0, value: 1 };
        assert_eq!(Event::from_sys(&e), Some(Event::Closed { screen: ScreenId(8), timed_out: true }));
        let e = sys::BreadEvent { kind: sys::BREAD_EVENT_CURSOR, screen: 3, row: 0, value: 42 };
        assert_eq!(Event::from_sys(&e), Some(Event::Cursor { screen: ScreenId(3), position: 42 }));
        let e = sys::BreadEvent { kind: sys::BREAD_EVENT_FILE, screen: 4, row: sys::BREAD_FILE_DELETED as u32, value: 0 };
        assert_eq!(Event::from_sys(&e), Some(Event::FileChanged { screen: ScreenId(4) }));
        let mut i = sys::BrtInput { kind: sys::BRT_INPUT_COMMAND, command: sys::BRT_COMMAND_BACK, ..Default::default() };
        assert_eq!(Input::from_sys(&i), Some(Input::Command(Command::Back)));
        i = sys::BrtInput { kind: sys::BRT_INPUT_TEXT, value: 'k' as u32, ..Default::default() };
        assert_eq!(Input::from_sys(&i), Some(Input::Text('k')));
        i = sys::BrtInput { kind: sys::BRT_INPUT_TEXT, value: 0xD800, ..Default::default() };
        assert_eq!(Input::from_sys(&i), None, "a surrogate is not a character");
    }

    #[test]
    fn frames_check_the_overlay_width() {
        let dots = [0u8; 20];
        let mut owned = Default::default();
        let f = Frame { text: "hi", cursor: Some(1), dots: Some(&dots), ..Frame::default() };
        let c = f.to_sys(20, &mut owned).unwrap();
        assert_eq!((c.cursor, c.cursor_visible), (1, 1));
        assert!(Frame { dots: Some(&dots[..19]), ..f }.to_sys(20, &mut Default::default()).is_err());
        assert!(Frame::text("bad\0").to_sys(20, &mut Default::default()).is_err());
    }

    #[test]
    fn flags_map_to_the_sdk_bits() {
        assert_eq!(SurfaceFlags { can_back: true, editing: true, ..Default::default() }.bits(), sys::BRT_CAN_BACK | sys::BRT_EDITING);
        assert_eq!(SurfaceFlags { raw_cells: true, edit_keys: true, recover_overflow: true, ..Default::default() }.bits(),
                   sys::BRT_RAW_CELLS | sys::BRT_EDIT_KEYS | sys::BRT_RECOVER_OVERFLOW);
        assert_eq!(WaitFlags { percent: true, step: false }.bits(), sys::BRT_WAIT_PERCENT);
        assert_eq!(TextFlags { numeric: true, ..Default::default() }.bits(), sys::BRT_TEXT_NUMERIC);
    }
}
