//! A tour of bread-app: a widget list with a counter relabelled every second by a timer, a toggle,
//! a question, a surface the app draws (a marker moved with Next and Previous, shown with the dot
//! overlay), speech, and close. Arguments: app name, activity, service (the firmware menu passes the
//! activity); `--sdk-abi` and `--probe` check the SDK and firmware without opening a UI.
use bread_app::{text, App, Command, Event, Flow, Frame, Input, Loop, Options, Row, ScreenId, SurfaceFlags, Wake, ROOT};
use std::time::Duration;

const COUNT: u32 = 1;
const ASK: u32 = 2;
const DRAW: u32 = 3;
const SPEAK: u32 = 4;
const CLOSE: u32 = 5;
const SOUND: u32 = 10;
const QUESTION: ScreenId = ScreenId(10);
const CANVAS: ScreenId = ScreenId(20);

struct Demo { count: u32, counting: bool, marker: usize }

impl Demo {
    fn draw(&self, app: &mut App) -> bread_app::Result<()> {
        if app.top() != CANVAS { return Ok(()); }
        let mut dots = vec![0u8; app.width()];
        dots[self.marker] = 0xff;
        let speech = format!("marker at {}", self.marker + 1);
        let shown = app.present(&Frame { text: "", speech: Some(&speech), dots: Some(&dots), ..Frame::default() })?;
        if shown.shown { eprintln!("demo: drew marker {}", self.marker); }
        Ok(())
    }
}

fn main() -> bread_app::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("--sdk-abi") => { println!("{}", App::sdk_abi()); return Ok(()); }
        Some("--probe") => std::process::exit(if App::probe() { 0 } else { 3 }),
        _ => {}
    }
    let arg = |i: usize, default: &str| args.get(i).cloned().unwrap_or_else(|| default.into());
    let app = App::open(&Options { name: arg(1, "com.humanware.app.terminal"), activity: arg(2, "1").parse().unwrap_or(1),
        // The display's width; 20 cells where it reports none (bread-uitest's simulator).
        service: arg(3, "com.humanware.app.terminal"), width: App::cells().or(Some(20)), widgets: true })?;
    let mut lp = Loop::new(app);
    let mut demo = Demo { count: 0, counting: true, marker: 0 };
    lp.app().rows(ROOT, &[Row::new(COUNT, "count: 0"), Row::new(ASK, "ask"), Row::new(DRAW, "draw"),
        Row::new(SPEAK, "speak"), Row::new(CLOSE, text::CLOSE)])?;
    lp.app().add_toggle(ROOT, SOUND, "sound", text::ON, text::OFF, true)?;
    let mut counter = Some(lp.every(Duration::from_secs(1)));
    eprintln!("demo: ready");
    lp.run(|lp, wake| {
        match wake {
            Wake::Timer(_) => {
                demo.count += 1;
                lp.app().label(ROOT, 0, &format!("count: {}", demo.count))?;
            }
            Wake::Event(Event::Activated { screen: ROOT, id }) => {
                eprintln!("demo: activated {id}");
                match id {
                    ASK => lp.app().ask(QUESTION, "keep counting?", text::YES, text::NO, 0)?,
                    DRAW => { lp.app().push_surface(CANVAS, SurfaceFlags { can_back: true, ..Default::default() })?; demo.draw(lp.app())?; }
                    SPEAK => { let spoken = lp.app().speak("hello from bread-app")?; eprintln!("demo: spoke {spoken}"); }
                    SOUND => { let on = lp.app().toggle(ROOT, SOUND)?; eprintln!("demo: sound {}", if on { "on" } else { "off" }); }
                    CLOSE => { lp.app().home()?; return Ok(Flow::Quit); }
                    _ => {}
                }
            }
            Wake::Event(Event::Answered { screen: QUESTION, value, .. }) => {
                demo.counting = value == 1;
                eprintln!("demo: counting {}", demo.counting);
                match (demo.counting, counter) {
                    (false, Some(timer)) => { lp.cancel(timer); counter = None; }
                    (true, None) => counter = Some(lp.every(Duration::from_secs(1))),
                    _ => {}
                }
            }
            Wake::Event(Event::Back { screen: ROOT }) => return Ok(Flow::Quit),
            Wake::Input(Input::State) => demo.draw(lp.app())?,
            Wake::Input(Input::Command(command)) if lp.app().top() == CANVAS => {
                let last = lp.app().width() - 1;
                match command {
                    Command::Next => demo.marker = (demo.marker + 1).min(last),
                    Command::Previous => demo.marker = demo.marker.saturating_sub(1),
                    Command::Back => { lp.app().pop(CANVAS)?; eprintln!("demo: left the canvas"); return Ok(Flow::Continue); }
                    _ => return Ok(Flow::Continue),
                }
                demo.draw(lp.app())?;
            }
            _ => {}
        }
        Ok(Flow::Continue)
    })?;
    lp.into_app().close()
}
