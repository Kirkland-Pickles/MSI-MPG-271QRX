#![windows_subsystem = "windows"]
mod actions;
mod catalog;
mod composition;
mod ddc;
mod desktop;
mod engine;
mod input;
mod library;
mod lighting;
mod pages;
mod paint;
mod profile;
mod protocol;
mod state;
#[cfg(test)]
mod tests;
mod update;
mod usb;
mod view;
use crate::{
    actions::*,
    engine::Event,
    paint::{Canvas, Theme},
    state::State,
    usb::wide,
    view::Ui,
};
use anyhow::{Result, ensure};
use std::{
    cell::RefCell,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    System::{Com::*, LibraryLoader::GetModuleHandleW, Threading::*},
    UI::{HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
};
const NAME: &str = "Open Gaming Control";
const MAIN_STYLE: u32 = WS_POPUP | WS_THICKFRAME | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX;
const CALLBACK: u32 = 0x8103;
const ENGINE: u32 = 0x8100;
const UPDATE_AVAILABLE: u32 = 0x8105;
const FRAME: u32 = 0x8104;
struct FrameClock {
    request: std::sync::mpsc::SyncSender<()>,
    waiting: Option<Instant>,
}
impl FrameClock {
    fn new(hwnd: HWND) -> Self {
        let (request, rx) = std::sync::mpsc::sync_channel(1);
        let window = hwnd as isize;
        std::thread::spawn(move || {
            while rx.recv().is_ok() {
                let start = Instant::now();
                if unsafe { DwmFlush() } < 0 {
                    std::thread::sleep(Duration::from_millis(16));
                } else if start.elapsed() < Duration::from_millis(1) {
                    std::thread::sleep(Duration::from_millis(3));
                }
                if unsafe { PostMessageW(window as _, FRAME, 0, 0) } == 0 {
                    break;
                }
            }
        });
        Self {
            request,
            waiting: None,
        }
    }
    fn schedule(&mut self) {
        if self.waiting.is_none() && self.request.try_send(()).is_ok() {
            self.waiting = Some(Instant::now());
        }
    }
}
fn wheel_lines() -> Option<u32> {
    let mut lines = 0u32;
    (unsafe { SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, (&raw mut lines).cast(), 0) } != 0)
        .then_some(lines)
}
fn reduced_motion() -> bool {
    let mut enabled = 1i32;
    unsafe {
        SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut enabled).cast(), 0);
    }
    enabled == 0
}
struct Surface {
    hwnd: HWND,
    c: Option<Canvas>,
    u: Ui,
    quick: bool,
}
impl Surface {
    fn new(hwnd: HWND, quick: bool) -> Self {
        style(hwnd, Theme::system());
        Self {
            hwnd,
            c: None,
            u: Ui {
                reduced_motion: reduced_motion(),
                wheel_lines: wheel_lines(),
                pointer: (-1., -1.),
                ..Default::default()
            },
            quick,
        }
    }
    fn paint(&mut self, s: &State) -> Result<()> {
        let mut r = RECT::default();
        unsafe {
            GetClientRect(self.hwnd, &mut r);
            self.u.zoomed = IsZoomed(self.hwnd) != 0
        }
        if r.right <= 0 || r.bottom <= 0 {
            return Ok(());
        }
        let dpi = scale(self.hwnd);
        self.u.advance(Instant::now());
        self.u.w = r.right as f32 / dpi;
        self.u.h = r.bottom as f32 / dpi;
        if self.c.is_none() {
            self.c = Some(if self.quick {
                Canvas::new(self.hwnd, false)?
            } else {
                Canvas::main(self.hwnd)?
            })
        }
        let c = self.c.as_mut().unwrap();
        for _ in 0..2 {
            c.render(s, &mut self.u, self.quick, r.right as _, r.bottom as _, dpi)?;
            self.u.anchor.clear();
            let y = self
                .u
                .jump
                .take()
                .unwrap_or(self.u.scroll)
                .clamp(0., self.u.max);
            let nav = self
                .u
                .nav_jump
                .take()
                .unwrap_or(self.u.nav)
                .clamp(0., self.u.nav_max);
            if self.u.scroll == y && self.u.nav == nav {
                break;
            }
            self.u.stop_scrolling();
            self.u.scroll = y;
            self.u.nav = nav
        }
        Ok(())
    }
    fn visible(&self) -> bool {
        unsafe { IsWindowVisible(self.hwnd) != 0 && IsIconic(self.hwnd) == 0 }
    }
    fn update(&self) {
        if self.visible() {
            unsafe {
                InvalidateRect(self.hwnd, null(), 0);
            }
        }
    }
}
struct App {
    state: State,
    main: Surface,
    flyout: Surface,
    taskbar: u32,
    blink: Instant,
    icon: bool,
    timer_ms: u32,
    frames: FrameClock,
}
thread_local! {static APP:RefCell<Option<App>>=const{RefCell::new(None)};}
fn scale(h: HWND) -> f32 {
    unsafe { (GetDpiForWindow(h) as f32 / 96.).max(1.) }
}
fn app_icon(dark: bool, size: i32) -> HICON {
    unsafe {
        LoadImageW(
            GetModuleHandleW(null()),
            if dark { 1 } else { 2 } as _,
            IMAGE_ICON,
            size,
            size,
            LR_SHARED,
        )
    }
}
fn style(h: HWND, t: Theme) {
    unsafe {
        let dark = t.dark as i32;
        DwmSetWindowAttribute(
            h,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            (&raw const dark).cast(),
            4,
        );
        let dpi = GetDpiForWindow(h);
        for (kind, metric) in [(ICON_SMALL, SM_CXSMICON), (ICON_BIG, SM_CXICON)] {
            let icon = app_icon(t.dark, GetSystemMetricsForDpi(metric, dpi));
            SendMessageW(h, WM_SETICON, kind as _, icon as _);
        }
    }
}
fn notify(h: HWND, op: u32) -> bool {
    unsafe {
        let light = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
            .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
            .and_then(|k| k.get_value::<u32, _>("SystemUsesLightTheme"))
            .unwrap_or(0)
            != 0;
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as _,
            hWnd: h,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: CALLBACK,
            hIcon: app_icon(
                !light,
                GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem()),
            ),
            ..Default::default()
        };
        let tip = wide(NAME);
        data.szTip[..tip.len()].copy_from_slice(&tip);
        Shell_NotifyIconW(op, &data) != 0
    }
}
fn show(s: &State) {
    unsafe {
        ShowWindow(s.tray, SW_HIDE);
        ShowWindow(
            s.hwnd,
            if IsIconic(s.hwnd) != 0 {
                SW_RESTORE
            } else {
                SW_SHOW
            },
        );
        SetForegroundWindow(s.hwnd);
        InvalidateRect(s.hwnd, null(), 0);
    }
}
fn quick(s: &State, toggle: bool) {
    unsafe {
        let h = s.tray;
        if toggle && IsWindowVisible(h) != 0 {
            ShowWindow(h, SW_HIDE);
            return;
        }
        let mut pt = POINT::default();
        GetCursorPos(&mut pt);
        let mut m = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as _,
            ..Default::default()
        };
        GetMonitorInfoW(MonitorFromPoint(pt, 2), &mut m);
        let a = m.rcWork;
        let dpi = scale(h);
        let w = (350. * dpi) as i32;
        let height = (if s.snap.values.is_empty() { 190. } else { 217. } * dpi) as i32;
        let x = (pt.x - w / 2).min(a.right - w - 10).max(a.left + 8);
        let y = if pt.y < a.top {
            a.top + 8
        } else {
            (a.bottom - height - 8).max(a.top + 8)
        };
        SetWindowPos(h, HWND_TOPMOST, x, y, w, height, SWP_SHOWWINDOW);
        SetForegroundWindow(h);
        InvalidateRect(h, null(), 0);
    }
}
fn menu(s: &mut State) {
    unsafe {
        ShowWindow(s.tray, SW_HIDE);
        let m = CreatePopupMenu();
        AppendMenuW(m, MF_STRING, 1, wide("Open settings").as_ptr());
        AppendMenuW(m, MF_STRING, 2, wide("Exit").as_ptr());
        let mut pt = POINT::default();
        GetCursorPos(&mut pt);
        SetForegroundWindow(s.hwnd);
        let choice = TrackPopupMenu(
            m,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
            pt.x,
            pt.y,
            0,
            s.hwnd,
            null(),
        );
        DestroyMenu(m);
        PostMessageW(s.hwnd, WM_NULL, 0, 0);
        if choice == 1 {
            show(s)
        } else if choice == 2 {
            s.flush();
            s.exit = true
        }
    }
}
impl App {
    fn trigger(&mut self, a: &str, key: bool) -> Result<()> {
        let s = &mut self.state;
        match a {
            "Open settings" => show(s),
            "Open window layouts" => {
                self.main.u.navigate(s, 8);
                show(s)
            }
            "Open quick access" => quick(s, true),
            _ => s.trigger(a, key)?,
        }
        Ok(())
    }
    fn events(&mut self) -> Result<bool> {
        let mut redraw = false;
        loop {
            let event = match self.state.engine.rx.try_recv() {
                Ok(event) => event,
                Err(std::sync::mpsc::TryRecvError::Disconnected)
                    if !self.state.pending.is_empty() =>
                {
                    self.state.worker_stopped();
                    return Ok(true);
                }
                Err(_) => break,
            };
            redraw |= !matches!(event, Ok(Event::Key(_)));
            let s = &mut self.state;
            if let Some(j) = s.pending.pop_front() {
                let was = s.online;
                if matches!(
                    j,
                    engine::Job::Refresh | engine::Job::Mode(..) | engine::Job::Restore(..)
                ) {
                    self.main
                        .u
                        .fields
                        .retain(|k, _| k == "search" || k == "name");
                    if was && !matches!(s.page, 8 | 9) {
                        self.main.u.dismiss_popup();
                    }
                    if self
                        .main
                        .u
                        .focus
                        .as_ref()
                        .is_some_and(|k| !self.main.u.fields.contains_key(k))
                    {
                        self.main.u.focus = None
                    }
                }
                if matches!(event, Ok(Event::Profiles(..))) {
                    self.main.u.anchor = "Choose profiles to export".into()
                }
                match s.finish(j, event) {
                    Ok(Some(a)) => {
                        self.trigger(&a, true)?;
                        redraw = true;
                    }
                    Ok(None) => {}
                    Err(e) => self.state.error = e.to_string(),
                }
                if was != self.state.online {
                    self.main.u.invalidate();
                    self.flyout.u.invalidate();
                    if unsafe { IsWindowVisible(self.state.tray) } != 0 {
                        quick(&self.state, false)
                    }
                }
            }
        }
        Ok(redraw)
    }
    fn sync_timer(&mut self) {
        let s = &self.state;
        let fast = s.exit
            || s.flush_at.is_some()
            || s.serial.is_some()
            || self.frames.waiting.is_some()
            || [&self.main.u, &self.flyout.u]
                .iter()
                .any(|u| u.composited || u.animating() || u.hover_due || u.focus.is_some());
        let ms = if fast {
            35
        } else if !s.pending.is_empty()
            || s.until.is_some()
            || !s.library.data.preset_links.is_empty()
            || s.prefs.data["GKey"] != "Off"
            || (!s.online && (self.main.visible() || self.flyout.visible()))
        {
            200
        } else {
            0
        };
        if ms != self.timer_ms {
            if ms == 0 {
                unsafe {
                    KillTimer(s.hwnd, 1);
                }
            } else if unsafe { SetTimer(s.hwnd, 1, ms, None) } == 0 {
                return;
            }
            self.timer_ms = ms;
        }
    }
    fn tick(&mut self) -> Result<bool> {
        let mut redraw = self.events()?;
        let s = &mut self.state;
        let now = Instant::now();
        if s.exit {
            if s.pending.is_empty() {
                let _ = s.remember();
                unsafe { PostQuitMessage(0) }
            }
            return Ok(false);
        }
        if self
            .frames
            .waiting
            .is_some_and(|at| at.elapsed() > Duration::from_millis(80))
        {
            self.frames.waiting = None;
            redraw |= self.main.u.animating() || self.flyout.u.animating();
        }
        if s.flush_at.is_some_and(|v| now >= v)
            && self.main.u.drag.is_none()
            && self.flyout.u.drag.is_none()
        {
            s.flush();
            redraw = true
        }
        if let Some((_, start)) = &s.serial {
            if start.elapsed() >= Duration::from_millis(2500) {
                s.serial = None;
                redraw = true;
            } else if self.main.u.copied && start.elapsed() >= Duration::from_millis(900) {
                redraw = true;
            }
        }
        if s.until.is_some_and(|v| now >= v) {
            s.notice.clear();
            s.until = None;
            redraw = true
        }
        let blink = now >= self.blink;
        if blink {
            self.blink = now + Duration::from_millis(500)
        }
        for surface in [&mut self.main, &mut self.flyout] {
            if !surface.visible() {
                continue;
            }
            let u = &mut surface.u;
            redraw |= u.settle(now);
            if blink && u.focus.is_some() {
                u.blink = !u.blink;
                redraw = true
            }
            if u.hover_due && u.hover_time.is_some_and(|t| t.elapsed().as_millis() > 500) {
                u.hover_due = false;
                redraw |= u.hit_at(u.pointer).is_some();
            }
        }
        if s.pending.is_empty() && s.drafts.is_empty() {
            let key = s.prefs.data["GKey"] != "Off";
            let linked = !s.library.data.preset_links.is_empty();
            if !s.online
                && now >= s.next_read
                && (linked
                    || key
                    || unsafe { IsWindowVisible(s.hwnd) != 0 || IsWindowVisible(s.tray) != 0 })
                && (s.snap.values.is_empty() || usb::connected())
            {
                s.refresh()
            }
            if s.online && linked && now >= s.next_link {
                s.next_link = now + Duration::from_millis(400);
                redraw |= s.poll_links()?
            }
            if s.online && key && s.pending.is_empty() && now >= s.next_key {
                s.next_key = now + Duration::from_secs(1);
                redraw |= !s.queue(engine::Job::GKey(s.key_revision));
            }
        }
        Ok(redraw)
    }
    fn handle(&mut self, h: HWND, msg: u32, w: usize, l: isize) -> Result<bool> {
        unsafe {
            let tray = h == self.state.tray;
            match msg {
                FRAME => {
                    self.frames.waiting = None;
                    for surface in [&self.main, &self.flyout] {
                        if surface.u.animating() && !surface.u.composited {
                            surface.update();
                        }
                    }
                    return Ok(false);
                }
                WM_TIMER if !tray && w == 1 => return self.tick(),
                ENGINE => return self.events(),
                UPDATE_AVAILABLE => self.state.update = true,
                SHOW => {
                    show(&self.state);
                    if !self.state.online && self.state.drafts.is_empty() {
                        self.state.refresh();
                    }
                }
                FLYOUT => quick(&self.state, true),
                CALLBACK => match l as u32 {
                    WM_LBUTTONUP => {
                        quick(&self.state, true);
                        self.state.refresh()
                    }
                    WM_RBUTTONUP => menu(&mut self.state),
                    _ => {}
                },
                WM_HOTKEY
                    if (1..=desktop::ACTIONS.len()).contains(&w)
                        && self.state.registered[w - 1] =>
                {
                    self.trigger(desktop::ACTIONS[w - 1].1, false)?
                }
                WM_CLOSE | WM_ACTIVATE if msg == WM_CLOSE || w & 0xffff == 0 => {
                    let surface = if tray {
                        &mut self.flyout
                    } else {
                        &mut self.main
                    };
                    surface.u.advance(Instant::now());
                    surface.u.invalidate();
                    self.state.serial = None;
                    self.state.recording = None;
                    if msg == WM_CLOSE {
                        self.state.flush();
                        if let Err(err) = self.state.remember() {
                            self.state.error = err.to_string()
                        }
                        if !self.icon && !tray {
                            self.state.exit = true;
                            return Ok(false);
                        }
                    }
                    self.state.moving = None;
                    if tray || msg == WM_CLOSE {
                        ShowWindow(h, SW_HIDE);
                        if let Some(canvas) = &mut surface.c {
                            canvas.hide();
                        }
                    }
                }
                WM_NCLBUTTONDOWN => {
                    self.main.u.dismiss_popup();
                    self.main.u.tip = None;
                }
                WM_SETTINGCHANGE
                | WM_THEMECHANGED
                | WM_SYSCOLORCHANGE
                | WM_DWMCOLORIZATIONCOLORCHANGED => {
                    if tray {
                        return Ok(false);
                    }
                    let theme = Theme::system();
                    let lines = wheel_lines();
                    let reduced = reduced_motion();
                    for v in [&mut self.main, &mut self.flyout] {
                        if let Some(c) = &mut v.c {
                            if c.theme.contrast() != theme.contrast() {
                                v.c = None;
                            } else {
                                c.theme = theme;
                            }
                        }
                        v.u.wheel_lines = lines;
                        v.u.reduced_motion = reduced;
                        if reduced {
                            v.u.stop_scrolling();
                        }
                        style(v.hwnd, theme)
                    }
                    notify(self.state.hwnd, NIM_MODIFY);
                    self.state.startup = desktop::startup()
                }
                WM_POWERBROADCAST | WM_DEVICECHANGE | WM_DISPLAYCHANGE => {
                    if tray || (msg == WM_DEVICECHANGE && !matches!(w, 7 | 0x8000 | 0x8004)) {
                        return Ok(false);
                    }
                    if msg == WM_POWERBROADCAST {
                        if !matches!(
                            w as u32,
                            PBT_APMSUSPEND | PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMECRITICAL
                        ) {
                            return Ok(false);
                        }
                        self.main.u.invalidate();
                        self.flyout.u.invalidate();
                        self.state.recording = None;
                        self.state.key_revision = self.state.key_revision.wrapping_add(1);
                    }
                    if self.state.page == 8 || msg == WM_DISPLAYCHANGE {
                        self.main.u.dismiss_popup();
                    }
                    if msg == WM_DISPLAYCHANGE {
                        self.main.u.advance(Instant::now());
                        self.main.u.stop_scrolling();
                    }
                    self.state.serial = None;
                    if msg == WM_POWERBROADCAST && w as u32 == PBT_APMSUSPEND {
                        return Ok(true);
                    }
                    if self.state.drafts.is_empty() {
                        self.state.refresh();
                    }
                    if self.state.page == 8 {
                        self.state.workspace.refresh()
                    }
                }
                WM_DPICHANGED => {
                    style(h, Theme::system());
                    let ui = if tray {
                        &mut self.flyout.u
                    } else {
                        &mut self.main.u
                    };
                    ui.invalidate();
                    let r = *(l as *const RECT);
                    SetWindowPos(
                        h,
                        null_mut(),
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                _ if msg == self.taskbar => self.icon = notify(self.state.hwnd, NIM_ADD),
                _ => {
                    let v = if tray {
                        &mut self.flyout
                    } else {
                        &mut self.main
                    };
                    if v.u.composited
                        && matches!(
                            msg,
                            WM_LBUTTONDOWN | WM_KEYDOWN | WM_MOUSEMOVE | WM_SYSKEYDOWN
                        )
                    {
                        v.u.advance(Instant::now());
                        if msg == WM_MOUSEMOVE && v.u.scrolling() {
                            v.u.pointer = (
                                l as i16 as f32 / scale(h),
                                (l >> 16) as i16 as f32 / scale(h),
                            );
                            return Ok(false);
                        }
                        v.u.stop_scrolling();
                        v.paint(&self.state)?;
                    }
                    let u = &mut v.u;
                    let s = &mut self.state;
                    let x = l as i16 as f32 / scale(h);
                    let y = (l >> 16) as i16 as f32 / scale(h);
                    match msg {
                        WM_PRINTCLIENT | WM_PRINT => {
                            if msg == WM_PRINTCLIENT || l & PRF_CLIENT as isize != 0 {
                                let mut rect = RECT::default();
                                GetClientRect(h, &mut rect);
                                let dpi = scale(h);
                                let mut snapshot = u.clone();
                                snapshot.advance(Instant::now());
                                snapshot.w = rect.right as f32 / dpi;
                                snapshot.h = rect.bottom as f32 / dpi;
                                snapshot.zoomed = IsZoomed(h) != 0;
                                paint::print_client(
                                    w as _,
                                    rect.right,
                                    rect.bottom,
                                    dpi,
                                    tray,
                                    s,
                                    &mut snapshot,
                                )?;
                            }
                            return Ok(false);
                        }
                        WM_PAINT => {
                            let mut ps = PAINTSTRUCT::default();
                            BeginPaint(h, &mut ps);
                            if IsWindowVisible(h) == 0 || IsIconic(h) != 0 {
                                EndPaint(h, &ps);
                                return Ok(false);
                            }
                            let result = v
                                .paint(s)
                                .or_else(|_| {
                                    v.c = None;
                                    v.paint(s)
                                })
                                .or_else(|_| {
                                    v.c = None;
                                    v.c = Some(Canvas::new(h, true)?);
                                    v.paint(s)
                                });
                            EndPaint(h, &ps);
                            if let Err(error) = result {
                                v.c = None;
                                s.error = format!("Could not redraw this window. {error}");
                                return Ok(false);
                            }
                            if v.u.animating() && !v.u.composited {
                                self.frames.schedule();
                            }
                            return Ok(false);
                        }
                        WM_SIZE => {
                            if u.drag.as_ref().is_some_and(view::Spot::is_placement) {
                                u.drag = None;
                                s.moving = None;
                            }
                            if w as u32 == SIZE_MINIMIZED {
                                u.invalidate();
                                s.serial = None;
                            }
                            u.advance(Instant::now());
                            u.stop_scrolling();
                            u.popup = None;
                            u.tip = None
                        }
                        WM_MOUSEMOVE => {
                            let mut tr = TRACKMOUSEEVENT {
                                cbSize: size_of::<TRACKMOUSEEVENT>() as _,
                                dwFlags: TME_LEAVE,
                                hwndTrack: h,
                                dwHoverTime: 0,
                            };
                            TrackMouseEvent(&mut tr);
                            let hit = if u.drag.is_none() {
                                u.hit_at((x, y))
                            } else {
                                None
                            };
                            let target = u.drag.as_ref().or_else(|| hit.map(|i| &u.spots[i]));
                            if target.is_some_and(view::Spot::is_placement) {
                                SetCursor(LoadCursorW(null_mut(), IDC_SIZEALL));
                            }
                            if u.drag.is_none()
                                && u.selecting.is_none()
                                && !tray
                                && u.hit_at(u.pointer) == hit
                            {
                                u.pointer = (x, y);
                                return Ok(false);
                            }
                            u.motion(s, x, y)?;
                            if let Some(c) = &v.c {
                                u.extend_selection(c);
                            }
                        }
                        0x02a3 => {
                            u.pointer = (-1., -1.);
                            u.tip = None;
                            u.hover_due = false;
                            u.hover_time = None
                        }
                        WM_LBUTTONDOWN => {
                            if y < 48. && u.popup.is_some() && !tray {
                                u.dismiss_popup();
                                v.paint(s)?;
                            }
                            let u = &mut v.u;
                            u.pointer = (x, y);
                            SetCapture(h);
                            if let Some(c) = &v.c {
                                u.mouse_down(s, c)?
                            }
                        }
                        WM_LBUTTONUP => {
                            u.pointer = (x, y);
                            let result = v.c.as_ref().map_or(Ok(()), |c| u.mouse_up(s, c));
                            ReleaseCapture();
                            result?;
                        }
                        WM_CAPTURECHANGED => {
                            if u.drag.is_some() {
                                s.moving = None;
                            }
                            u.drag = None;
                            u.selecting = None;
                            u.pressed = None
                        }
                        WM_MOUSEWHEEL => {
                            let mut pt = POINT {
                                x: l as i16 as i32,
                                y: (l >> 16) as i16 as i32,
                            };
                            if ScreenToClient(h, &mut pt) != 0 {
                                u.pointer = (pt.x as f32 / scale(h), pt.y as f32 / scale(h));
                            }
                            if u.drag.is_some() || u.selecting.is_some() || u.pressed.is_some() {
                                return Ok(false);
                            }
                            u.wheel((w >> 16) as i16 as f32 / 120.);
                            if u.composited
                                && GetUpdateRect(h, null_mut(), 0) == 0
                                && v.c.as_ref().is_some_and(|c| c.scroll(u))
                            {
                                return Ok(false);
                            }
                        }
                        WM_SYSKEYDOWN if s.recording.is_none() => return Ok(false),
                        WM_KEYUP
                            if matches!(w as u16, VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN)
                                && u.drag.is_none() =>
                        {
                            s.finish_move()?
                        }
                        WM_KEYDOWN | WM_SYSKEYDOWN => u.key(s, w as u16, tray)?,
                        WM_CHAR => {
                            if w >= 32 && w != 127 && GetKeyState(VK_CONTROL as i32) >= 0 {
                                u.type_unit(w as u16)
                            }
                        }
                        _ => return Ok(false),
                    }
                }
            }
            Ok(true)
        }
    }
}
fn inside(h: HWND, msg: u32, w: usize, l: isize) -> bool {
    APP.with(|slot| {
        let Ok(mut data) = slot.try_borrow_mut() else {
            return false;
        };
        let Some(a) = data.as_mut() else { return false };
        if h != a.state.hwnd && h != a.state.tray {
            return false;
        }
        match a.handle(h, msg, w, l) {
            Ok(false) => {}
            result => {
                if let Err(e) = result {
                    a.state.error = e.to_string()
                }
                if matches!(msg, WM_MOUSEMOVE | WM_MOUSEWHEEL | 0x02a3)
                    && a.main.u.drag.is_none()
                    && a.flyout.u.drag.is_none()
                {
                    if h == a.main.hwnd {
                        a.main.update()
                    } else {
                        a.flyout.update()
                    }
                } else {
                    a.main.update();
                    a.flyout.update()
                }
            }
        }
        a.sync_timer();
        true
    })
}
unsafe extern "system" fn wndproc(h: HWND, msg: u32, w: usize, l: isize) -> isize {
    unsafe {
        match msg {
            WM_NCCALCSIZE => {
                if IsZoomed(h) != 0 {
                    let mut m = MONITORINFO {
                        cbSize: size_of::<MONITORINFO>() as _,
                        ..Default::default()
                    };
                    if GetMonitorInfoW(MonitorFromWindow(h, 2), &mut m) != 0 {
                        *(l as *mut RECT) = m.rcWork
                    }
                }
                return 0;
            }
            WM_NCHITTEST if GetWindowLongW(h, GWL_STYLE) as u32 & WS_THICKFRAME != 0 => {
                let mut p = POINT {
                    x: l as i16 as i32,
                    y: (l >> 16) as i16 as i32,
                };
                ScreenToClient(h, &mut p);
                let mut r = RECT::default();
                GetClientRect(h, &mut r);
                let dpi = scale(h);
                let (x, y, width, height) = (
                    p.x as f32 / dpi,
                    p.y as f32 / dpi,
                    r.right as f32 / dpi,
                    r.bottom as f32 / dpi,
                );
                if IsZoomed(h) == 0 {
                    let ht = match (x < 6., x >= width - 6., y < 6., y >= height - 6.) {
                        (true, _, true, _) => HTTOPLEFT,
                        (true, _, _, true) => HTBOTTOMLEFT,
                        (_, true, true, _) => HTTOPRIGHT,
                        (_, true, _, true) => HTBOTTOMRIGHT,
                        (true, ..) => HTLEFT,
                        (_, true, ..) => HTRIGHT,
                        (_, _, true, _) => HTTOP,
                        (_, _, _, true) => HTBOTTOM,
                        _ => HTCLIENT,
                    };
                    if ht != HTCLIENT {
                        return ht as isize;
                    }
                }
                return if y < 48.
                    && x < width - 138.
                    && !view::search_rect(width).inside(x, y)
                    && !view::REPO_ICON.inside(x, y)
                {
                    HTCAPTION
                } else {
                    HTCLIENT
                } as isize;
            }
            WM_GETMINMAXINFO if GetWindowLongW(h, GWL_STYLE) as u32 & WS_THICKFRAME != 0 => {
                let p = &mut *(l as *mut MINMAXINFO);
                let d = scale(h);
                p.ptMinTrackSize = POINT {
                    x: (760. * d) as _,
                    y: (530. * d) as _,
                };
                return 0;
            }
            WM_SHOWWINDOW if w != 0 => {
                InvalidateRect(h, null(), 0);
            }
            WM_WINDOWPOSCHANGED if l != 0 => {
                let flags = (*(l as *const WINDOWPOS)).flags;
                if flags & SWP_SHOWWINDOW != 0 || flags & SWP_NOSIZE == 0 {
                    InvalidateRect(h, null(), 0);
                }
            }
            WM_ERASEBKGND => return 1,
            WM_NCACTIVATE => return DefWindowProcW(h, msg, w, -1),
            WM_NCPAINT => return 0,
            WM_SYSKEYDOWN if w == VK_F4 as usize => return DefWindowProcW(h, msg, w, l),
            WM_SYSCOMMAND | WM_NCLBUTTONDBLCLK | WM_NCRBUTTONUP => {
                return DefWindowProcW(h, msg, w, l);
            }
            _ => {}
        }
        if matches!(msg, WM_LBUTTONDOWN | WM_KEYDOWN | WM_SYSKEYDOWN)
            && GetUpdateRect(h, null_mut(), 0) != 0
        {
            UpdateWindow(h);
        }
        let handled = inside(h, msg, w, l);
        if handled && msg == WM_POWERBROADCAST {
            return 1;
        }
        if handled
            && matches!(
                msg,
                WM_PAINT
                    | WM_PRINTCLIENT
                    | WM_PRINT
                    | WM_CLOSE
                    | WM_TIMER
                    | WM_HOTKEY
                    | WM_MOUSEMOVE
                    | WM_MOUSEWHEEL
                    | WM_LBUTTONDOWN
                    | WM_LBUTTONUP
                    | WM_CHAR
                    | WM_KEYDOWN
                    | WM_DPICHANGED
                    | CALLBACK
                    | ENGINE
                    | UPDATE_AVAILABLE
                    | FRAME
                    | SHOW
                    | FLYOUT
            )
        {
            return 0;
        }
        DefWindowProcW(h, msg, w, l)
    }
}
fn watch_reopen(event: HANDLE, hwnd: HWND) -> Result<HANDLE> {
    unsafe extern "system" fn wake(context: *mut core::ffi::c_void, _: bool) {
        unsafe {
            PostMessageW(context, SHOW, 0, 0);
        }
    }
    let mut wait = null_mut();
    ensure!(
        unsafe {
            RegisterWaitForSingleObject(
                &mut wait,
                event,
                Some(wake),
                hwnd,
                INFINITE,
                WT_EXECUTEDEFAULT,
            )
        } != 0,
        "Could not listen for settings requests."
    );
    Ok(wait)
}
fn run() -> Result<()> {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let args: Vec<_> = std::env::args().skip(1).collect();
        if let [arg, payload] = args.as_slice()
            && arg == "--place-layout"
        {
            std::process::exit(desktop::Plan::helper(payload).unwrap_or(255))
        }
        let startup = args.first().is_some_and(|v| v == "--startup");
        let reopen = CreateEventW(
            null(),
            0,
            0,
            wide(r"Local\OpenGamingControl.ShowSettings").as_ptr(),
        );
        let name = wide(r"Local\OpenGamingControl.Desktop");
        let mutex = CreateMutexW(null(), 1, name.as_ptr());
        let already_running = GetLastError() == ERROR_ALREADY_EXISTS;
        ensure!(
            !mutex.is_null() && !reopen.is_null(),
            "Cannot start the monitor control session."
        );
        if already_running {
            if !startup {
                SetEvent(reopen);
            }
            return Ok(());
        }
        CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED as _);
        let class = wide("OpenGamingControl.Native");
        let instance = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hIcon: LoadIconW(instance, 1 as _),
            ..Default::default()
        };
        ensure!(
            RegisterClassW(&wc) != 0,
            "Unable to register settings window."
        );
        let mut a = RECT::default();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut a).cast(), 0);
        let dpi = GetDpiForSystem() as f32 / 96.;
        let w = ((1500. * dpi) as i32)
            .min(a.right - a.left - (48. * dpi) as i32)
            .max((760. * dpi) as i32);
        let h = ((1020. * dpi) as i32)
            .min(a.bottom - a.top - (32. * dpi) as i32)
            .max((530. * dpi) as i32);
        let main = CreateWindowExW(
            0,
            class.as_ptr(),
            wide(NAME).as_ptr(),
            MAIN_STYLE,
            (a.left + a.right - w) / 2,
            (a.top + a.bottom - h) / 2,
            w,
            h,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        let tray = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class.as_ptr(),
            wide("Monitor quick access").as_ptr(),
            WS_POPUP,
            0,
            0,
            350,
            250,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        ensure!(
            !main.is_null() && !tray.is_null(),
            "Unable to create settings window."
        );
        let wait = watch_reopen(reopen, main)?;
        let app = App {
            main: Surface::new(main, false),
            flyout: Surface::new(tray, true),
            state: State::new(main, tray, true),
            taskbar: RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
            blink: Instant::now(),
            icon: notify(main, NIM_ADD),
            timer_ms: 35,
            frames: FrameClock::new(main),
        };
        let display = !startup || !app.icon;
        APP.with(|a| a.replace(Some(app)));
        update::check(main as isize);
        ensure!(
            SetTimer(main, 1, 35, None) != 0,
            "Could not start the window timer."
        );
        if display {
            ShowWindow(main, SW_SHOW);
            UpdateWindow(main);
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        UnregisterWaitEx(wait, INVALID_HANDLE_VALUE);
        KillTimer(main, 1);
        notify(main, NIM_DELETE);
        APP.with(|a| a.replace(None));
        DestroyWindow(tray);
        DestroyWindow(main);
        ReleaseMutex(mutex);
        CloseHandle(mutex);
        CloseHandle(reopen);
        CoUninitialize();
        Ok(())
    }
}
fn main() {
    if let Err(e) = run() {
        unsafe {
            MessageBoxW(
                null_mut(),
                wide(&format!("{e:#}")).as_ptr(),
                wide(NAME).as_ptr(),
                MB_ICONERROR,
            );
        }
    }
}
