use crate::{
    catalog::{DATA, GROUPS, INDEX},
    desktop::*,
    engine::Job,
    paint::R,
    profile::*,
    state::*,
    view::{Act::*, *},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{path::Path, time::Instant};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
pub const SHOW: u32 = 0x8101;
pub const FLYOUT: u32 = 0x8102;
pub fn signal_ui(s: &State, msg: u32, code: usize) {
    unsafe {
        PostMessageW(s.hwnd, msg, code, 0);
    }
}
fn exe() -> Option<String> {
    rfd::FileDialog::new()
        .add_filter("Windows executable", &["exe"])
        .pick_file()
        .map(|p| p.display().to_string())
}
impl Act {
    pub fn adjust(&self, s: &mut State, value: impl FnOnce(i32, i32, i32) -> i32) -> Result<()> {
        match self {
            Slider(k, lo, hi, n) => s.stage(k, value(*lo, *hi, *n).clamp(*lo, *hi))?,
            Coordinate(o, i, _, _) => {
                let (mut p, lim) = s.coordinates(*o);
                p[*i] = value(0, lim[*i], p[*i]).clamp(0, lim[*i]);
                s.moving = Some((*o, p));
            }
            _ => {}
        }
        Ok(())
    }
}
impl Ui {
    pub fn navigate(&mut self, s: &mut State, i: usize) {
        s.moving = None;
        self.fields.clear();
        self.reset();
        self.anchor.clear();
        self.nav_page = None;
        s.page = i;
        s.editor = None;
        s.recording = None;
        if let Some(g) = GROUPS.iter().position(|g| g.2.contains(&i)) {
            s.groups[g] = true
        }
        if i == 8 {
            s.workspace.refresh()
        }
        if i == 6 {
            s.startup = startup()
        }
    }
    pub fn slide(&mut self, s: &mut State, b: &Spot, x: f32, y: f32) -> Result<()> {
        let r = b.rect;
        match &b.action {
            Scroll(region) => {
                let viewport = self.viewport(*region);
                let (_, max, _) = self.position(*region);
                let v = ((y - viewport.1 - self.thumb_offset) / (viewport.3 - r.3).max(1.))
                    .clamp(0., 1.)
                    * max;
                match region {
                    Region::Sidebar => self.nav = v,
                    Region::Page => self.scroll = v,
                    Region::Menu => {
                        if let Some(p) = &mut self.popup {
                            p.offset = v;
                        }
                    }
                }
            }
            Slider(..) | Coordinate(..) => {
                let u = ((x - r.0 - 9.) / (r.2 - 18.).max(1.)).clamp(0., 1.);
                b.action
                    .adjust(s, |lo, hi, _| lo + ((hi - lo) as f32 * u).round() as i32)?;
            }
            _ => {}
        }
        Ok(())
    }
    pub fn act(&mut self, s: &mut State, a: Act, b: R) -> Result<()> {
        self.dismiss_popup();
        self.stop_scrolling();
        self.tip = None;
        self.focus = None;
        self.selecting = None;
        self.keyboard = None;
        if !matches!(a, Command("close" | "min" | "max")) {
            s.error.clear()
        }
        match a {
            Command(k) => self.command(s, k)?,
            Page(i) => self.navigate(s, i),
            Group(i) => s.groups[i] = !s.groups[i],
            Tab(i) => {
                s.tabs[s.page] = i;
                self.reset()
            }
            Jump(i) => {
                let h = &INDEX[i];
                self.navigate(s, h.page);
                let mut tabs = vec![];
                for sec in &DATA.pages[h.page].sections {
                    if !tabs.contains(&&sec.tab) {
                        tabs.push(&sec.tab)
                    }
                    if sec.tab == h.tab
                        && sec.name == "Timer"
                        && (sec.name == h.anchor
                            || sec
                                .keys
                                .iter()
                                .any(|k| crate::catalog::label(k) == h.anchor))
                    {
                        s.timer = true
                    }
                }
                if let Some(i) = tabs.iter().position(|t| ***t == h.tab) {
                    s.tabs[h.page] = i
                }
                self.anchor = h.anchor.clone();
                self.entered = None;
            }
            Set(k, n) => {
                s.stage(&k, n)?;
                self.animation = Some((k, Instant::now(), n != 0))
            }
            Mode(k, n) => {
                if s.snap.field().ok() != Some(k.as_str()) || s.current(&k) != Some(n) {
                    s.submit(Job::Mode(k, n))?
                }
            }
            Action(k) => {
                if k == "FactoryReset" {
                    ensure!(
                        s.pending.is_empty() && s.drafts.is_empty(),
                        "Wait for the monitor to finish the current change before resetting."
                    )
                }
                if k == "FactoryReset"
                    && !confirm(
                        s.hwnd,
                        "Reset monitor?",
                        "Restore the monitor’s factory settings? Your named presets will stay saved.",
                    )
                {
                    return Ok(());
                }
                if k == "PanelProtect"
                    && !confirm(
                        s.hwnd,
                        "Start Panel Protect?",
                        "The display will be unavailable for several minutes during the maintenance cycle.",
                    )
                {
                    return Ok(());
                }
                s.submit(Job::Action(k.into()))?
            }
            Menu(items, index) => {
                if !items.is_empty() {
                    self.popup = Some(Popup::new(b, self.w, self.h, items, index))
                }
            }
            Input(k) => {
                let mut v = self.get(&k).to_owned();
                if !self.fields.contains_key(&k)
                    && let Some(i) = k
                        .strip_prefix("min")
                        .or_else(|| k.strip_prefix("sec"))
                        .and_then(|i| i.parse::<usize>().ok())
                    && let Some(&n) = s.countdowns().get(i)
                {
                    v = format!("{:02}", if k.starts_with("min") { n / 60 } else { n % 60 });
                }
                self.edit(&k, v)
            }
            Select(k, i) => self.select(s, k, i)?,
            Preset(k, id) => {
                let p = s.library.data.get(&id)?;
                match k {
                    "rename" => {
                        self.anchor = "Name editor".into();
                        self.edit("name", p.name.clone());
                        self.mark = 0;
                        s.editor = Some(id)
                    }
                    "manage" => s.manage = if s.manage == id { String::new() } else { id },
                    "apply" => s.apply_preset(&id)?,
                    "capture" => s.submit(Job::Capture(id, p.name.clone()))?,
                    "delete" => {
                        if confirm(
                            s.hwnd,
                            "Delete preset?",
                            &format!("Delete {} and its app links?", p.name),
                        ) {
                            let mut lib = s.library.data.clone();
                            lib.preset_links.retain(|_, v| *v != id);
                            lib.presets.retain(|v| v.id != id);
                            s.update_lib(lib)?;
                            if s.editor.as_ref() == Some(&id) {
                                s.editor = None
                            }
                        }
                    }
                    "link" => {
                        s.link_id = id;
                        s.running = windows()
                            .into_iter()
                            .map(|w| w.path)
                            .filter(|p| p.to_ascii_lowercase().ends_with(".exe"))
                            .collect();
                        s.running
                            .sort_by_key(|p| (file_name(p).to_lowercase(), p.to_lowercase()));
                        s.running.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
                        let list = options(
                            "link",
                            std::iter::once("Browse for an EXE…".to_owned())
                                .chain(s.running.iter().map(|p| file_name(p).to_string())),
                        );
                        self.popup = Some(Popup::new(b, self.w, self.h, list, 0))
                    }
                    _ => {}
                }
            }
            Unlink(path) => {
                let mut lib = s.library.data.clone();
                lib.preset_links.remove(&path);
                s.update_lib(lib)?
            }
            Info(text) => self.tip = Some((b, text)),
            _ => {}
        }
        Ok(())
    }
    fn select(&mut self, s: &mut State, k: &str, i: usize) -> Result<()> {
        let ws = &mut s.workspace;
        match k {
            "led" | "effect" => {
                ensure!(
                    s.current("MysticLight") == Some(1),
                    "Turn on RGB lighting first."
                );
                let mut l = s.lights().context("Refresh to read the rear LEDs.")?;
                if k == "led" {
                    l.pick(s.hwnd, i)?
                } else {
                    l.effect = crate::lighting::EFFECTS
                        .get(i)
                        .context("Invalid effect.")?
                        .0
                }
                if Some(l) != s.lights() {
                    s.submit(Job::Lighting(l))?;
                }
            }
            "countdown" => {
                let mut times = s.countdowns();
                let n = times.get_mut(i).context("Choose a timer.")?;
                let number = |unit, default| -> Result<u16> {
                    self.fields
                        .get(&format!("{unit}{i}"))
                        .map_or(Ok(default), |v| {
                            v.parse().context("Enter minutes and seconds.")
                        })
                };
                let min = number("min", *n / 60)?;
                let sec = number("sec", *n % 60)?;
                ensure!(
                    min <= 99 && sec < 60 && min + sec > 0,
                    "Enter a time between 00:01 and 99:59."
                );
                *n = min * 60 + sec;
                let mut p = s.prefs.data.clone();
                p["Countdowns"] = json!(times);
                s.prefs.set(p)?;
                s.submit(Job::Timer(i as i32 + 1, times))?;
                self.fields.remove(&format!("min{i}"));
                self.fields.remove(&format!("sec{i}"));
            }
            "shape" => {
                let zone = ws.zone;
                ws.resize(i);
                ws.zone = zone.min(ws.assigned.len() - 1)
            }
            "zone" => ws.zone = i,
            "display" => ws.target = i,
            "project" => ws.projection = Some(i),
            "window" => {
                let item = if i == 0 {
                    Window::default()
                } else {
                    ws.open
                        .get(i - 1)
                        .context("Refresh the window list.")?
                        .clone()
                };
                if item.id != 0 {
                    for w in &mut ws.assigned {
                        if w.id == item.id {
                            *w = Window::default()
                        }
                    }
                }
                ws.assigned[ws.zone] = item
            }
            "layout" => {
                ws.selected = s
                    .layouts
                    .data
                    .keys()
                    .nth(i)
                    .context("Layout changed.")?
                    .clone()
            }
            "gkey" => {
                let kind = *GKEY.get(i).context("Unknown Macro Key action.")?;
                s.bind = serde_json::from_value::<Binding>(s.prefs.data["GKeyBinding"].clone())
                    .ok()
                    .filter(|b| b.kind == kind)
                    .unwrap_or_else(|| Binding {
                        kind: kind.into(),
                        ..Default::default()
                    });
                if i == 0 || i >= 8 {
                    s.save_binding()?
                }
            }
            "target" => {
                s.bind.target = s.targets().get(i).context("Target unavailable.")?.0.clone();
                s.bind.value =
                    serde_json::from_value::<Binding>(s.prefs.data["GKeyBinding"].clone())
                        .ok()
                        .filter(|b| b.kind == s.bind.kind && b.target == s.bind.target)
                        .and_then(|b| b.value)
            }
            "gvalue" => {
                s.bind.value = if i == 0 {
                    None
                } else {
                    let &[lo, hi] = DATA
                        .limits
                        .get(&s.bind.target)
                        .context("Target unavailable.")?;
                    ensure!(i <= (hi - lo + 1) as usize, "Value unavailable.");
                    Some(
                        (lo..=hi)
                            .filter(|&n| crate::protocol::valid(&s.bind.target, n))
                            .nth(i - 1)
                            .context("Invalid value.")?,
                    )
                }
            }
            "record" => s.recording = Some(i),
            "unregister" => s.shortcut(i, Value::Null)?,
            "export" => {
                let x = s.files.exports.get_mut(i).context("Profiles changed.")?;
                x.2 = !x.2
            }
            "import" => s.files.index = i,
            "link" => {
                let Some(path) = (if i == 0 {
                    exe()
                } else {
                    s.running.get(i - 1).cloned()
                }) else {
                    return Ok(());
                };
                ensure!(
                    path.to_ascii_lowercase().ends_with(".exe") && Path::new(&path).is_file(),
                    "Choose a Windows executable."
                );
                let mut lib = s.library.data.clone();
                let id = s.link_id.clone();
                let p = lib.get(&id)?;
                if let Some((_, prev)) = lib
                    .preset_links
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(&path))
                    && *prev != id
                    && !confirm(
                        s.hwnd,
                        "Change app link",
                        &format!(
                            "Link {} to {} instead of {}?",
                            file_name(&path),
                            p.name,
                            lib.get(prev)?.name
                        ),
                    )
                {
                    return Ok(());
                }
                lib.preset_links
                    .retain(|k, _| !k.eq_ignore_ascii_case(&path));
                lib.preset_links.insert(path.clone(), id.clone());
                s.update_lib(lib)?;
                s.manage = id;
                s.toast(format!("Linked {}", file_name(&path)))
            }
            _ => {}
        }
        Ok(())
    }
    fn command(&mut self, s: &mut State, k: &str) -> Result<()> {
        let ws = &mut s.workspace;
        match k {
            "show" => signal_ui(s, SHOW, 0),
            "min" => signal_ui(s, WM_SYSCOMMAND, SC_MINIMIZE as _),
            "max" => signal_ui(
                s,
                WM_SYSCOMMAND,
                if self.zoomed { SC_RESTORE } else { SC_MAXIMIZE } as _,
            ),
            "close" => signal_ui(s, WM_CLOSE, 0),
            "focus" => self.edit("search", self.get("search").into()),
            "clear" => {
                self.reset();
                self.edit("search", String::new())
            }
            "windows_hdr" => {
                s.toggle_hdr()?;
                self.animation = Some((
                    "windows_hdr".into(),
                    Instant::now(),
                    s.windows_hdr.unwrap_or(false),
                ));
            }
            "shortcuts_enabled" => {
                s.toggle_shortcuts()?;
                self.animation = Some((k.into(), Instant::now(), s.shortcuts_enabled()));
            }
            "repo" => open(&crate::update::url(""))?,
            "update" => open(&crate::update::url("/releases/latest"))?,
            "startup_apps" => open("ms-settings:startupapps")?,
            "startup" => {
                if s.startup.1 {
                    open("ms-settings:startupapps")?
                } else {
                    set_startup(!s.startup.0)?;
                    s.startup = startup();
                    self.animation = Some(("startup".into(), Instant::now(), s.startup.0))
                }
            }
            "serial" => {
                let value = serial()?;
                copy(s.hwnd, &value)?;
                s.serial = Some((value, Instant::now()))
            }
            "refresh" => s.refresh(),
            "timer" => s.timer = !s.timer,
            "reported" => s.reported = !s.reported,
            "review" => s.review = !s.review,
            "navi" => s.submit(Job::Write(
                [
                    ("NaviKeyUp", 2),
                    ("NaviKeyDown", 3),
                    ("NaviKeyLeft", 11),
                    ("NaviKeyRight", 5),
                ]
                .into_iter()
                .map(|(k, v)| (k.into(), v))
                .collect(),
            ))?,
            "windows" => ws.refresh(),
            "clear_windows" => ws.assigned.fill(Window::default()),
            "fill" => {
                ws.refresh();
                let d = ws
                    .screens
                    .get(ws.target)
                    .context("Choose a target display.")?;
                let old = ws.assigned.iter().filter(|w| w.id != 0).count();
                fill(&mut ws.assigned, &LAYOUTS[ws.shape], d, ws.open.clone());
                ws.feedback = if ws.assigned.iter().filter(|w| w.id != 0).count() > old {
                    "Review the assignments, then choose Apply layout."
                } else {
                    "No additional windows available."
                }
                .into()
            }
            "place" => {
                let plan = ws.plan()?;
                ws.feedback.clear();
                s.submit(Job::Layout(plan))?
            }
            "project" => project(ws.projection.context("Choose a projection mode.")? as i32)?,
            "display_settings" => open("ms-settings:display")?,
            "save_layout" | "new" => {
                s.editor = Some(if k == "new" {
                    String::new()
                } else {
                    "layout".into()
                });
                self.anchor = "Name editor".into();
                self.edit("name", String::new())
            }
            "save" => {
                let name = self.get("name").trim().to_string();
                let id = s.editor.clone().context("Name unavailable.")?;
                ensure!(
                    !name.is_empty() && name.chars().count() <= 64,
                    "Enter a name of up to 64 characters."
                );
                if id == "layout" {
                    ws.plan()?;
                    let mut list = s.layouts.data.clone();
                    ensure!(
                        !list.keys().any(|k| k.to_lowercase() == name.to_lowercase()),
                        "Choose a unique layout name."
                    );
                    ensure!(
                        ws.assigned.iter().all(|w| w.id == 0 || !w.path.is_empty()),
                        "Refresh windows and choose the unavailable app again."
                    );
                    let display = ws
                        .screens
                        .get(ws.target)
                        .context("Select a display.")?
                        .name
                        .clone();
                    list.insert(
                        name.clone(),
                        Saved {
                            display,
                            shape: LAYOUTS[ws.shape].name.clone(),
                            apps: ws
                                .assigned
                                .iter()
                                .map(|w| (w.id != 0).then(|| w.path.clone()))
                                .collect(),
                            vendor_order: true,
                        },
                    );
                    s.layouts.set(list)?;
                    ws.selected = name;
                    s.editor = None;
                    s.toast("Layout saved")
                } else {
                    s.library.data.check_name(&id, &name)?;
                    if id.is_empty() {
                        s.submit(Job::Capture(id, name))?;
                        s.editor = None
                    } else {
                        let mut lib = s.library.data.clone();
                        lib.presets
                            .iter_mut()
                            .find(|v| v.id == id)
                            .context("Preset no longer available.")?
                            .name = name;
                        s.update_lib(lib)?;
                        s.editor = None;
                        s.toast("Preset renamed")
                    }
                }
            }
            "cancel" => s.editor = None,
            "delete_layout" => {
                if confirm(
                    s.hwnd,
                    "Delete layout?",
                    &format!("Delete {}?", ws.selected),
                ) {
                    let mut list = s.layouts.data.clone();
                    list.remove(&ws.selected);
                    s.layouts.set(list)?;
                    ws.selected.clear()
                }
            }
            "load_layout" => {
                let l = s
                    .layouts
                    .data
                    .get(&ws.selected)
                    .context("Choose a layout.")?;
                ws.refresh();
                ws.resize(
                    LAYOUTS
                        .iter()
                        .position(|v| v.name == l.shape)
                        .context("Layout unavailable.")?,
                );
                ws.assigned = resolve(l, &ws.open);
                ws.target = ws
                    .screens
                    .iter()
                    .position(|d| d.name == l.display)
                    .unwrap_or(usize::MAX);
                let missing = l.apps.iter().flatten().count()
                    - ws.assigned.iter().filter(|w| w.id != 0).count();
                ws.feedback = format!("Loaded {}.", ws.selected);
                if missing > 0 {
                    ws.feedback += &format!(" {missing} assigned windows unavailable.")
                }
                if ws.target == usize::MAX {
                    ws.feedback += " Choose a target display."
                }
            }
            "save_action" => s.save_binding()?,
            "choose_app" => {
                if let Some(path) = exe() {
                    ensure!(
                        path.to_lowercase().ends_with(".exe"),
                        "Choose a Windows executable."
                    );
                    s.bind.target = path;
                    s.save_binding()?
                }
            }
            "export" => s.submit(Job::Export)?,
            "import" => {
                if let Some(p) = rfd::FileDialog::new()
                    .add_filter("Picture profiles", &["json"])
                    .pick_file()
                {
                    let list = import_file(&p)?;
                    s.files.index = list.iter().position(|v| s.compatible(v)).unwrap_or(0);
                    s.files.imports = list;
                    s.files.exports.clear();
                    s.review = false;
                    self.anchor = "Review profile".into()
                }
            }
            "restore" => {
                let v = s
                    .files
                    .imports
                    .get(s.files.index)
                    .context("Choose a picture profile.")?
                    .clone();
                ensure!(s.compatible(&v), "Switch to the matching signal first.");
                s.submit(Job::Restore(v.clone(), title(&v)))?;
                s.files.imports.clear()
            }
            "all" => {
                let all = s
                    .files
                    .exports
                    .iter()
                    .all(|(_, v, c)| *v == "Unreadable" || *c);
                for (_, v, c) in &mut s.files.exports {
                    *c = !all && *v != "Unreadable"
                }
            }
            "cancel_file" => {
                s.files.exports.clear();
                s.files.imports.clear()
            }
            "save_file" => {
                let list: Vec<_> = s
                    .files
                    .exports
                    .iter()
                    .filter(|v| v.2)
                    .map(|v| &v.0)
                    .collect();
                ensure!(!list.is_empty(), "Select at least one profile.");
                if let Some(p) = rfd::FileDialog::new()
                    .add_filter("Picture profiles", &["json"])
                    .set_file_name("Monitor profiles.json")
                    .save_file()
                {
                    save(&p, &json!({"format":"qrx-profiles-v1","profiles":list}))?;
                    s.files.exports.clear();
                    s.toast("Picture profiles exported")
                }
            }
            _ => {}
        }
        Ok(())
    }
}
