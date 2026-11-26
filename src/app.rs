//! The app: one per process, on the thread that opened it.
use crate::types::{Event, Frame, Input, Row, State, SurfaceFlags, System, SystemKind, Text, TextFlags, WaitFlags};
use crate::{Error, Result, ScreenId};
use bread_sys as sys;
use std::ffi::{c_char, c_int, CStr, CString};
use std::marker::PhantomData;
use std::ptr::NonNull;
use std::time::Duration;

/// How the app presents itself to the firmware.
#[derive(Clone, Debug)]
pub struct Options {
    /// The app's name, as the firmware's menu entry has it.
    pub name: String,
    /// The D-Bus name the app owns (its package's install script allows it).
    pub service: String,
    /// The menu activity. 0, as [`Options::new`] sets it, is the number the firmware's menu and
    /// bread-menu's launcher pass in `BREAD_ACTIVITY` (bread-app-runtime 0.3-4 and later), which
    /// bread-menu allocates for a registry entry without `id`.
    pub activity: i32,
    /// Braille cells; `None` reads the display's.
    pub width: Option<usize>,
    /// The root screen is a native widget list ([`crate::ROOT`]) rather than a surface.
    pub widgets: bool,
}

impl Options {
    /// An app with this name and D-Bus name (`com.humanware.app.` and its registry entry's
    /// `service`), on the activity it was started for, the display's width and a surface root.
    pub fn new(name: impl Into<String>, service: impl Into<String>) -> Options {
        Options { name: name.into(), service: service.into(), activity: 0, width: None, widgets: false }
    }

    /// [`Options::new`] with the D-Bus name and name in `BREAD_SERVICE` and `BREAD_APP_NAME`, as
    /// the launcher of a package from `cargo bread package` sets them. `None` without
    /// `BREAD_SERVICE`: the app was started some other way. The name defaults to the service's
    /// last element.
    pub fn from_env() -> Option<Options> {
        let var = |name| std::env::var(name).ok().filter(|v: &String| !v.is_empty());
        let service = var("BREAD_SERVICE")?;
        let name = var("BREAD_APP_NAME").unwrap_or_else(|| service.rsplit('.').next().unwrap_or(&service).to_string());
        Some(Options::new(name, service))
    }
}

/// What [`App::present`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Presented {
    /// The frame is on the display. When false, the top screen is not a surface or the app is
    /// not in the foreground: draw again after the next [`Input::State`].
    pub shown: bool,
    /// Translated cells in the whole text (for panning).
    pub extent: usize,
    /// Text cells visible in this frame (a routing key beyond them is on blank cells).
    pub occupied: usize,
}

/// An open app. Dropping it closes it (see [`App::close`]).
pub struct App {
    raw: NonNull<sys::BreadApp>,
    width: usize,
    _thread_bound: PhantomData<*mut ()>,
}

fn last_error() -> Error {
    let message = unsafe { CStr::from_ptr(sys::bread_app_error()) }.to_string_lossy().into_owned();
    Error(if message.is_empty() { "the Bread runtime failed".into() } else { message })
}
fn check(result: c_int) -> Result<c_int> { if result < 0 { Err(last_error()) } else { Ok(result) } }

type MoveRow = unsafe extern "C" fn(*mut sys::BreadApp, u32, usize, usize) -> c_int;

/// `bread_app_move_row`, from runtime 0.3-5, looked up when first needed: linking it would stop
/// the app loading on an older runtime.
fn move_row_fn() -> Option<MoveRow> {
    static FN: std::sync::OnceLock<Option<MoveRow>> = std::sync::OnceLock::new();
    *FN.get_or_init(|| {
        let p = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"bread_app_move_row".as_ptr()) };
        (!p.is_null()).then(|| unsafe { std::mem::transmute::<*mut libc::c_void, MoveRow>(p) })
    })
}
fn cstring(s: &str) -> Result<CString> { CString::new(s).map_err(|_| Error(format!("text contains a NUL byte: {s:?}"))) }

/// Text the runtime fills in like `snprintf` (it returns the full length): retried at that length.
fn read_text(mut fill: impl FnMut(*mut c_char, usize) -> c_int) -> Result<String> {
    let mut buffer = vec![0u8; 256];
    loop {
        let length = check(fill(buffer.as_mut_ptr().cast(), buffer.len()))? as usize;
        if length < buffer.len() {
            buffer.truncate(length);
            return Ok(String::from_utf8_lossy(&buffer).into_owned());
        }
        buffer = vec![0u8; length + 1];
    }
}

