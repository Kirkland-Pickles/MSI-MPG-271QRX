use crate::{catalog::*, desktop::*, engine::*, profile::*, protocol::*};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use windows_sys::Win32::{Foundation::HWND, UI::Input::KeyboardAndMouse::*};
#[derive(Deserialize, Serialize, Clone)]
#[serde(rename_all = "PascalCase")]
pub struct Preset {
    pub id: String,
    pub name: String,
    pub profile: Value,
}
#[derive(Deserialize, Serialize, Clone, Default)]
#[serde(rename_all = "PascalCase")]
pub struct Library {
    pub presets: Vec<Preset>,
    pub preset_links: Routes,
}
impl Library {
    fn normalize(&mut self) {
        let mut ids = std::collections::BTreeSet::new();
        self.presets.retain_mut(|p| {
            let Ok(id) = uuid::Uuid::parse_str(&p.id) else {
                return false;
            };
            if id.is_nil() || p.name.trim().is_empty() || !p.profile.is_object() || !ids.insert(id)
            {
                return false;
            }
            p.id = id.to_string();
            true
        });
        let mut paths = std::collections::BTreeSet::new();
        self.preset_links.retain(|path, v| {
            let Ok(id) = uuid::Uuid::parse_str(v) else {
                return false;
            };
            if path.trim().is_empty() || !ids.contains(&id) || !paths.insert(path.to_lowercase()) {
                return false;
            }
            *v = id.to_string();
            true
        });
    }
    pub fn get(&self, id: &str) -> Result<&Preset> {
        self.presets
            .iter()
            .find(|p| p.id == id)
            .context("Preset no longer available.")
    }
    pub fn check_name(&self, id: &str, name: &str) -> Result<()> {
        ensure!(
            !name.trim().is_empty()
                && !self
                    .presets
                    .iter()
                    .any(|p| p.id != id && p.name.to_lowercase() == name.to_lowercase()),
            "Choose a unique preset name."
        );
        Ok(())
    }
}
pub fn file_name(p: &str) -> &str {
    Path::new(p)
        .file_name()
        .and_then(|v| v.to_str())
        .unwrap_or(p)
}
pub fn title(v: &Value) -> String {
    if let Ok(p) = serde_json::from_value::<Profile>(v.clone())
        && let Ok((f, n)) = p.parts()
    {
        format!(
            "{} · {} ({})",
            label(f),
            value(f, n),
            if p.signal == 1 { "HDR" } else { "SDR" }
        )
    } else {
        "Settings backup".into()
    }
}
pub fn expected(v: &Value) -> Option<bool> {
    v.get("signal")?.as_i64().map(|n| n == 1)
}
pub struct Stored<T> {
    pub data: T,
    path: PathBuf,
    original: Option<Vec<u8>>,
    valid: bool,
}
impl<T: Serialize + serde::de::DeserializeOwned> Stored<T> {
    pub fn load(name: &str, default: T, live: bool) -> Self {
        let path = root().join(name);
        let original = if live {
            std::fs::read(&path).ok()
        } else {
            None
        };
        let data = original.as_ref().and_then(|b| {
            serde_json::from_slice(b.strip_prefix(&[239, 187, 191]).unwrap_or(b)).ok()
        });
        let valid = live && (data.is_some() || path.try_exists().is_ok_and(|b| !b));
        Self {
            data: data.unwrap_or(default),
            path,
            original,
            valid,
        }
    }
    pub fn set(&mut self, data: T) -> Result<()> {
        ensure!(
            self.valid
                && match &self.original {
                    Some(old) => std::fs::read(&self.path)? == *old,
                    None => !self.path.try_exists()?,
                },
            "Settings unreadable or changed in another window. Reopen the app to keep the existing file intact."
        );
        let bytes = serde_json::to_vec_pretty(&data)?;
        save_bytes(&self.path, &bytes)?;
        self.original = Some(bytes);
        self.data = data;
        Ok(())
    }
}
#[derive(Default)]
pub struct Workspace {
    pub shape: usize,
    pub screens: Vec<Display>,
    pub target: usize,
    pub open: Vec<Window>,
    pub assigned: Vec<Window>,
    pub zone: usize,
    pub selected: String,
    pub projection: Option<usize>,
    pub feedback: String,
}
impl Workspace {
    pub fn resize(&mut self, i: usize) {
        self.shape = i;
        self.zone = 0;
        self.assigned
            .resize(LAYOUTS[i].zones.len(), Window::default());
        self.feedback.clear()
    }
    pub fn refresh(&mut self) {
        let name = self.screens.get(self.target).map(|d| d.name.clone());
        self.screens = displays();
        self.target = self
            .screens
            .iter()
            .position(|d| Some(&d.name) == name.as_ref())
            .or_else(|| self.screens.iter().position(|d| d.msi))
            .unwrap_or(0);
        self.open = windows();
        for w in &mut self.assigned {
            *w = self
                .open
                .iter()
                .find(|v| w.id == v.id && w.pid == v.pid)
                .cloned()
                .unwrap_or_default()
        }
    }
    pub fn plan(&self) -> Result<Plan> {
        let display = self
            .screens
            .get(self.target)
            .context("Choose an active display.")?
            .name
            .clone();
        ensure!(
            self.assigned.iter().any(|w| w.id != 0),
            "Assign a window first."
        );
        Ok(Plan {
            display,
            shape: LAYOUTS[self.shape].name.clone(),
            windows: self.assigned.clone(),
        })
    }
}
#[derive(Default)]
pub struct Files {
    pub exports: Vec<(Profile, &'static str, bool)>,
    pub imports: Vec<Value>,
    pub index: usize,
}
#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Binding {
    pub kind: String,
    pub target: String,
    pub value: Option<i32>,
}
#[derive(Default)]
pub struct Link {
    pub path: String,
    pub done: bool,
    pub pending: bool,
    pub failed: u32,
    pub retry: Option<Instant>,
    pub signal: Option<bool>,
}
pub struct State {
    pub hwnd: HWND,
    pub tray: HWND,
    pub engine: Engine,
    pub pending: VecDeque<Job>,
    pub drafts: Values,
    pub flush_at: Option<Instant>,
    pub snap: Snapshot,
    pub online: bool,
    pub windows_hdr: Option<bool>,
    pub connection: String,
    pub serial: Option<(String, Instant)>,
    pub notice: String,
    pub until: Option<Instant>,
    pub error: String,
    pub prefs: Stored<Value>,
    pub library: Stored<Library>,
    pub layouts: Stored<Layouts>,
    pub bind: Binding,
    pub registered: [bool; ACTIONS.len()],
    pub recording: Option<usize>,
    pub update: bool,
    pub startup: (bool, bool),
    pub page: usize,
    pub groups: [bool; GROUPS.len()],
    pub tabs: Vec<usize>,
    positions: std::collections::BTreeMap<Overlay, [i32; 2]>,
    pub moving: Option<(Overlay, [i32; 2])>,
    pub timer: bool,
    pub reported: bool,
    pub workspace: Workspace,
    pub files: Files,
    pub link: Link,
    pub activity: String,
    pub pressed: bool,
    last_crosshair: i32,
    pub key_revision: u64,
    pub exit: bool,
    pub next_read: Instant,
    pub next_key: Instant,
    pub next_link: Instant,
    pub editor: Option<String>,
    pub manage: String,
    pub link_id: String,
    pub running: Vec<String>,
    pub review: bool,
}
impl State {
    pub fn new(hwnd: HWND, tray: HWND, live: bool) -> Self {
        let mut prefs = Stored::load(
            "desktop.json",
            json!({"GKey":"Off","Shortcuts":{},"Layout":"Two columns"}),
            live,
        );
        if !prefs.data["Shortcuts"].is_object()
            || !prefs.data["GKey"].is_string()
            || !prefs.data["Layout"].is_string()
        {
            prefs.valid = false;
            prefs.data = json!({"GKey":"Off","Shortcuts":{},"Layout":"Two columns"})
        }
        let p = &prefs.data;
        let mut library = Stored::load("presets.json", Library::default(), live);
        library.data.normalize();
        if !library.valid && live {
            library.data = Library::default();
        }
        let mut layouts = Stored::load("layouts.json", Layouts::new(), live);
        let mut names = std::collections::BTreeSet::new();
        if layouts.data.iter().any(|(name, v)| {
            name.trim().is_empty()
                || !names.insert(name.to_lowercase())
                || !LAYOUTS
                    .iter()
                    .any(|l| v.shape == l.name && v.apps.len() == l.zones.len())
        }) {
            layouts.valid = false;
            layouts.data.clear()
        }
        let page = DATA
            .pages
            .iter()
            .position(|d| p["LastPage"] == d.name)
            .unwrap_or_default();
        let groups = std::array::from_fn(|i| {
            p["ExpandedGroups"]
                .as_array()
                .map_or(i == 0, |a| a.iter().any(|g| g == GROUPS[i].0))
        });
        let mut workspace = Workspace::default();
        workspace.resize(
            LAYOUTS
                .iter()
                .position(|l| p["Layout"] == l.name)
                .unwrap_or(1),
        );
        if live && page == 8 {
            workspace.refresh()
        }
        let mut bind =
            serde_json::from_value(p["GKeyBinding"].clone()).unwrap_or_else(|_| Binding {
                kind: p["GKey"].as_str().unwrap_or("Off").into(),
                ..Default::default()
            });
        if bind.kind == "Toggle refresh rate indicator" {
            bind.kind = "Info on screen".into()
        }
        let now = Instant::now();
        let mut s = Self {
            hwnd,
            tray,
            engine: Engine::start(hwnd as isize, live),
            pending: VecDeque::new(),
            drafts: Values::new(),
            flush_at: None,
            snap: Snapshot::default(),
            online: false,
            windows_hdr: None,
            connection: "Checking USB…".into(),
            serial: None,
            notice: String::new(),
            until: None,
            error: String::new(),
            prefs,
            library,
            layouts,
            bind,
            registered: [false; ACTIONS.len()],
            recording: None,
            update: false,
            startup: startup(),
            page,
            groups,
            tabs: vec![0; DATA.pages.len()],
            positions: Default::default(),
            moving: None,
            timer: false,
            reported: false,
            workspace,
            files: Files::default(),
            link: Link::default(),
            activity: String::new(),
            pressed: false,
            last_crosshair: 1,
            key_revision: 0,
            exit: false,
            next_read: now,
            next_key: now,
            next_link: now,
            editor: None,
            manage: String::new(),
            link_id: String::new(),
            running: vec![],
            review: false,
        };
        if live {
            if !s.library.valid || !s.layouts.valid || !s.prefs.valid {
                s.error = "Could not read saved settings. The existing files were preserved.".into()
            }
            s.sync_shortcuts();
            s.queue(Job::Refresh);
        }
        s
    }
    pub fn shortcuts_enabled(&self) -> bool {
        self.prefs.data["ShortcutsEnabled"] != false
    }
    pub fn toggle_shortcuts(&mut self) -> Result<()> {
        let mut prefs = self.prefs.data.clone();
        prefs["ShortcutsEnabled"] = json!(!self.shortcuts_enabled());
        self.prefs.set(prefs)?;
        self.recording = None;
        self.sync_shortcuts();
        Ok(())
    }
    fn sync_shortcuts(&mut self) {
        let enabled = self.shortcuts_enabled();
        for (i, &(_, action)) in ACTIONS.iter().enumerate() {
            if enabled && !self.registered[i] {
                self.registered[i] = self.register(i, &self.prefs.data["Shortcuts"][action]);
            } else if !enabled && self.registered[i] {
                unsafe {
                    UnregisterHotKey(self.hwnd, i as i32 + 1);
                }
                self.registered[i] = false;
            }
        }
    }
    fn register(&self, i: usize, item: &Value) -> bool {
        if let (Some(m @ 1..=15), Some(k @ 1..=254)) =
            (item["Modifiers"].as_u64(), item["Key"].as_u64())
        {
            unsafe { RegisterHotKey(self.hwnd, i as i32 + 1, m as u32 | 0x4000, k as u32) != 0 }
        } else {
            false
        }
    }
    pub fn shortcut(&mut self, i: usize, v: Value) -> Result<()> {
        ensure!(
            self.shortcuts_enabled(),
            "Turn on keyboard shortcuts first."
        );
        let key = ACTIONS[i].1;
        let mut p = self.prefs.data.clone();
        let old = &self.prefs.data["Shortcuts"][key];
        if self.registered[i] {
            unsafe {
                UnregisterHotKey(self.hwnd, i as i32 + 1);
            }
        }
        let reg = self.register(i, &v);
        if !reg && !v.is_null() {
            self.registered[i] = self.register(i, old);
            anyhow::bail!("That key combination is reserved or already in use.")
        }
        if v.is_null() {
            p["Shortcuts"].as_object_mut().unwrap().remove(key);
        } else {
            p["Shortcuts"][key] = v
        }
        if let Err(e) = self.prefs.set(p) {
            if reg {
                unsafe {
                    UnregisterHotKey(self.hwnd, i as i32 + 1);
                }
            }
            self.registered[i] = self.register(i, &self.prefs.data["Shortcuts"][key]);
            return Err(e);
        }
        self.registered[i] = reg;
        Ok(())
    }
    pub fn remember(&mut self) -> Result<()> {
        let mut p = self.prefs.data.clone();
        p["LastPage"] = json!(DATA.pages[self.page].name);
        p["ExpandedGroups"] = json!(
            GROUPS
                .iter()
                .enumerate()
                .filter_map(|(i, t)| self.groups[i].then_some(t.0))
                .collect::<Vec<_>>()
        );
        p["Layout"] = json!(LAYOUTS[self.workspace.shape].name);
        if p != self.prefs.data {
            self.prefs.set(p)?
        }
        Ok(())
    }
    pub fn toast(&mut self, s: impl Into<String>) {
        self.notice = s.into();
        self.until = Some(Instant::now() + Duration::from_millis(2100))
    }
    pub fn switching_hdr(&self) -> bool {
        self.pending
            .iter()
            .any(|j| matches!(j, Job::Write(v) if v.contains_key("DisplayHDR")))
    }
    pub fn busy(&self) -> bool {
        self.switching_hdr()
            || self.pending.iter().any(|j| {
                matches!(j, Job::Restore(..) | Job::Mode(..) | Job::Lighting(_))
                    || matches!(j,Job::Action(a)if a=="FactoryReset"||a=="PanelProtect")
            })
    }
    pub fn capturing(&self) -> bool {
        self.pending.iter().any(|j| matches!(j, Job::Capture(..)))
    }
    fn disconnect(&mut self) {
        self.drafts.clear();
        self.flush_at = None;
        self.pressed = false;
        self.positions.clear();
        self.snap = Snapshot::default();
        self.windows_hdr = None;
        self.moving = None;
        self.serial = None;
        self.online = false;
        self.next_read = Instant::now() + Duration::from_secs(4);
        self.reset_link();
    }
    pub fn worker_stopped(&mut self) {
        self.disconnect();
        self.pending.clear();
        self.connection = "Monitor unavailable".into();
        self.error = "The background worker stopped. Exit from the tray and reopen the app.".into();
    }
    pub fn queue(&mut self, j: Job) -> bool {
        if self.engine.tx.send(j.clone()).is_err() {
            self.worker_stopped();
            return false;
        }
        self.pending.push_back(j);
        true
    }
    pub fn flush(&mut self) {
        self.flush_at = None;
        for (k, n) in std::mem::take(&mut self.drafts) {
            if !self.queue(Job::Write(one(&k, n))) {
                break;
            }
        }
    }
    pub fn submit(&mut self, j: Job) -> Result<()> {
        ensure!(
            !self.busy(),
            "Wait for the current monitor operation to finish."
        );
        if matches!(j, Job::Capture(..)) {
            ensure!(!self.capturing(), "Wait for the current preset to save.");
        }
        if !matches!(j, Job::Layout(_) | Job::Refresh) {
            ensure!(self.online, "Connect the monitor over USB first.")
        }
        self.flush();
        ensure!(self.queue(j), "{}", self.error);
        Ok(())
    }
    pub fn current(&self, k: &str) -> Option<i32> {
        self.drafts
            .get(k)
            .or_else(|| {
                self.pending.iter().rev().find_map(|j| {
                    if let Job::Write(v) = j {
                        v.get(k)
                    } else {
                        None
                    }
                })
            })
            .or(self.snap.values.get(k))
            .copied()
    }
    pub fn lights(&self) -> Option<crate::lighting::Lights> {
        self.pending
            .iter()
            .rev()
            .find_map(|j| match j {
                Job::Lighting(l) => Some(*l),
                _ => None,
            })
            .or(self.snap.lighting)
    }
    pub fn coordinates(&self, overlay: Overlay) -> ([i32; 2], [i32; 2]) {
        let (w, h) = overlay.bounds(self.current("PIPSize").unwrap_or(0));
        let [x, y] = self
            .moving
            .filter(|(o, _)| *o == overlay)
            .map(|(_, xy)| xy)
            .or_else(|| {
                self.pending.iter().rev().find_map(|j| match j {
                    Job::Position(o, x, y) if *o == overlay => Some([*x, *y]),
                    _ => None,
                })
            })
            .or_else(|| self.positions.get(&overlay).copied())
            .unwrap_or([w / 2, h / 2]);
        ([x.clamp(0, w), y.clamp(0, h)], [w, h])
    }
    pub fn finish_move(&mut self) -> Result<()> {
        if let Some((o, _)) = self.moving {
            let (xy, _) = self.coordinates(o);
            self.moving = None;
            if self.coordinates(o).0 != xy {
                self.error.clear();
                self.submit(Job::Position(o, xy[0], xy[1]))?;
            }
        }
        Ok(())
    }
    pub fn countdowns(&self) -> [u16; 4] {
        serde_json::from_value::<[u16; 4]>(self.prefs.data["Countdowns"].clone())
            .ok()
            .filter(|a| a.iter().all(|n| (1..6000).contains(n)))
            .unwrap_or(COUNTDOWNS)
    }
    pub fn stage(&mut self, k: &str, v: i32) -> Result<()> {
        ensure!(
            self.online && !self.busy() && self.snap.available(k) && valid(k, v),
            "The setting is unavailable in this monitor mode."
        );
        if k == "GameTimer" && v > 0 {
            return self.submit(Job::Timer(v, self.countdowns()));
        }
        if self.current(k) != Some(v) {
            self.drafts.insert(k.into(), v);
            self.flush_at = Some(Instant::now() + Duration::from_millis(170));
            self.error.clear()
        }
        Ok(())
    }
    pub fn refresh(&mut self) {
        if !self.busy() && !self.pending.iter().any(|j| matches!(j, Job::Refresh)) {
            self.flush();
            self.queue(Job::Refresh);
        }
    }
    pub fn toggle_hdr(&mut self) -> Result<()> {
        ensure!(
            !self.busy()
                && self.drafts.is_empty()
                && !self.pending.iter().any(|j| matches!(j, Job::Write(..))),
            "Wait for the current setting to finish."
        );
        self.windows_hdr = Some(windows_hdr(true)?);
        self.refresh();
        Ok(())
    }
    pub fn compatible(&self, v: &Value) -> bool {
        self.online && expected(v).is_none_or(|b| self.snap.hdr == Some(b))
    }
    pub fn apply_preset(&mut self, id: &str) -> Result<()> {
        let p = self.library.data.get(id)?;
        let v = p.profile.clone();
        ensure!(
            self.compatible(&v),
            "Switch to the preset’s SDR or HDR signal first."
        );
        ensure!(
            collection(v.clone())?.len() == 1 && v["format"] != "qrx-profiles-v1",
            "Invalid preset."
        );
        self.submit(Job::Restore(v, p.name.clone()))
    }
    pub fn update_lib(&mut self, lib: Library) -> Result<()> {
        self.library.set(lib)?;
        self.reset_link();
        Ok(())
    }
}

