//! Running an app: its input and events, with timers and file descriptors alongside.
use crate::types::{Event, Input};
use crate::{App, Result};
use std::os::fd::{AsRawFd, RawFd};
use std::time::{Duration, Instant};

/// Names a watched file descriptor in [`Wake::Readable`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Token(pub u64);
/// A timer from [`Loop::after`] or [`Loop::every`]. Ordered by creation (ties between timers
/// due at once go to the older).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TimerId(u64);

/// Why the loop called the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wake {
    /// A key on a surface, or [`Input::State`]: draw the top surface again.
    Input(Input),
    /// Something on a widget screen.
    Event(Event),
    /// A watched file descriptor is readable (or closed, or in error).
    Readable(Token),
    Timer(TimerId),
}

/// Whether to keep running.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flow { Continue, Quit }

struct Timer { id: TimerId, due: Option<Instant>, every: Option<Duration> }

/// Timers in due order. A due one-shot stays (with no due time) until it is delivered, so one
/// cancelled earlier in the same pass is not delivered.
#[derive(Default)]
struct Timers { next: u64, entries: Vec<Timer> }
impl Timers {
    fn add(&mut self, due: Instant, every: Option<Duration>) -> TimerId {
        self.next += 1;
        let id = TimerId(self.next);
        self.entries.push(Timer { id, due: Some(due), every });
        id
    }
    fn cancel(&mut self, id: TimerId) { self.entries.retain(|t| t.id != id); }
    fn next_due(&self) -> Option<Instant> { self.entries.iter().filter_map(|t| t.due).min() }
    /// The timers due at `now`, earliest first; repeating ones are scheduled again.
    fn take_due(&mut self, now: Instant) -> Vec<TimerId> {
        let mut due: Vec<(Instant, TimerId)> = Vec::new();
        for t in &mut self.entries {
            let Some(at) = t.due else { continue };
            if at > now { continue; }
            due.push((at, t.id));
            t.due = t.every.map(|every| { let next = at + every; if next > now { next } else { now + every } });
        }
        due.sort();
        due.into_iter().map(|(_, id)| id).collect()
    }
    /// Whether `id` may still fire now (it was not cancelled); a fired one-shot is then dropped.
    fn deliver(&mut self, id: TimerId) -> bool {
        let Some(i) = self.entries.iter().position(|t| t.id == id) else { return false };
        if self.entries[i].every.is_none() { self.entries.remove(i); }
        true
    }
}

/// Runs an [`App`]: see [`Loop::run`].
pub struct Loop {
    app: App,
    watches: Vec<(RawFd, Token)>,
    timers: Timers,
}

impl Loop {
    pub fn new(app: App) -> Loop { Loop { app, watches: Vec::new(), timers: Timers::default() } }
    pub fn app(&mut self) -> &mut App { &mut self.app }
    pub fn into_app(self) -> App { self.app }

    /// Wake with [`Wake::Readable`] while `fd` is readable. It must stay open until unwatched.
    pub fn watch(&mut self, fd: &impl AsRawFd, token: Token) { self.watches.push((fd.as_raw_fd(), token)); }
    pub fn unwatch(&mut self, token: Token) { self.watches.retain(|&(_, t)| t != token); }
    /// Wake once, after `delay`.
    pub fn after(&mut self, delay: Duration) -> TimerId { self.timers.add(Instant::now() + delay, None) }
    /// Wake every `period`, starting one period from now.
    pub fn every(&mut self, period: Duration) -> TimerId {
        let period = period.max(Duration::from_millis(1));
        self.timers.add(Instant::now() + period, Some(period))
    }
    pub fn cancel(&mut self, timer: TimerId) { self.timers.cancel(timer); }

    /// Call `wake` for everything that happens until it returns [`Flow::Quit`] or fails. The
    /// app's keys come in order and in batches; a state change ends a batch, so the app draws
    /// its top screen again before the next key. Between, it sleeps until something happens: the
    /// runtime's descriptors and the watched ones are waited on together, until the earliest of
    /// a timer and the runtime's own next deadline.
    pub fn run(&mut self, mut wake: impl FnMut(&mut Loop, Wake) -> Result<Flow>) -> Result<()> {
        loop {
            let (mut fds, due) = self.app.poll_fds()?;
            let runtime = fds.len();
            fds.extend(self.watches.iter().map(|&(fd, _)| libc::pollfd { fd, events: libc::POLLIN, revents: 0 }));
            let now = Instant::now();
            let wait = [due, self.timers.next_due().map(|at| at.saturating_duration_since(now))].into_iter().flatten().min();
            let readable = wait_readable(&mut fds, wait, &self.watches, runtime);
            let mut input = self.app.poll(Duration::ZERO)?;
            for _ in 0..64 {
                let Some(key) = input else { break };
                if wake(self, Wake::Input(key))? == Flow::Quit { return Ok(()); }
                if key == Input::State { break; }
                input = self.app.poll(Duration::ZERO)?;
            }
            while let Some(event) = self.app.next_event()? {
                if wake(self, Wake::Event(event))? == Flow::Quit { return Ok(()); }
            }
            for token in readable {
                if self.watches.iter().any(|&(_, t)| t == token) && wake(self, Wake::Readable(token))? == Flow::Quit { return Ok(()); }
            }
            for timer in self.timers.take_due(Instant::now()) {
                if self.timers.deliver(timer) && wake(self, Wake::Timer(timer))? == Flow::Quit { return Ok(()); }
            }
        }
    }

}

/// Wait on `fds` (the runtime's first `runtime`, then the watches') for up to `wait` (`None`: until
/// one is ready), rounded up to whole milliseconds; the watches that became readable.
fn wait_readable(fds: &mut [libc::pollfd], wait: Option<Duration>, watches: &[(RawFd, Token)], runtime: usize) -> Vec<Token> {
    let ms = wait.map_or(-1, |w| w.as_micros().div_ceil(1000).min(i32::MAX as u128) as libc::c_int);
    if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, ms) } <= 0 { return Vec::new(); }
    fds[runtime..].iter().zip(watches).filter(|(p, _)| p.revents != 0).map(|(_, &(_, t))| t).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timers_fire_in_order_and_repeat() {
        let start = Instant::now();
        let mut t = Timers::default();
        let late = t.add(start + Duration::from_millis(30), None);
        let tick = t.add(start + Duration::from_millis(10), Some(Duration::from_millis(10)));
        assert_eq!(t.next_due(), Some(start + Duration::from_millis(10)));
        assert!(t.take_due(start).is_empty());
        assert_eq!(t.take_due(start + Duration::from_millis(10)), vec![tick]);
        assert!(t.deliver(tick), "a repeating timer stays");
        assert_eq!(t.take_due(start + Duration::from_millis(35)), vec![tick, late]);
        assert!(t.deliver(late) && !t.deliver(late), "a one-shot fires once");
        assert!(t.next_due().unwrap() > start + Duration::from_millis(35), "repeats from now, not back-to-back");
    }

    #[test]
    fn a_timer_cancelled_in_the_same_pass_does_not_fire() {
        let start = Instant::now();
        let mut t = Timers::default();
        let a = t.add(start, None);
        let b = t.add(start, None);
        let due = t.take_due(start);
        assert_eq!(due, vec![a, b]);
        assert!(t.deliver(a));
        t.cancel(b);                 // a's callback cancels b
        assert!(!t.deliver(b));
    }
}