impl App {
    /// The SDK ABI of the loaded runtime; this crate needs [`sys::BREAD_APP_ABI_VERSION`].
    pub fn sdk_abi() -> u32 { unsafe { sys::bread_app_abi_version() } }
    /// Whether the runtime has 0.3-5's live forms: a form's widgets removed and moved while it
    /// shows ([`App::remove_row`], [`App::move_row`]), the cursor put on its confirm and cancel rows,
    /// and a text field set while it is being edited (before, the next poll failed).
    pub fn live_forms() -> bool { move_row_fn().is_some() }
    /// Whether this firmware is supported and its translator answers, without opening an app.
    pub fn probe() -> bool { unsafe { sys::bread_app_probe() != 0 } }
    /// The display's braille cells, if it reports a supported width (20 or 40).
    pub fn cells() -> Option<usize> { usize::try_from(unsafe { sys::bread_app_cells() }).ok().filter(|&n| n > 0) }

    /// Register with the firmware and claim the app's D-Bus name. Only one app per process.
    pub fn open(options: &Options) -> Result<App> {
        if App::sdk_abi() != sys::BREAD_APP_ABI_VERSION {
            return Err(Error(format!("the Bread runtime has SDK ABI {}; this app needs {}", App::sdk_abi(), sys::BREAD_APP_ABI_VERSION)));
        }
        let width = match options.width { Some(w) => w, None => App::cells().ok_or_else(|| Error("no supported braille display".into()))? };
        let (name, service) = (cstring(&options.name)?, cstring(&options.service)?);
        let raw = sys::BreadAppOptions { name: name.as_ptr(), service_name: service.as_ptr(), activity: options.activity,
            width, flags: if options.widgets { sys::BREAD_APP_WIDGETS } else { 0 } };
        let raw = NonNull::new(unsafe { sys::bread_app_open(&raw) }).ok_or_else(last_error)?;
        Ok(App { raw, width, _thread_bound: PhantomData })
    }

    /// The raw handle, for calls this crate does not wrap.
    pub fn raw(&self) -> *mut sys::BreadApp { self.raw.as_ptr() }
    pub fn width(&self) -> usize { self.width }

    // ---- input, events, state ------------------------------------------------------------

    /// Pump the firmware for up to `timeout` and take a surface's next input, if any. Read the
    /// widget screens' events with [`App::next_event`] after every poll.
    pub fn poll(&mut self, timeout: Duration) -> Result<Option<Input>> {
        let mut input = sys::BrtInput::default();
        let ms = timeout.as_millis().min(1000) as c_int;
        match check(unsafe { sys::bread_app_poll(self.raw(), ms, &mut input) })? {
            0 => Ok(None),
            _ => Ok(Input::from_sys(&input)),
        }
    }
    /// The next event gathered by the last poll.
    pub fn next_event(&mut self) -> Result<Option<Event>> {
        let mut event = sys::BreadEvent::default();
        loop {
            if check(unsafe { sys::bread_app_event(self.raw(), &mut event) })? == 0 { return Ok(None); }
            if let Some(e) = Event::from_sys(&event) { return Ok(Some(e)); }
        }
    }
    pub fn state(&self) -> Result<State> {
        let mut state = sys::BrtState::default();
        check(unsafe { sys::bread_app_state(self.raw(), &mut state) })?;
        Ok(State::from_sys(&state))
    }

    // ---- surfaces, speech ----------------------------------------------------------------