impl State {
    fn reset_link(&mut self) -> bool {
        let waiting = self.link.signal.is_some();
        if waiting {
            self.activity.clear();
        }
        self.link = Link::default();
        waiting
    }
    pub fn poll_links(&mut self) -> Result<bool> {
        if self.library.data.preset_links.is_empty() {
            return Ok(false);
        }
        self.link_for(foreground())
    }
    pub fn link_for(&mut self, path: String) -> Result<bool> {
        let mut clear_wait = false;
        if !path.eq_ignore_ascii_case(&self.link.path) {
            clear_wait = self.reset_link();
            self.link.path = path;
        }
        if self.link.done
            || self.link.pending
            || !self.pending.is_empty()
            || !self.drafts.is_empty()
        {
            return Ok(false);
        }
        let Some((_, id)) = self
            .library
            .data
            .preset_links
            .iter()
            .find(|(p, _)| p.eq_ignore_ascii_case(&self.link.path))
        else {
            return Ok(clear_wait);
        };
        let id = id.clone();
        let Ok(p) = self.library.data.get(&id) else {
            return Ok(false);
        };
        let now = Instant::now();
        if self.link.retry.is_some_and(|t| now < t)
            && (self.link.signal.is_none() || self.link.signal != self.snap.hdr)
        {
            return Ok(false);
        }
        if self.link.signal.is_none() && self.link.failed > 0 && self.link.retry.take().is_some() {
            self.refresh();
            return Ok(true);
        }
        if !self.compatible(&p.profile) {
            self.link.signal = expected(&p.profile);
            self.activity = format!(
                "Waiting for {} · {} · {}",
                if self.link.signal == Some(true) {
                    "HDR"
                } else {
                    "SDR"
                },
                p.name,
                file_name(&self.link.path)
            );
            self.link.retry = Some(now + Duration::from_secs(4));
            self.refresh();
            return Ok(true);
        }
        self.link.signal = None;
        if let Err(e) = self.apply_preset(&id) {
            self.link.done = true;
            return Err(e);
        }
        self.link.pending = true;
        Ok(true)
    }
    fn accept_snapshot(&mut self, job: &Job, s: Snapshot) {
        if matches!(job, Job::Refresh) {
            self.serial = None;
            self.startup = startup();
        }
        self.snap = s;
        self.windows_hdr = windows_hdr(false).ok();
        self.online = true;
        self.connection = "USB connected".into();
    }
    pub fn finish(&mut self, j: Job, r: Result<Event>) -> Result<Option<String>> {
        if let Job::Restore(_, name) = &j
            && self.link.pending
        {
            self.activity = format!(
                "{} {name} · {}",
                if r.is_ok() {
                    "Applied"
                } else {
                    "Could not apply"
                },
                file_name(&self.link.path)
            );
            self.link.pending = false;
            self.link.done = r.is_ok();
            if !self.link.done {
                self.link.retry = Some(Instant::now() + Duration::from_secs(2 << self.link.failed));
                self.link.failed = (self.link.failed + 1).min(4)
            }
        }
        let e = match r {
            Ok(e) => e,
            Err(err) => {
                if matches!(j, Job::Refresh) {
                    self.disconnect();
                    self.connection = match err.downcast_ref::<crate::usb::DisplayIssue>() {
                        Some(crate::usb::DisplayIssue::Missing) => "No video connection",
                        Some(crate::usb::DisplayIssue::Ambiguous) => "Multiple QRX displays",
                        None => match err.to_string().as_str() {
                            "USB disconnected" => "USB disconnected",
                            "Multiple USB connections" => "Multiple USB connections",
                            "Unsupported monitor connected" => "Unsupported monitor",
                            _ => "Monitor unavailable",
                        },
                    }
                    .into();
                    return Ok(None);
                }
                if !matches!(j, Job::Layout(_) | Job::GKey(_)) {
                    self.refresh()
                }
                if matches!(j, Job::GKey(_)) {
                    self.pressed = false;
                    return Ok(None);
                }
                return Err(err);
            }
        };
        match e {
            Event::Sent => {
                if let Job::Position(o, x, y) = j {
                    self.positions.insert(o, [x, y]);
                }
            }
            Event::Lighting(l) => self.snap.lighting = Some(l),
            Event::Changed(v) => {
                self.snap.values.extend(v);
            }
            Event::State(s) => {
                self.accept_snapshot(&j, s);
                match j {
                    Job::Action(a) if a == "FactoryReset" || a == "PanelProtect" => {
                        self.positions.clear();
                        self.moving = None;
                        self.online = false;
                        self.connection = "Waiting for monitor…".into();
                        self.next_read = Instant::now()
                            + Duration::from_millis(if a == "FactoryReset" { 1200 } else { 4000 });
                    }
                    Job::Restore(_, name) => self.toast(format!("Applied {name}")),
                    _ => {}
                }
            }
            Event::Captured(profile, snapshot) => {
                self.accept_snapshot(&j, snapshot);
                if let Job::Capture(id, name) = j {
                    let mut lib = self.library.data.clone();
                    lib.check_name(&id, &name)?;
                    let profile = serde_json::to_value(profile)?;
                    if id.is_empty() {
                        lib.presets.push(Preset {
                            id: uuid::Uuid::new_v4().to_string(),
                            name,
                            profile,
                        })
                    } else {
                        lib.presets
                            .iter_mut()
                            .find(|p| p.id == id)
                            .context("Preset no longer available.")?
                            .profile = profile
                    }
                    self.update_lib(lib)?;
                    self.toast("Preset saved")
                }
            }
            Event::Profiles(list, snapshot) => {
                self.accept_snapshot(&j, snapshot);
                self.files.imports.clear();
                self.files.exports = list.into_iter().map(|(p, s)| (p, s, true)).collect()
            }
            Event::Placed(n, total, issue) => {
                self.workspace.feedback = if issue.is_empty() {
                    format!("{n} of {total} windows placed")
                } else {
                    format!("{n} of {total} windows placed\n{issue}")
                };
                self.toast(format!("{n} of {total} windows placed"))
            }
            Event::Key(v) => {
                let press = v && !self.pressed;
                self.pressed = v;
                if press
                    && matches!(j, Job::GKey(revision) if revision == self.key_revision)
                    && self.online
                    && !self.exit
                    && self.prefs.data["GKey"] != "Off"
                    && self.pending.is_empty()
                    && self.drafts.is_empty()
                {
                    return Ok(Some(
                        self.prefs.data["GKey"].as_str().unwrap_or("Off").to_owned(),
                    ));
                }
            }
        }
        Ok(None)
    }
    pub fn targets(&self) -> Vec<(String, String)> {
        let mut out = vec![];
        match self.bind.kind.as_str() {
            "Monitor setting" => {
                if self.online {
                    for p in &DATA.pages {
                        for s in &p.sections {
                            for k in &s.keys {
                                if DATA.limits.contains_key(k) && self.snap.values.contains_key(k) {
                                    out.push((k.clone(), format!("{} · {}", label(k), s.name)))
                                }
                            }
                        }
                    }
                    out.sort_by(|a, b| a.1.cmp(&b.1))
                }
            }
            "Picture mode" => {
                for (f, n) in picture_modes(None) {
                    out.push((
                        format!("{f}:{n}"),
                        format!("{} · {}", label(f), value(f, n)),
                    ))
                }
            }
            "Named preset" => {
                for p in &self.library.data.presets {
                    out.push((p.id.clone(), p.name.clone()))
                }
                out.sort_by_key(|p| p.1.to_lowercase());
            }
            "Saved window layout" => {
                for n in self.layouts.data.keys() {
                    out.push((n.clone(), n.clone()))
                }
                out.sort_by_key(|p| p.1.to_lowercase());
            }
            "Monitor action" => {
                for (k, n) in [
                    ("PIPDisplaySwap", "Swap PIP/PBP video sources"),
                    ("PIPAudioSwap", "Switch PIP/PBP audio source"),
                ] {
                    out.push((k.into(), n.into()))
                }
            }
            "Windows action" => {
                for n in WIN {
                    out.push((n.into(), n.into()))
                }
            }
            _ => {}
        }
        out
    }
    pub fn save_binding(&mut self) -> Result<()> {
        let mut p = self.prefs.data.clone();
        p["GKey"] = json!(self.bind.kind);
        p["GKeyBinding"] = if self.bind.target.is_empty() {
            Value::Null
        } else {
            json!(self.bind)
        };
        self.prefs.set(p)?;
        self.key_revision = self.key_revision.wrapping_add(1);
        self.toast("Macro Key action saved");
        Ok(())
    }
    pub fn trigger(&mut self, action: &str, button: bool) -> Result<()> {
        if button
            && let Ok(Binding {
                kind,
                target,
                value,
            }) = serde_json::from_value::<Binding>(self.prefs.data["GKeyBinding"].clone())
        {
            let k = target.as_str();
            match kind.as_str() {
                "Monitor setting" => {
                    let &[lo, hi] = DATA.limits.get(k).context("Unknown monitor setting.")?;
                    let n = self.current(k).context("Setting unavailable.")?;
                    self.stage(
                        k,
                        value.unwrap_or_else(|| (n + 1..=hi).find(|&v| valid(k, v)).unwrap_or(lo)),
                    )?
                }
                "Picture mode" => {
                    let (f, n) = k.split_once(':').context("Unknown picture mode.")?;
                    self.submit(Job::Mode(f.into(), n.parse()?))?
                }
                "Named preset" => self.apply_preset(k)?,
                "Saved window layout" => {
                    let l = self.layouts.data.get(k).context("Layout unavailable.")?;
                    let assigned = resolve(l, &windows());
                    ensure!(
                        assigned.iter().any(|w| w.id != 0),
                        "Open the layout’s assigned apps first."
                    );
                    self.submit(Job::Layout(Plan {
                        display: l.display.clone(),
                        shape: l.shape.clone(),
                        windows: assigned,
                    }))?
                }
                "Monitor action" => {
                    ensure!(
                        matches!(k, "PIPDisplaySwap" | "PIPAudioSwap"),
                        "Unknown action."
                    );
                    self.submit(Job::Action(target))?
                }
                "Windows action" => {
                    if k == "Toggle Windows HDR" {
                        self.toggle_hdr()?
                    } else {
                        windows_action(k)?
                    }
                }
                "Open an app" => {
                    ensure!(
                        Path::new(k).is_file() && k.to_lowercase().ends_with(".exe"),
                        "The assigned executable is unavailable."
                    );
                    open(k)?
                }
                _ => {}
            }
            return Ok(());
        }
        match action {
            "Toggle Windows HDR" => return self.toggle_hdr(),
            "Cycle picture mode" => {
                let key = self.snap.field()?;
                let current = (key, self.current(key).context("Picture mode unavailable.")?);
                let mut modes = picture_modes(self.snap.hdr);
                modes.find(|&m| m == current);
                let (next, slot) = modes.next().unwrap_or((GAME, 5));
                return self.submit(Job::Mode(next.into(), slot));
            }
            "Switch to HDMI 1" => return self.stage("InputSource", 0),
            "Switch to HDMI 2" => return self.stage("InputSource", 1),
            "Switch to DisplayPort" => return self.stage("InputSource", 2),
            "Switch to USB-C" => return self.stage("InputSource", 3),
            "KVM · Auto" => return self.stage("KVM", 0),
            "KVM · USB upstream" => return self.stage("KVM", 1),
            "KVM · USB-C" => return self.stage("KVM", 2),
            "Use 24.5″ mode" => return self.stage("ScreenSize", 7),
            "Enable DSC" | "Disable DSC" => {
                return self.stage("DSC", i32::from(action == "Enable DSC"));
            }
            _ => {}
        }
        let k = match action {
            "Toggle Smart Crosshair" => "Crosshair",
            "Toggle Optix Scope" => "OptixScope",
            "Toggle HDMI CEC" => "HDMICEC",
            "Cycle scope zoom" => "OptixScopeRatio",
            "Cycle scope size" => "OptixScopeSize",
            "Increase brightness" | "Decrease brightness" => "Brightness",
            "Switch input source" => "InputSource",
            "Toggle refresh rate indicator" => "FPSCounter",
            "Start timer" | "Stop timer" => "GameTimer",
            "Info on screen" => "Information",
            "Toggle PIP" | "Toggle PBP" => "PIPPBPOff",
            _ => return Ok(()),
        };
        if let Some(n) = self.current(k) {
            let v = match k {
                "Brightness" => (n + if action.starts_with("Increase") {
                    1
                } else {
                    -1
                })
                .clamp(0, 100),
                "Crosshair" => {
                    if n == 0 {
                        self.last_crosshair
                    } else {
                        self.last_crosshair = n;
                        0
                    }
                }
                "GameTimer" => i32::from(action == "Start timer"),
                "PIPPBPOff" => {
                    let next = if action == "Toggle PIP" { 1 } else { 2 };
                    if n == next { 0 } else { next }
                }
                _ => (n + 1) % (DATA.limits[k][1] + 1),
            };
            self.stage(k, v)?
        }
        Ok(())
    }
}
