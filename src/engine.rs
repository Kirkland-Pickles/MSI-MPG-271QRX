use crate::{
    ddc,
    desktop::Plan,
    profile::*,
    protocol::*,
    usb::{Transport, Usb},
};
use anyhow::Result;
use serde_json::Value;
use std::{
    sync::mpsc::{self, Receiver, Sender},
    thread,
};
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;
#[derive(Clone, Debug)]
pub enum Job {
    Refresh,
    Write(Values),
    Lighting(crate::lighting::Lights),
    Timer(i32, [u16; 4]),
    Position(Overlay, i32, i32),
    Action(String),
    Mode(String, i32),
    Restore(Value, String),
    Capture(String, String),
    Export,
    GKey(u64),
    Layout(Plan),
}
#[derive(Debug)]
pub enum Event {
    State(Snapshot),
    Basic(Snapshot, anyhow::Error),
    Captured(Profile, Snapshot),
    Profiles(Vec<(Profile, &'static str)>, Snapshot),
    Key(bool),
    Changed(Values),
    Lighting(crate::lighting::Lights),
    Sent,
    Placed(usize, usize, String),
}
pub struct Engine {
    pub tx: Sender<Job>,
    pub rx: Receiver<Result<Event>>,
}
impl Engine {
    pub fn start(hwnd: isize, live: bool) -> Self {
        let (tx, jobs) = mpsc::channel();
        let (out, rx) = mpsc::channel();
        if live {
            let send = move |event| {
                if out.send(event).is_ok() {
                    unsafe {
                        PostMessageW(hwnd as _, crate::ENGINE, 0, 0);
                    }
                }
            };
            thread::spawn(move || {
                while let Ok(job) = jobs.recv() {
                    let result = match job {
                        Job::Layout(plan) => plan.run(false).map(|issues| {
                            let count = plan.windows.iter().filter(|w| w.id != 0).count();
                            let failed = issues.iter().filter(|s| !s.is_empty()).count();
                            let detail = issues
                                .iter()
                                .enumerate()
                                .filter(|(_, s)| !s.is_empty())
                                .map(|(i, s)| format!("Zone {} · {s}", i + 1))
                                .collect::<Vec<_>>()
                                .join("\n");
                            Event::Placed(count - failed, count, detail)
                        }),
                        _ => run(&job),
                    };
                    send(result)
                }
            });
        }
        Self { tx, rx }
    }
}
fn run(job: &Job) -> Result<Event> {
    let error = match Usb::open() {
        Ok(mut usb) => return execute(&mut usb, job),
        Err(error) => error,
    };
    match job {
        Job::Refresh => match ddc::read() {
            Ok(snapshot) => Ok(Event::Basic(snapshot, error)),
            _ => Err(error),
        },
        Job::Write(v) => ddc::write(v).map(|()| Event::Changed(v.clone())),
        _ => Err(error),
    }
}
pub fn execute(t: &mut dyn Transport, job: &Job) -> Result<Event> {
    match job {
        Job::Refresh => Ok(Event::State(read_all(t)?)),
        Job::Lighting(l) => Ok(Event::Lighting(l.apply(t)?)),
        Job::GKey(_) => {
            let r = t.query("00110")?;
            Ok(Event::Key(matches!(r.as_slice(), [_, _, b'1'])))
        }
        Job::Timer(n, times) => {
            start_timer(t, *n, *times)?;
            Ok(Event::State(read_all(t)?))
        }
        Job::Position(o, x, y) => {
            o.send(t, *x, *y)?;
            Ok(Event::Sent)
        }
        Job::Write(v) => {
            validate(v)?;
            anyhow::ensure!(
                v.get("GameTimer").is_none_or(|n| *n == 0),
                "Specify a countdown to start the timer."
            );
            for k in v.keys() {
                ensure_available(&read_context(t, k)?, k)?;
            }
            for (k, &n) in v {
                if let Some(snapshot) = write(t, k, n)?
                    && v.len() == 1
                {
                    return Ok(Event::State(snapshot));
                }
            }
            if v.keys().any(|k| changes_signal_or_dependencies(k)) {
                Ok(Event::State(read_all(t)?))
            } else {
                Ok(Event::Changed(v.clone()))
            }
        }
        Job::Action(k) => {
            let result = action(t, k)?;
            if k == "FactoryReset" {
                archive_modes(&root())?;
            }
            Ok(Event::State(result))
        }
        Job::Mode(f, n) => Ok(Event::State(switch(t, f, *n, None)?)),
        Job::Restore(v, _) => {
            let p: Profile = serde_json::from_value(v.clone())?;
            let (f, n) = p.parts()?;
            Ok(Event::State(switch(t, f, n, Some(&p))?))
        }
        Job::Capture(..) => {
            let s = read_all(t)?;
            Ok(Event::Captured(Profile::capture(&s)?, s))
        }
        Job::Export => {
            let s = read_all(t)?;
            Ok(Event::Profiles(export(&s)?, s))
        }
        Job::Layout(_) => anyhow::bail!("Layout requests run outside the USB worker."),
    }
}