    /// Keep the root a surface with these flags (an app opened without `widgets`). `view` names
    /// what the root shows; changing it drops input queued for the previous one.
    pub fn surface(&mut self, view: u64, flags: SurfaceFlags) -> Result<()> {
        check(unsafe { sys::bread_app_surface(self.raw(), view, flags.bits()) }).map(drop)
    }
    /// Draw the top screen, if it is a surface and the app is in the foreground.
    pub fn present(&mut self, frame: &Frame) -> Result<Presented> {
        let mut owned = Default::default();
        let raw = frame.to_sys(self.width, &mut owned)?;
        let (mut extent, mut occupied) = (0, 0);
        let shown = check(unsafe { sys::bread_app_present(self.raw(), &raw, &mut extent, &mut occupied) })? == 1;
        Ok(Presented { shown, extent, occupied })
    }
    /// Speak now, interrupting other speech, from any screen while the app is in the foreground:
    /// false when it is not (nothing is queued).
    pub fn speak(&mut self, text: &str) -> Result<bool> {
        let text = cstring(text)?;
        Ok(check(unsafe { sys::bread_app_speak(self.raw(), text.as_ptr()) })? == 1)
    }
    /// Speak after what is being said (the row the user moved to) instead of interrupting it;
    /// speech that interrupts still cuts it off. False when the app is not in the foreground.
    pub fn speak_after(&mut self, text: &str) -> Result<bool> {
        let text = cstring(text)?;
        Ok(check(unsafe { sys::bread_app_speak_after(self.raw(), text.as_ptr()) })? == 1)
    }
    /// A firmware sound now (6 error, 8 invalid key...), while the app is in the foreground:
    /// false when it is not. The NLS eReader's firmware plays none.
    pub fn feedback(&mut self, feedback: i32) -> Result<bool> {
        Ok(check(unsafe { sys::bread_app_feedback(self.raw(), feedback) })? == 1)
    }
    /// A toast from the firmware's notification centre, shown even while the app is in the
    /// background. `feedback` is a firmware sound (0 none).
    pub fn toast(&mut self, text: &str, feedback: i32, flush: bool, log: bool) -> Result<()> {
        let text = cstring(text)?;
        let flags = (flush as u32 * sys::BRT_TOAST_FLUSH) | (log as u32 * sys::BRT_TOAST_LOG);
        check(unsafe { sys::bread_app_toast(self.raw(), text.as_ptr(), feedback, flags) }).map(drop)
    }
    /// A firmware message id as the firmware shows it, or speaks it, in the device's language.
    /// An unchanged result means the firmware has no such id.
    pub fn translate(&self, id: &CStr, speech: bool) -> Result<String> {
        read_text(|buffer, size| unsafe { sys::bread_app_translate(self.raw(), id.as_ptr(), speech as c_int, buffer, size) })
    }
    /// A braille cell (bit 0 dot 1 ... bit 7 dot 8) as the computer braille table of the device's
    /// language reads it, whatever grade the user reads: the z cell is "z", never "as".
    pub fn backtranslate(&self, dots: u8) -> Result<String> {
        let mut text = [0u32; 32];
        let count = check(unsafe { sys::bread_app_backtranslate(self.raw(), dots as u32, text.as_mut_ptr(), text.len()) })?;
        Ok(text[..count as usize].iter().filter_map(|&c| char::from_u32(c)).collect())
    }
    /// Go to the device's home screen.
    pub fn home(&mut self) -> Result<()> { check(unsafe { sys::bread_app_home(self.raw()) }).map(drop) }
    /// Move focus to another menu activity (another app); false if the firmware did not.
    pub fn focus(&mut self, activity: i32) -> Result<bool> {
        Ok(check(unsafe { sys::bread_app_focus(self.raw(), activity) })? == 1)
    }

    // ---- the screen stack ----------------------------------------------------------------

