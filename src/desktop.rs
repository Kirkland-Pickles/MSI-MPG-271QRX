use crate::{
    protocol::parse,
    usb::{display, string, wide},
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    ptr::{null, null_mut},
    sync::LazyLock,
    thread::sleep,
    time::Duration,
};
use windows_sys::Win32::{
    Devices::Display::*,
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    Security::*,
    System::{DataExchange::*, Memory::*, Shutdown::*, Threading::*},
    UI::{HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
};
use winreg::{RegKey, enums::*};
pub const ACTIONS: &[(&str, &str)] = &[
    ("Display", "Open quick access"),
    ("Display", "Increase brightness"),
    ("Display", "Decrease brightness"),
    ("Display", "Cycle picture mode"),
    ("Display", "Toggle Windows HDR"),
    ("Display", "Use 24.5″ mode"),
    ("Display", "Enable DSC"),
    ("Display", "Disable DSC"),
    ("Gaming", "Toggle Smart Crosshair"),
    ("Gaming", "Toggle Optix Scope"),
    ("Gaming", "Cycle scope size"),
    ("Gaming", "Cycle scope zoom"),
    ("Gaming", "Toggle refresh rate indicator"),
    ("Gaming", "Start timer"),
    ("Gaming", "Stop timer"),
    ("Inputs & KVM", "Switch input source"),
    ("Inputs & KVM", "Switch to HDMI 1"),
    ("Inputs & KVM", "Switch to HDMI 2"),
    ("Inputs & KVM", "Switch to DisplayPort"),
    ("Inputs & KVM", "Switch to USB-C"),
    ("Inputs & KVM", "Toggle HDMI CEC"),
    ("Inputs & KVM", "KVM · Auto"),
    ("Inputs & KVM", "KVM · USB upstream"),
    ("Inputs & KVM", "KVM · USB-C"),
];
pub const GKEY: [&str; 15] = [
    "Off",
    "Monitor setting",
    "Picture mode",
    "Named preset",
    "Saved window layout",
    "Monitor action",
    "Windows action",
    "Open an app",
    "Open settings",
    "Open window layouts",
    "Switch input source",
    "Toggle PIP",
    "Toggle PBP",
    "Info on screen",
    "Open quick access",
];
pub const WIN: [&str; 11] = [
    "Toggle Windows HDR",
    "Lock Windows",
    "Open Windows display settings",
    "Open Windows sound settings",
    "Play / pause media",
    "Next track",
    "Previous track",
    "Mute Windows audio",
    "Mute Windows microphone",
    "Raise Windows volume",
    "Lower Windows volume",
];
pub fn open(target: &str) -> Result<()> {
    unsafe {
        ensure!(
            ShellExecuteW(
                null_mut(),
                wide("open").as_ptr(),
                wide(target).as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL
            ) as isize
                > 32,
            "Windows could not open the selected item."
        );
        Ok(())
    }
}
pub fn confirm(h: HWND, title: &str, text: &str) -> bool {
    unsafe {
        MessageBoxW(
            h,
            wide(text).as_ptr(),
            wide(title).as_ptr(),
            MB_OKCANCEL | MB_DEFBUTTON2 | MB_ICONWARNING,
        ) == IDOK
    }
}
pub fn copy(h: HWND, text: &str) -> Result<()> {
    unsafe {
        let w = wide(text);
        let mem = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2);
        ensure!(!mem.is_null(), "Clipboard unavailable.");
        let p = GlobalLock(mem) as *mut u16;
        if p.is_null() {
            GlobalFree(mem);
            bail!("Clipboard unavailable.")
        }
        p.copy_from_nonoverlapping(w.as_ptr(), w.len());
        GlobalUnlock(mem);
        for _ in 0..3 {
            if OpenClipboard(h) != 0 {
                let ok = EmptyClipboard() != 0 && !SetClipboardData(13, mem).is_null();
                CloseClipboard();
                if ok {
                    return Ok(());
                }
                break;
            }
            sleep(Duration::from_millis(50))
        }
        GlobalFree(mem);
        bail!("Clipboard busy. Click to copy again.")
    }
}
pub fn serial() -> Result<String> {
    let key = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(format!(
        r"SYSTEM\CurrentControlSet\Enum\{}\Device Parameters",
        display()?
    ))?;
    let bytes = key.get_raw_value("EDID")?.bytes;
    serial_from_edid(&bytes)
}
pub fn serial_from_edid(bytes: &[u8]) -> Result<String> {
    let descriptor = bytes
        .get(54..126)
        .context("Missing EDID")?
        .as_chunks::<18>()
        .0
        .iter()
        .find(|s| s[..5] == [0, 0, 0, 255, 0]);
    let value = descriptor
        .map(|d| {
            std::str::from_utf8(&d[5..])
                .unwrap_or_default()
                .trim_matches(|c: char| c.is_whitespace() || c == '\0')
        })
        .unwrap_or_default();
    if value.is_empty() {
        let number = u32::from_le_bytes(bytes[12..16].try_into()?);
        ensure!(
            number != 0 && number != u32::MAX,
            "Serial number unavailable"
        );
        return Ok(number.to_string());
    }
    ensure!(
        !value.is_empty()
            && value
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == ' ' || c == '-'),
        "Serial number unavailable"
    );
    Ok(value.into())
}
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NAME: &str = "Open Gaming Control";
pub fn same_path(a: &str, b: &str) -> bool {
    if a.is_ascii() && b.is_ascii() {
        a.eq_ignore_ascii_case(b)
    } else {
        a.to_lowercase() == b.to_lowercase()
    }
}
fn startup_cmd() -> Result<String> {
    Ok(format!(
        "\"{}\" --startup",
        std::env::current_exe()?.display()
    ))
}
pub fn startup() -> (bool, bool) {
    let hk = RegKey::predef(HKEY_CURRENT_USER);
    let (Ok(run), Ok(cmd)) = (hk.open_subkey(RUN), startup_cmd()) else {
        return (false, false);
    };
    let states = hk
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run")
        .ok();
    let found = run
        .get_value::<String, _>(NAME)
        .is_ok_and(|v| same_path(&v, &cmd));
    let disabled = found
        && states
            .and_then(|k| k.get_raw_value(NAME).ok())
            .is_some_and(|v| matches!(v.bytes.first(), Some(3 | 7)));
    (found && !disabled, disabled)
}
pub fn set_startup(on: bool) -> Result<()> {
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(RUN)?;
    if on {
        let cmd = startup_cmd()?;
        ensure!(
            cmd.encode_utf16().count() <= 260,
            "Path too long for Windows Startup."
        );
        key.set_value(NAME, &cmd)?
    } else if key
        .get_value::<String, _>(NAME)
        .is_ok_and(|v| startup_cmd().is_ok_and(|cmd| same_path(&cmd, &v)))
    {
        key.delete_value(NAME)?;
    }
    Ok(())
}
pub fn project(index: i32) -> Result<()> {
    ensure!((0..4).contains(&index), "Choose a projection mode.");
    let rc = unsafe { SetDisplayConfig(0, null(), 0, null(), 128 | (1 << index)) };
    ensure!(rc == 0, "Projection failed ({rc}).");
    Ok(())
}
pub fn windows_action(name: &str) -> Result<()> {
    unsafe {
        match name {
            "Lock Windows" => ensure!(LockWorkStation() != 0, "Could not lock Windows."),
            "Open Windows display settings" => open("ms-settings:display")?,
            "Open Windows sound settings" => open("ms-settings:sound")?,
            "Mute Windows microphone" => {
                use windows::Win32::{Media::Audio::*, System::Com::*};
                let e: IMMDeviceEnumerator =
                    CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
                let endpoint: Endpoints::IAudioEndpointVolume = e
                    .GetDefaultAudioEndpoint(eCapture, eCommunications)?
                    .Activate(CLSCTX_ALL, None)?;
                endpoint.SetMute(!endpoint.GetMute()?.as_bool(), null())?;
            }
            _ => {
                let key = match name {
                    "Play / pause media" => VK_MEDIA_PLAY_PAUSE,
                    "Next track" => VK_MEDIA_NEXT_TRACK,
                    "Previous track" => VK_MEDIA_PREV_TRACK,
                    "Mute Windows audio" => VK_VOLUME_MUTE,
                    "Raise Windows volume" => VK_VOLUME_UP,
                    "Lower Windows volume" => VK_VOLUME_DOWN,
                    _ => bail!("Unknown Windows action."),
                } as u8;
                keybd_event(key, 0, 0, 0);
                keybd_event(key, 0, KEYEVENTF_KEYUP, 0)
            }
        }
    }
    Ok(())
}
pub fn windows_hdr(toggle: bool) -> Result<bool> {
    unsafe {
        let (mut count, mut n) = (0, 0);
        ensure!(
            GetDisplayConfigBufferSizes(2, &mut count, &mut n) == 0,
            "Cannot read displays."
        );
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); n as usize];
        ensure!(
            QueryDisplayConfig(
                2,
                &mut count,
                paths.as_mut_ptr(),
                &mut n,
                modes.as_mut_ptr(),
                null_mut()
            ) == 0,
            "Display configuration changed."
        );
        let mut ids = vec![];
        for p in &paths[..count as usize] {
            let mut name = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
            name.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: 2,
                size: size_of_val(&name) as _,
                adapterId: p.targetInfo.adapterId,
                id: p.targetInfo.id,
            };
            if DisplayConfigGetDeviceInfo(&mut name.header) == 0
                && string(&name.monitorDevicePath)
                    .to_ascii_uppercase()
                    .contains("#MSI3CD7#")
            {
                ids.push(name.header)
            }
        }
        let target = crate::usb::single_display(ids)?;
        #[repr(C)]
        struct Color {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
            fields: [u32; 4],
        }
        let mut info = Color {
            header: target,
            fields: [0; 4],
        };
        info.header.size = size_of::<Color>() as u32;
        info.header.r#type = 15;
        let mut rc = DisplayConfigGetDeviceInfo(&mut info.header);
        let old = matches!(rc, 50 | 87);
        if old {
            info.header.size -= 4;
            info.header.r#type = 9;
            rc = DisplayConfigGetDeviceInfo(&mut info.header)
        }
        let flags = info.fields[0];
        ensure!(
            rc == 0
                && if old {
                    flags & 1 != 0 && flags & 12 == 0
                } else {
                    flags & 24 == 16
                },
            "Windows HDR unavailable."
        );
        let enabled = flags & if old { 2 } else { 32 } != 0;
        if !toggle {
            return Ok(enabled);
        }
        info.header.size = size_of::<DISPLAYCONFIG_DEVICE_INFO_HEADER>() as u32 + 4;
        info.header.r#type = if old { 10 } else { 16 };
        info.fields[0] = u32::from(!enabled);
        ensure!(
            DisplayConfigSetDeviceInfo(&info.header) == 0,
            "Windows couldn’t switch HDR. Check Display settings."
        );
        Ok(!enabled)
    }
}
#[derive(Clone, Debug, Deserialize)]
pub struct Layout {
    pub name: String,
    pub zones: Vec<[f64; 4]>,
}
pub static LAYOUTS: LazyLock<Vec<Layout>> =
    LazyLock::new(|| parse(include_str!("../layouts.json")));
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Saved {
    pub shape: String,
    pub display: String,
    pub apps: Vec<Option<String>>,
    #[serde(default)]
    pub vendor_order: bool,
}
pub type Layouts = BTreeMap<String, Saved>;
#[derive(Default, Debug, Clone)]
pub struct Display {
    pub id: isize,
    pub name: String,
    pub msi: bool,
    pub bounds: [i32; 4],
    pub work: [i32; 4],
}
fn edges(r: RECT) -> [i32; 4] {
    [r.left, r.top, r.right, r.bottom]
}
pub fn displays() -> Vec<Display> {
    unsafe {
        unsafe extern "system" fn visit(h: HMONITOR, _: HDC, _: *mut RECT, p: isize) -> i32 {
            unsafe {
                let mut m = MONITORINFOEXW::default();
                m.monitorInfo.cbSize = size_of_val(&m) as _;
                if GetMonitorInfoW(h, &mut m.monitorInfo) != 0 {
                    let mut d = DISPLAY_DEVICEW::default();
                    d.cb = size_of_val(&d) as _;
                    let mut msi = false;
                    for i in 0..32 {
                        if EnumDisplayDevicesW(m.szDevice.as_ptr(), i, &mut d, 0) == 0 {
                            break;
                        }
                        if string(&d.DeviceID)
                            .to_ascii_uppercase()
                            .starts_with(r"MONITOR\MSI3CD7\")
                        {
                            msi = true;
                            break;
                        }
                    }
                    (*(p as *mut Vec<Display>)).push(Display {
                        id: h as isize,
                        name: string(&m.szDevice),
                        bounds: edges(m.monitorInfo.rcMonitor),
                        work: edges(m.monitorInfo.rcWork),
                        msi,
                    });
                }
                1
            }
        }
        let mut out = vec![];
        EnumDisplayMonitors(null_mut(), null(), Some(visit), &raw mut out as isize);
        out
    }
}
#[derive(Default, Clone, Debug, Serialize, Deserialize)]
pub struct Window {
    pub id: isize,
    pub pid: u32,
    #[serde(skip)]
    pub title: String,
    #[serde(skip)]
    pub path: String,
}
fn owner(w: HWND) -> u32 {
    let mut p = 0;
    unsafe {
        GetWindowThreadProcessId(w, &mut p);
    }
    p
}
fn path(pid: u32) -> String {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return String::new();
        }
        let mut buf = vec![0; 32768];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        if ok == 0 {
            String::new()
        } else {
            String::from_utf16_lossy(&buf[..len as usize])
        }
    }
}
pub fn foreground() -> String {
    let pid = owner(unsafe { GetForegroundWindow() });
    if pid == std::process::id() || pid == 0 {
        String::new()
    } else {
        path(pid)
    }
}
pub fn windows() -> Vec<Window> {
    unsafe extern "system" fn visit(w: HWND, p: isize) -> i32 {
        unsafe {
            let pid = owner(w);
            let mut class = [0; 256];
            let mut title = [0; 512];
            let mut cloak = 0i32;
            if pid == 0
                || pid == std::process::id()
                || w == GetShellWindow()
                || IsWindowVisible(w) == 0
                || !GetWindow(w, GW_OWNER).is_null()
                || GetWindowLongW(w, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0
                || GetClassNameW(w, class.as_mut_ptr(), 256) == 0
                || matches!(
                    string(&class).as_str(),
                    "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
                )
                || GetWindowTextW(w, title.as_mut_ptr(), 512) == 0
            {
                return 1;
            }
            DwmGetWindowAttribute(w, DWMWA_CLOAKED as u32, (&raw mut cloak).cast(), 4);
            if cloak == 0 {
                (*(p as *mut Vec<Window>)).push(Window {
                    id: w as isize,
                    pid,
                    title: string(&title),
                    path: path(pid),
                })
            }
            1
        }
    }
    let mut list = vec![];
    unsafe {
        EnumWindows(Some(visit), &raw mut list as isize);
    }
    list
}
pub fn bounds(zone: [f64; 4], area: [i32; 4]) -> [i32; 4] {
    let [l, t, r, b] = area;
    let [x, y, w, h] = zone;
    let a = |v: f64| l + (v * (r - l) as f64).round_ties_even() as i32;
    let c = |v: f64| t + (v * (b - t) as f64).round_ties_even() as i32;
    [a(x), c(y), a(x + w), c(y + h)]
}
pub fn resolve(saved: &Saved, open: &[Window]) -> Vec<Window> {
    let mut apps = saved.apps.clone();
    if saved.shape == "Large right" && !saved.vendor_order && apps.len() == 3 {
        apps.rotate_left(1)
    }
    let mut result = Vec::<Window>::new();
    for app in apps {
        result.push(
            open.iter()
                .find(|w| {
                    app.as_ref()
                        .is_some_and(|p| !p.is_empty() && same_path(p, &w.path))
                        && !result.iter().any(|v| v.id == w.id)
                })
                .cloned()
                .unwrap_or_default(),
        )
    }
    result
}
pub fn fill(list: &mut [Window], layout: &Layout, d: &Display, mut open: Vec<Window>) {
    open.retain(|w| !list.iter().any(|old| old.id == w.id && old.pid == w.pid));
    open.sort_by_key(|w| unsafe {
        let h = w.id as HWND;
        let mut m = MONITORINFOEXW::default();
        m.monitorInfo.cbSize = size_of_val(&m) as _;
        GetMonitorInfoW(MonitorFromWindow(h, 2), &mut m.monitorInfo);
        (IsIconic(h), string(&m.szDevice) != d.name)
    });
    let mut zones: Vec<_> = (0..list.len()).filter(|&i| list[i].id == 0).collect();
    zones.sort_by(|&i, &j| {
        let size = |i: usize| layout.zones[i][2] * layout.zones[i][3];
        size(j).total_cmp(&size(i))
    });
    for (i, w) in zones.into_iter().zip(open) {
        list[i] = w;
    }
}
fn elevated(pid: u32) -> bool {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let mut token = null_mut();
        let mut n = 0u32;
        let mut bytes = 0;
        if OpenProcessToken(h, TOKEN_QUERY, &mut token) != 0 {
            GetTokenInformation(token, TokenElevation, (&raw mut n).cast(), 4, &mut bytes);
            CloseHandle(token);
        }
        CloseHandle(h);
        n != 0
    }
}
pub(crate) fn place(w: &Window, zone: [i32; 4], area: [i32; 4]) -> Result<()> {
    unsafe {
        let h = w.id as HWND;
        let check = || -> Result<()> {
            ensure!(
                w.pid != 0 && owner(h) == w.pid && IsWindowVisible(h) != 0,
                "The window closed. Refresh the window list."
            );
            Ok(())
        };
        check()?;
        ensure!(IsHungAppWindow(h) == 0, "This window is not responding.");
        if IsIconic(h) != 0 || IsZoomed(h) != 0 {
            ensure!(
                ShowWindowAsync(h, SW_SHOWNORMAL) != 0,
                "Could not restore the window."
            );
            for _ in 0..25 {
                check()?;
                if IsIconic(h) == 0 && IsZoomed(h) == 0 {
                    break;
                }
                sleep(Duration::from_millis(30))
            }
            ensure!(
                IsIconic(h) == 0 && IsZoomed(h) == 0,
                "Window did not restore."
            )
        }
        let [mut x, mut y, r, b] = zone;
        let (mut width, mut height) = (r - x, b - y);
        let resize = GetWindowLongW(h, GWL_STYLE) as u32 & WS_THICKFRAME != 0;
        let mut rect = RECT::default();
        let dpi = GetDpiForWindow(h);
        for _ in 0..2 {
            check()?;
            ensure!(
                GetWindowRect(h, &mut rect) != 0,
                "Cannot read window bounds."
            );
            if !resize {
                width = rect.right - rect.left;
                height = rect.bottom - rect.top;
                x = zone[0].min(area[2] - width).max(area[0]);
                y = zone[1].min(area[3] - height).max(area[1]);
            }
            ensure!(
                SetWindowPos(
                    h,
                    null_mut(),
                    x,
                    y,
                    width,
                    height,
                    SWP_ASYNCWINDOWPOS | SWP_NOACTIVATE | SWP_NOZORDER
                ) != 0,
                "Could not move window."
            );
            for _ in 0..25 {
                check()?;
                if GetWindowRect(h, &mut rect) != 0
                    && edges(rect)
                        .iter()
                        .zip([x, y, x + width, y + height])
                        .all(|(a, b)| (a - b).abs() <= 2)
                    && IsIconic(h) == 0
                    && IsZoomed(h) == 0
                {
                    ensure!(
                        width <= r - zone[0] + 2 && height <= b - zone[1] + 2,
                        "Window too large for this zone."
                    );
                    return Ok(());
                }
                sleep(Duration::from_millis(30))
            }
            let current = GetDpiForWindow(h);
            if current == 0 || current == dpi {
                break;
            }
        }
        let (rw, rh) = (rect.right - rect.left, rect.bottom - rect.top);
        check()?;
        let (nx, ny) = (
            rect.left.min(area[2] - rw).max(area[0]),
            rect.top.min(area[3] - rh).max(area[1]),
        );
        if (nx, ny) != (rect.left, rect.top) {
            SetWindowPos(
                h,
                null_mut(),
                nx,
                ny,
                rw,
                rh,
                SWP_ASYNCWINDOWPOS | SWP_NOACTIVATE | SWP_NOZORDER,
            );
        }
        if rw > width + 2 || rh > height + 2 {
            bail!("The window is too large for this zone. Choose a larger zone.")
        }
        bail!("The window did not stay in the requested zone.")
    }
}
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Plan {
    pub display: String,
    pub shape: String,
    pub windows: Vec<Window>,
}
impl Plan {
    pub fn run(&self, admin: bool) -> Result<Vec<String>> {
        let d = displays()
            .into_iter()
            .find(|d| d.name == self.display)
            .context("Choose an active display.")?;
        let layout = LAYOUTS
            .iter()
            .find(|l| l.name == self.shape && l.zones.len() == self.windows.len())
            .context("Invalid layout.")?;
        let mut errors = vec![String::new(); self.windows.len()];
        let mut retry = self.clone();
        let mut last = 0;
        for (i, w) in self.windows.iter().enumerate() {
            retry.windows[i] = Window::default();
            if w.id == 0 {
                continue;
            }
            if let Err(e) = place(w, bounds(layout.zones[i], d.work), d.work) {
                errors[i] = e.to_string();
                if !admin && owner(w.id as _) == w.pid && elevated(w.pid) {
                    retry.windows[i] = w.clone()
                }
            } else {
                last = w.id
            }
        }
        if retry.windows.iter().any(|w| w.id != 0) && !elevated(std::process::id()) {
            let code = retry.retry().unwrap_or(255);
            for (i, w) in retry.windows.iter().enumerate() {
                if w.id != 0 {
                    errors[i] = if code < 255 && code & (1 << i) == 0 {
                        String::new()
                    } else {
                        "Administrator placement failed or was declined.".into()
                    }
                }
            }
        }
        if last != 0
            && errors.iter().all(String::is_empty)
            && self
                .windows
                .iter()
                .any(|w| w.id == last && owner(last as _) == w.pid)
        {
            unsafe {
                SetForegroundWindow(last as _);
            }
        }
        Ok(errors)
    }
    fn retry(&self) -> Result<u32> {
        unsafe {
            let file = wide(&std::env::current_exe()?.to_string_lossy());
            let args = wide(&format!(
                "--place-layout {}",
                serde_json::to_vec(self)?
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>()
            ));
            let verb = wide("runas");
            let mut req = SHELLEXECUTEINFOW {
                cbSize: size_of::<SHELLEXECUTEINFOW>() as _,
                fMask: SEE_MASK_NOCLOSEPROCESS,
                lpVerb: verb.as_ptr(),
                lpFile: file.as_ptr(),
                lpParameters: args.as_ptr(),
                ..Default::default()
            };
            ensure!(
                ShellExecuteExW(&mut req) != 0 && !req.hProcess.is_null(),
                "Administrator permission declined."
            );
            let mut code = 255;
            WaitForSingleObject(req.hProcess, INFINITE);
            GetExitCodeProcess(req.hProcess, &mut code);
            CloseHandle(req.hProcess);
            Ok(code)
        }
    }
    pub fn helper(payload: &str) -> Result<i32> {
        ensure!(
            elevated(std::process::id())
                && payload.len() <= 4096
                && payload.len().is_multiple_of(2)
                && payload.is_ascii(),
            "Invalid helper request."
        );
        let data = (0..payload.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&payload[i..i + 2], 16))
            .collect::<Result<Vec<_>, _>>()?;
        let plan: Plan = serde_json::from_slice(&data)?;
        let open = windows();
        ensure!(
            plan.windows
                .iter()
                .all(|w| w.id == 0 || open.iter().any(|o| o.id == w.id && o.pid == w.pid)),
            "Window no longer available."
        );
        Ok(plan
            .run(true)?
            .iter()
            .enumerate()
            .fold(0, |v, (i, s)| if s.is_empty() { v } else { v | (1 << i) }))
    }
}