    /// A widget list over the top screen. Exit closes it ([`Event::Closed`]), or with
    /// `manual_back` is [`Event::Back`] for the app to decide.
    pub fn push(&mut self, screen: ScreenId, manual_back: bool) -> Result<()> {
        check(unsafe { sys::bread_app_push(self.raw(), screen.0, if manual_back { sys::BREAD_SCREEN_MANUAL_BACK } else { 0 }) }).map(drop)
    }
    /// A surface over the top screen: the app draws it ([`App::present`]) and takes its keys.
    pub fn push_surface(&mut self, screen: ScreenId, flags: SurfaceFlags) -> Result<()> {
        check(unsafe { sys::bread_app_push_surface(self.raw(), screen.0, flags.bits()) }).map(drop)
    }
    /// One row of text, dismissed by a key or after `timeout` (none: never).
    pub fn message<'a>(&mut self, screen: ScreenId, text: impl Into<Text<'a>>, timeout: Option<Duration>, feedback: i32) -> Result<()> {
        let text = text.into().c()?;
        let ms = timeout.map_or(0, |t| t.as_millis().clamp(1, u32::MAX as u128) as u32);
        check(unsafe { sys::bread_app_message(self.raw(), screen.0, text.as_ptr(), ms, feedback) }).map(drop)
    }
    /// The firmware's question: [`Event::Answered`] with value 1 for `confirm`, 0 for `cancel` or Exit.
    pub fn ask<'a>(&mut self, screen: ScreenId, question: impl Into<Text<'a>>, confirm: impl Into<Text<'a>>,
                   cancel: impl Into<Text<'a>>, feedback: i32) -> Result<()> {
        let (q, y, n) = (question.into().c()?, confirm.into().c()?, cancel.into().c()?);
        check(unsafe { sys::bread_app_ask(self.raw(), screen.0, q.as_ptr(), y.as_ptr(), n.as_ptr(), feedback) }).map(drop)
    }
    /// A list of choices: [`Event::Answered`] with the chosen row's id and index.
    pub fn ask_choice(&mut self, screen: ScreenId, rows: &[Row], initial: usize) -> Result<()> {
        let (labels, raw) = rows_to_sys(rows)?;
        let r = unsafe { sys::bread_app_ask_choice(self.raw(), screen.0, raw.as_ptr(), raw.len(), initial) };
        drop(labels);
        check(r).map(drop)
    }
    /// Long read-only text, read with the firmware's document reader; Exit closes it.
    pub fn document(&mut self, screen: ScreenId, text: &str) -> Result<()> {
        let text = cstring(text)?;
        check(unsafe { sys::bread_app_document(self.raw(), screen.0, text.as_ptr()) }).map(drop)
    }
    /// The firmware's wait screen; pop it when done. Exit closes it ([`Event::Closed`]).
    pub fn wait<'a>(&mut self, screen: ScreenId, message: impl Into<Text<'a>>, flags: WaitFlags) -> Result<()> {
        let message = message.into().c()?;
        check(unsafe { sys::bread_app_wait(self.raw(), screen.0, message.as_ptr(), flags.bits()) }).map(drop)
    }
    pub fn set_wait<'a>(&mut self, screen: ScreenId, message: impl Into<Text<'a>>) -> Result<()> {
        let message = message.into().c()?;
        check(unsafe { sys::bread_app_set_wait(self.raw(), screen.0, message.as_ptr()) }).map(drop)
    }
    pub fn progress(&mut self, screen: ScreenId, done: u32, total: u32) -> Result<()> {
        check(unsafe { sys::bread_app_progress(self.raw(), screen.0, done, total) }).map(drop)
    }
    pub fn step(&mut self, screen: ScreenId, text: &str) -> Result<()> {
        let text = cstring(text)?;
        check(unsafe { sys::bread_app_step(self.raw(), screen.0, text.as_ptr()) }).map(drop)
    }
    /// The firmware's value dialog: [`Event::Answered`] 1 or 0, then [`App::value_text`] until the next poll.
    pub fn value<'a>(&mut self, screen: ScreenId, label: impl Into<Text<'a>>, initial: &str,
                     confirm: impl Into<Text<'a>>, cancel: impl Into<Text<'a>>, flags: TextFlags) -> Result<()> {
        let (l, i, y, n) = (label.into().c()?, cstring(initial)?, confirm.into().c()?, cancel.into().c()?);
        check(unsafe { sys::bread_app_value(self.raw(), screen.0, l.as_ptr(), i.as_ptr(), y.as_ptr(), n.as_ptr(), flags.bits()) }).map(drop)
    }
    pub fn value_text(&self, screen: ScreenId) -> Result<String> {
        read_text(|buffer, size| unsafe { sys::bread_app_value_text(self.raw(), screen.0, buffer, size) })
    }
    /// The firmware's form: add widgets to `screen`, then it shows `confirm` and `cancel` rows.
    pub fn form<'a>(&mut self, screen: ScreenId, title: impl Into<Text<'a>>, confirm: impl Into<Text<'a>>, cancel: impl Into<Text<'a>>) -> Result<()> {
        let (t, y, n) = (title.into().c()?, confirm.into().c()?, cancel.into().c()?);
        check(unsafe { sys::bread_app_form(self.raw(), screen.0, t.as_ptr(), y.as_ptr(), n.as_ptr()) }).map(drop)
    }
    /// The firmware's full-screen editor; Exit finishes it ([`Event::Closed`]), then [`App::editor_text`].
    pub fn editor<'a>(&mut self, screen: ScreenId, label: impl Into<Text<'a>>, initial: &str) -> Result<()> {
        let (l, i) = (label.into().c()?, cstring(initial)?);
        check(unsafe { sys::bread_app_editor(self.raw(), screen.0, l.as_ptr(), i.as_ptr()) }).map(drop)
    }
    pub fn editor_text(&self, screen: ScreenId) -> Result<String> {
        read_text(|buffer, size| unsafe { sys::bread_app_editor_text(self.raw(), screen.0, buffer, size) })
    }
    /// Close `screen` and every screen above it, without an event.
    pub fn pop(&mut self, screen: ScreenId) -> Result<()> { check(unsafe { sys::bread_app_pop(self.raw(), screen.0) }).map(drop) }
    pub fn top(&self) -> ScreenId { ScreenId(unsafe { sys::bread_app_top(self.raw()) }) }

    // ---- a list's rows and widgets ----------------------------------------------------------

    /// Replace a list's rows (and widgets). The firmware keeps the cursor's index where it can.
    pub fn rows(&mut self, screen: ScreenId, rows: &[Row]) -> Result<()> {
        let (labels, raw) = rows_to_sys(rows)?;
        let r = unsafe { sys::bread_app_rows(self.raw(), screen.0, raw.as_ptr(), raw.len()) };
        drop(labels);
        check(r).map(drop)
    }
    /// Relabel a row in place, without rebuilding the list.
    pub fn label<'a>(&mut self, screen: ScreenId, index: usize, text: impl Into<Text<'a>>) -> Result<()> {
        let text = text.into().c()?;
        check(unsafe { sys::bread_app_label(self.raw(), screen.0, index, text.as_ptr()) }).map(drop)
    }
    pub fn insert_row(&mut self, screen: ScreenId, index: usize, row: Row) -> Result<()> {
        let label = row.label.c()?;
        check(unsafe { sys::bread_app_insert_row(self.raw(), screen.0, index, row.id, label.as_ptr()) }).map(drop)
    }
    pub fn remove_row(&mut self, screen: ScreenId, index: usize) -> Result<()> {
        check(unsafe { sys::bread_app_remove_row(self.raw(), screen.0, index) }).map(drop)
    }
    /// Move the row or widget at `from` to `to`, the cursor staying on the row it was on. Needs
    /// runtime 0.3-5 ([`App::live_forms`]).
    pub fn move_row(&mut self, screen: ScreenId, from: usize, to: usize) -> Result<()> {
        let Some(move_row) = move_row_fn() else { return Err(Error("moving a row needs bread-app-runtime 0.3-5".into())) };
        check(unsafe { move_row(self.raw(), screen.0, from, to) }).map(drop)
    }
    pub fn cursor(&mut self, screen: ScreenId, index: usize) -> Result<()> {
        check(unsafe { sys::bread_app_cursor(self.raw(), screen.0, index) }).map(drop)
    }
    /// Whether Exit on the root list goes back (the app gets [`Event::Back`] and stays open) or
    /// leaves the app (the default).
    pub fn can_back(&mut self, screen: ScreenId, can_back: bool) -> Result<()> {
        check(unsafe { sys::bread_app_can_back(self.raw(), screen.0, can_back as c_int) }).map(drop)
    }
    /// The keys `screen` takes from the firmware, by the codes it gives (see `native_runtime.h`,
    /// KEYS), each arriving as [`Event::Key`]: these before the firmware sees them, and with
    /// `unhandled` every other key press the firmware leaves unhandled. Replaces the last list.
    pub fn keys(&mut self, screen: ScreenId, codes: &[u32], unhandled: bool) -> Result<()> {
        let flags = if unhandled { sys::BRT_KEYS_UNHANDLED } else { 0 };
        check(unsafe { sys::bread_app_keys(self.raw(), screen.0, codes.as_ptr(), codes.len(), flags) }).map(drop)
    }
    /// Show a system dialog from the notification centre, over whatever is current, also while the
    /// app is in the background: its id, which a question's answer ([`Event::System`]) carries.
    /// Answers come in the order questions were asked, as the centre shows them in turn.
    pub fn system(&mut self, dialog: &System) -> Result<u32> {
        let text = dialog.text.c()?;
        let answers = dialog.answers.map(|(a, b)| Ok::<_, Error>((a.c()?, b.c()?))).transpose()?;
        let details = dialog.details.map(|(a, b)| Ok::<_, Error>((a.c()?, b.c()?))).transpose()?;
        let ptr = |t: Option<&std::borrow::Cow<CStr>>| t.map_or(std::ptr::null(), |t| t.as_ptr());
        let raw = sys::BrtSystemDialog {
            text: text.as_ptr(),
            option1: ptr(answers.as_ref().map(|a| &a.0)), option2: ptr(answers.as_ref().map(|a| &a.1)),
            title: ptr(details.as_ref().map(|d| &d.0)), extra: ptr(details.as_ref().map(|d| &d.1)),
            feedback: dialog.feedback, priority: dialog.priority,
            flags: (dialog.flush as u32 * sys::BRT_SYSTEM_FLUSH) | (dialog.log as u32 * sys::BRT_SYSTEM_LOG)
                | (dialog.forced as u32 * sys::BRT_SYSTEM_FORCED),
        };
        let kind = match dialog.kind {
            SystemKind::Message => sys::BRT_SYSTEM_MESSAGE, SystemKind::Question => sys::BRT_SYSTEM_QUESTION,
        };
        let mut id = 0;
        check(unsafe { sys::bread_app_system(self.raw(), kind, &raw, &mut id) })?;
        Ok(id)
    }
    /// Close a system dialog that is showing (it answers 0).
    pub fn system_close(&mut self, id: u32) -> Result<()> {
        check(unsafe { sys::bread_app_system_close(self.raw(), id) }).map(drop)
    }
    /// What the key `code` means in the firmware's keymap `context` ("Container", "PlatformBaseApp",
    /// "baker"...): its command's name, or `None`.
    pub fn key_command(&mut self, code: u32, context: &str) -> Result<Option<String>> {
        let context = cstring(context)?;
        let mut buffer = [0 as c_char; 96];
        let found = check(unsafe { sys::bread_app_key_command(self.raw(), code, context.as_ptr(), buffer.as_mut_ptr(), buffer.len()) })?;
        Ok((found == 1).then(|| unsafe { CStr::from_ptr(buffer.as_ptr()) }.to_string_lossy().into_owned()))
    }
    pub fn add_toggle<'a>(&mut self, screen: ScreenId, id: u32, label: impl Into<Text<'a>>, on: impl Into<Text<'a>>,
                          off: impl Into<Text<'a>>, initial: bool) -> Result<()> {
        let (l, y, n) = (label.into().c()?, on.into().c()?, off.into().c()?);
        check(unsafe { sys::bread_app_add_toggle(self.raw(), screen.0, id, l.as_ptr(), y.as_ptr(), n.as_ptr(), initial as c_int) }).map(drop)
    }
    pub fn set_toggle(&mut self, screen: ScreenId, id: u32, on: bool) -> Result<()> {
        check(unsafe { sys::bread_app_set_toggle(self.raw(), screen.0, id, on as c_int) }).map(drop)
    }
    pub fn toggle(&self, screen: ScreenId, id: u32) -> Result<bool> {
        Ok(check(unsafe { sys::bread_app_toggle_state(self.raw(), screen.0, id) })? == 1)
    }
    /// An inline text field: Enter edits it in place, Enter again keeps the text.
    pub fn add_text<'a>(&mut self, screen: ScreenId, id: u32, label: impl Into<Text<'a>>, initial: &str, flags: TextFlags) -> Result<()> {
        let (l, i) = (label.into().c()?, cstring(initial)?);
        check(unsafe { sys::bread_app_add_text(self.raw(), screen.0, id, l.as_ptr(), i.as_ptr(), flags.bits()) }).map(drop)
    }
    pub fn set_text(&mut self, screen: ScreenId, id: u32, value: &str) -> Result<()> {
        let value = cstring(value)?;
        check(unsafe { sys::bread_app_set_text(self.raw(), screen.0, id, value.as_ptr()) }).map(drop)
    }
    /// A text field's last committed value (not what is being typed).
    pub fn text(&self, screen: ScreenId, id: u32) -> Result<String> {
        read_text(|buffer, size| unsafe { sys::bread_app_text_value(self.raw(), screen.0, id, buffer, size) })
    }
    pub fn add_choice<'a>(&mut self, screen: ScreenId, id: u32, label: impl Into<Text<'a>>, options: &[&str], initial: usize) -> Result<()> {
        let label = label.into().c()?;
        let owned = options.iter().map(|o| cstring(o)).collect::<Result<Vec<_>>>()?;
        let pointers: Vec<*const c_char> = owned.iter().map(|o| o.as_ptr()).collect();
        check(unsafe { sys::bread_app_add_choice(self.raw(), screen.0, id, label.as_ptr(), pointers.as_ptr(), pointers.len(), initial) }).map(drop)
    }
    pub fn set_choice(&mut self, screen: ScreenId, id: u32, index: usize) -> Result<()> {
        check(unsafe { sys::bread_app_set_choice(self.raw(), screen.0, id, index) }).map(drop)
    }
    pub fn choice(&self, screen: ScreenId, id: u32) -> Result<usize> {
        check(unsafe { sys::bread_app_choice_value(self.raw(), screen.0, id) }).map(|i| i as usize)
    }
    /// A status row. `diff` (3.1 only) speaks and shows only what changed.
    pub fn add_status(&mut self, screen: ScreenId, id: u32, text: &str, diff: bool) -> Result<()> {
        let text = cstring(text)?;
        check(unsafe { sys::bread_app_add_status(self.raw(), screen.0, id, text.as_ptr(), if diff { sys::BRT_STATUS_DIFF } else { 0 }) }).map(drop)
    }
    /// Update a status row; `announce` speaks it if it is focused.
    pub fn set_status(&mut self, screen: ScreenId, id: u32, text: &str, announce: bool) -> Result<()> {
        let text = cstring(text)?;
        check(unsafe { sys::bread_app_set_status(self.raw(), screen.0, id, text.as_ptr(), announce as c_int) }).map(drop)
    }
    pub fn add_progress<'a>(&mut self, screen: ScreenId, id: u32, label: impl Into<Text<'a>>, flags: WaitFlags) -> Result<()> {
        let label = label.into().c()?;
        check(unsafe { sys::bread_app_add_progress(self.raw(), screen.0, id, label.as_ptr(), flags.bits()) }).map(drop)
    }
    /// Advance a progress row; `step` (if any) replaces its step text.
    pub fn update_progress(&mut self, screen: ScreenId, id: u32, done: u32, total: u32, step: Option<&str>) -> Result<()> {
        let step = step.map(cstring).transpose()?;
        check(unsafe { sys::bread_app_update_progress(self.raw(), screen.0, id, done, total, step.as_ref().map_or(std::ptr::null(), |s| s.as_ptr())) }).map(drop)
    }

    /// Close the app: it leaves the foreground (Home) and the firmware finishes the handshake
    /// while this keeps pumping it, for up to about two seconds.
    pub fn close(self) -> Result<()> {
        let mut app = std::mem::ManuallyDrop::new(self);
        app.close_now()
    }
    fn close_now(&mut self) -> Result<()> {
        for _ in 0..200 {
            match unsafe { sys::bread_app_close(self.raw()) } {
                0 => return Ok(()),
                r if r < 0 => return Err(last_error()),
                _ => { let mut input = sys::BrtInput::default(); unsafe { sys::bread_app_poll(self.raw(), 10, &mut input); } }
            }
        }
        Err(Error("the firmware did not finish closing the app".into()))
    }
}

impl Drop for App {
    fn drop(&mut self) { let _ = self.close_now(); }
}

/// Rows as the SDK takes them, with the C strings they point to.
fn rows_to_sys<'a>(rows: &[Row<'a>]) -> Result<(Vec<std::borrow::Cow<'a, CStr>>, Vec<sys::BrtRow>)> {
    let labels = rows.iter().map(|r| r.label.c()).collect::<Result<Vec<_>>>()?;
    let raw = rows.iter().zip(&labels).map(|(r, l)| sys::BrtRow { id: r.id, label: l.as_ptr() }).collect();
    Ok((labels, raw))
}
