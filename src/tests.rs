use super::*;
use engine::{Event, Job, execute};
use paint::R;
use profile::*;
use protocol::*;
use serde_json::json;
use std::fs;
use usb::Transport;
use view::{Act, Popup, Region};

use catalog::DATA;
struct Mock {
    values: Values,
    writes: Vec<Vec<u8>>,
    family: &'static str,
    ignore: bool,
    missing_after_write: std::cell::Cell<usize>,
    ambiguous: bool,
    stale_handle: bool,
    missed_modes: usize,
    mode_after_hdr: Option<i32>,
    led: [u8; 168],
}
impl Mock {
    fn new() -> Self {
        let mut values: Values = DATA
            .queries
            .keys()
            .map(|k| (k.clone(), DATA.limits.get(k).map_or(0, |v| v[0])))
            .collect();
        for (k, v) in [
            ("Brightness", 31),
            ("Contrast", 70),
            ("OSDTimeOut", 20),
            ("RefreshRateHz", 360),
            ("ColorTemperature", 1),
            ("InputSource", 2),
            ("RGBBrightness", 40),
            ("PixelShift", 1),
            ("SmartCrosshairColor", 2),
        ] {
            values.insert(k.into(), v);
        }
        for (_, keys) in CHANNELS {
            for k in keys {
                values.insert(k.into(), 50);
            }
        }
        Self {
            values,
            writes: vec![],
            family: GAME,
            ignore: false,
            missing_after_write: Default::default(),
            ambiguous: false,
            stale_handle: false,
            missed_modes: 0,
            mode_after_hdr: None,
            led: {
                let mut led = [0; 168];
                led[0] = 114;
                led[12] = 1;
                led[17] = 40;
                led
            },
        }
    }
}
impl Transport for Mock {
    fn read_led(&mut self) -> Result<[u8; 168]> {
        Ok(self.led)
    }
    fn write_led(&mut self, p: &mut [u8; 168]) -> Result<()> {
        self.writes.push(p.to_vec());
        if !self.ignore {
            self.led = *p
        }
        Ok(())
    }
    fn check(&self) -> Result<()> {
        if self.ambiguous {
            return Err(usb::DisplayIssue::Ambiguous.into());
        }
        if !self.writes.is_empty()
            && let Some(n) = self.missing_after_write.get().checked_sub(1)
        {
            self.missing_after_write.set(n);
            return Err(usb::DisplayIssue::Missing.into());
        }
        Ok(())
    }
    fn reconnect(&mut self) -> Result<()> {
        self.check()?;
        self.stale_handle = false;
        Ok(())
    }
    fn wait(&self, _: u64) {}
    fn query(&mut self, a: &str) -> Result<Vec<u8>> {
        if self.stale_handle && !self.writes.is_empty() {
            anyhow::bail!("USB handle expired")
        }
        if a == "00150" {
            return Ok(b"V23".to_vec());
        }
        if a == "001<0" {
            return Ok(b"109".to_vec());
        }
        if a == "00120" {
            if self.missed_modes > 0 {
                self.missed_modes -= 1;
                anyhow::bail!("Mode query timed out")
            }
            return Ok(vec![
                48,
                if self.family == GAME { 48 } else { 49 },
                48 + self.values[self.family] as u8,
            ]);
        }
        if let Some((_, keys)) = CHANNELS.into_iter().find(|(addr, _)| *addr == a) {
            return Ok(keys.map(|k| 48 + self.values[k] as u8).into());
        }
        let (k, _) = DATA.queries.iter().find(|(_, v)| *v == a).unwrap();
        Ok(format!("{:03}", self.values[k]).into_bytes())
    }
    fn output(&mut self, b: &[u8]) -> Result<()> {
        self.writes.push(b.to_vec());
        if self.ignore {
            return Ok(());
        }
        if b.len() == 26 {
            if b.starts_with(b"5b001f") {
                self.values.insert("GameTimer".into(), (b[14] - 48) as i32);
            }
            return Ok(());
        }
        if let Some((_, keys)) = CHANNELS
            .into_iter()
            .find(|(addr, _)| addr.as_bytes() == &b[2..7])
        {
            for (key, byte) in keys.into_iter().zip(&b[7..10]) {
                self.values.insert(key.into(), (byte - 48) as i32);
            }
            return Ok(());
        }
        assert_eq!(&b[..2], b"5b");
        assert_eq!(b.len(), 11);
        assert_eq!(b[10], 13);
        let (k, _) = DATA
            .queries
            .iter()
            .find(|(_, a)| a.as_bytes() == &b[2..7])
            .unwrap();
        if k == "DisplayHDR"
            && let Some(slot) = self.mode_after_hdr
        {
            self.values.insert(self.family.into(), slot);
        }
        if matches!(k.as_str(), GAME | PRO) {
            self.family = if k == GAME { GAME } else { PRO };
            self.values.insert("Brightness".into(), 75);
        }
        self.values
            .insert(k.clone(), std::str::from_utf8(&b[7..10])?.parse()?);
        Ok(())
    }
}
#[test]
fn hdr_switch_waits_for_windows_without_repeating_the_write() -> Result<()> {
    let mut m = Mock::new();
    m.values.insert("HDR".into(), 1);
    m.values.insert("DisplayHDR".into(), 1);
    m.missing_after_write.set(6);
    m.stale_handle = true;
    let j = Job::Write(one("DisplayHDR", 0));
    m.missed_modes = 1;
    let Event::State(s) = execute(&mut m, &j)? else {
        panic!()
    };
    assert_eq!(s.values["DisplayHDR"], 0);
    assert_eq!(s.active, Some(GAME));
    assert_eq!(m.missing_after_write.get(), 0);
    assert_eq!(m.writes, [b"5b004:0000\r".to_vec()]);
    m.missing_after_write.set(4);
    assert_eq!(read_all(&mut m)?.values["DisplayHDR"], 0);
    m.missed_modes = 2;
    let Event::State(peak) = execute(&mut m, &Job::Write(one("DisplayHDR", 1)))? else {
        panic!()
    };
    assert_eq!(peak.values["DisplayHDR"], 1);
    assert_eq!(peak.active, None);
    assert_eq!(m.writes.len(), 2);
    let mut state = State::new(null_mut(), null_mut(), false);
    state.pending.push_back(j);
    assert!(state.busy());
    state.refresh();
    assert_eq!(state.pending.len(), 1);
    Ok(())
}
#[test]
fn hdr_display_errors_are_distinct_and_bounded() -> Result<()> {
    assert_eq!(usb::single_display(vec![5])?, 5);
    for (ids, reason) in [
        (vec![], usb::DisplayIssue::Missing),
        (vec![3, 4], usb::DisplayIssue::Ambiguous),
    ] {
        let e = usb::single_display(ids).unwrap_err();
        assert_eq!(e.downcast_ref(), Some(&reason));
    }
    let mut m = Mock::new();
    m.values.insert("HDR".into(), 1);
    let j = Job::Write(one("DisplayHDR", 1));
    m.ambiguous = true;
    assert!(execute(&mut m, &j).is_err());
    assert!(m.writes.is_empty());
    m.ambiguous = false;
    m.missing_after_write.set(100);
    let e = execute(&mut m, &j).unwrap_err();
    assert_eq!(e.downcast_ref(), Some(&usb::DisplayIssue::Missing));
    assert_eq!(m.writes.len(), 1);
    m.missing_after_write.set(0);
    m.ignore = true;
    let e = execute(&mut m, &Job::Write(one("DisplayHDR", 0))).unwrap_err();
    assert!(e.to_string().contains("True Black 400"));
    assert_eq!(m.writes.len(), 2);
    m.ignore = false;
    m.mode_after_hdr = Some(1);
    let mut preset = Profile::capture(&read_all(&mut m)?)?;
    preset.settings.insert("DisplayHDR".into(), 0);
    preset.settings.insert("FPSCounter".into(), 1);
    assert!(switch(&mut m, GAME, 0, Some(&preset)).is_err());
    assert_eq!(m.writes.len(), 3);
    assert_eq!(m.values["FPSCounter"], 0);
    Ok(())
}
#[test]
fn direct_commands_and_readback() -> Result<()> {
    let mut m = Mock::new();
    for (k, n, cmd) in [
        ("NaviKeyLeft", 11, "5b00920011\r"),
        ("KVM", 2, "5b008>0002\r"),
        ("PixelShift", 2, "5b00;00002\r"),
        ("AdaptiveSync", 1, "5b00280001\r"),
    ] {
        execute(&mut m, &Job::Write(one(k, n)))?;
        assert_eq!(m.writes.last().unwrap(), cmd.as_bytes())
    }
    m.ignore = true;
    assert!(execute(&mut m, &Job::Write(one("Brightness", 60))).is_err());
    assert_eq!(m.writes.last().unwrap(), b"5b00400060\r");
    Ok(())
}
#[test]
fn lighting_selection_submits_once_and_recovers_from_errors() -> Result<()> {
    let mut state = State::new(null_mut(), null_mut(), false);
    let (tx, rx) = std::sync::mpsc::channel();
    state.engine.tx = tx;
    state.online = true;
    let mut monitor = Mock::new();
    monitor.values.insert("MysticLight".into(), 1);
    state.snap = read_all(&mut monitor)?;
    let mut ui = Ui::default();
    let choose = Act::Select("effect", 2);
    ui.act(&mut state, choose.clone(), R::default())?;
    let job = rx.try_recv()?;
    assert_eq!(state.lights().unwrap().effect, 2);
    let reply = execute(&mut monitor, &job);
    state.pending.pop_front();
    state.finish(job, reply)?;
    ui.act(&mut state, choose, R::default())?;
    assert!(rx.try_recv().is_err());
    ui.act(&mut state, Act::Select("effect", 3), R::default())?;
    let job = rx.try_recv()?;
    state.pending.pop_front();
    assert!(
        state
            .finish(job, Err(anyhow::anyhow!("USB disconnected")))
            .is_err()
    );
    assert_eq!(state.lights().unwrap().effect, 2);
    Ok(())
}
#[test]
fn rear_lighting_preserves_other_zones_and_checks_writes() -> Result<()> {
    let mut m = Mock::new();
    m.led[94] = 7;
    m.led[122] = 31;
    let mut light = read_all(&mut m)?.lighting.unwrap();
    light.colors[0] = 0xabcdef;
    light.colors[8] = 0x123456;
    execute(&mut m, &Job::Lighting(light))?;
    assert_eq!(&m.led[94..98], &[7, 0xab, 0xcd, 0xef]);
    assert_eq!(&m.led[119..123], &[0x12, 0x34, 0x56, 31]);
    assert_eq!(m.led[17], 40);
    execute(&mut m, &Job::Lighting(light))?;
    assert_eq!(m.writes.len(), 1);
    light.effect = 24;
    execute(&mut m, &Job::Lighting(light))?;
    assert_eq!((m.led[12], m.led[13], m.led[21]), (24, 255, 128));
    m.ignore = true;
    light.effect = 26;
    assert!(execute(&mut m, &Job::Lighting(light)).is_err());
    light.effect = 255;
    assert!(execute(&mut m, &Job::Lighting(light)).is_err());
    assert_eq!(m.writes.len(), 3);
    Ok(())
}
#[test]
fn shortcut_switch_preserves_bindings_and_releases_keys() -> Result<()> {
    let mut s = State::new(null_mut(), null_mut(), false);
    let name = "shortcut-switch-test.json";
    let binding = json!({"Key":VK_F24, "Modifiers":7, "Caption":"Ctrl + Alt + Shift + F24"});
    s.prefs = state::Stored::load(name, json!({"Shortcuts":{}, "GKey":"Open settings"}), true);
    assert!(s.shortcuts_enabled());
    let i = desktop::ACTIONS.len() - 1;
    let key = desktop::ACTIONS[i].1;
    s.shortcut(i, binding.clone())?;
    assert!(s.registered[i]);
    s.recording = Some(i);
    let toggle = Act::Command("shortcuts_enabled");
    let mut ui = Ui::default();
    ui.act(&mut s, toggle.clone(), R::default())?;
    assert!(s.recording.is_none() && !s.shortcuts_enabled() && !s.registered[i]);
    assert!(s.shortcut(i, serde_json::Value::Null).is_err());
    let saved: serde_json::Value = read(&root().join(name))?;
    assert_eq!(saved["ShortcutsEnabled"], false);
    assert_eq!(saved["GKey"], "Open settings");
    assert_eq!(saved["Shortcuts"][key], binding);
    ui.act(&mut s, toggle, R::default())?;
    assert!(s.shortcuts_enabled() && s.registered[i]);
    s.shortcut(i, serde_json::Value::Null)?;
    assert!(!s.registered[i]);
    Ok(())
}
#[test]
fn qrx_shortcuts_and_picture_modes() -> Result<()> {
    let mut s = State::new(null_mut(), null_mut(), false);
    let (tx, rx) = std::sync::mpsc::channel();
    s.engine.tx = tx;
    s.online = true;
    s.snap = read_all(&mut Mock::new())?;
    assert_eq!(picture_modes(Some(false)).count(), 13);
    assert_eq!(picture_modes(Some(true)).count(), 10);
    for &(tab, title) in desktop::ACTIONS {
        assert!(
            catalog::INDEX
                .iter()
                .any(|r| r.page == 7 && r.tab == tab && r.title == title)
        );
    }
    for (name, k, n) in [
        ("Use 24.5″ mode", "ScreenSize", 7),
        ("Switch to HDMI 2", "InputSource", 1),
        ("KVM · USB-C", "KVM", 2),
        ("Enable DSC", "DSC", 1),
        ("Toggle Optix Scope", "OptixScope", 1),
        ("Toggle Smart Crosshair", "Crosshair", 1),
    ] {
        s.trigger(name, false)?;
        assert_eq!(s.drafts.remove(k), Some(n));
    }
    let mut monitor = Mock::new();
    monitor.values.insert("HDR".into(), 1);
    monitor.family = PRO;
    monitor.values.insert(PRO.into(), 0);
    assert_eq!(mode(&mut monitor)?, (GAME, 0));
    monitor.missed_modes = 4;
    let Event::State(switched) = execute(&mut monitor, &Job::Mode(PRO.into(), 2))? else {
        panic!()
    };
    assert_eq!(switched.active, Some(PRO));
    assert_eq!(switched.values[PRO], 2);
    s.snap.active = Some(PRO);
    s.snap.hdr = Some(true);
    s.snap.values.insert(PRO.into(), 3);
    s.trigger("Cycle picture mode", false)?;
    assert!(matches!(rx.try_recv()?,Job::Mode(f,7) if f==PRO));
    Ok(())
}
#[test]
fn hardware_steps_and_dependencies() -> Result<()> {
    let mut m = Mock::new();
    for (k, allowed) in [
        ("OSDTimeOut", vec![5, 10, 15, 20, 25, 30]),
        ("RGBBrightness", vec![20, 40, 60, 80, 100]),
    ] {
        assert_eq!(
            (0..=100).filter(|&v| valid(k, v)).collect::<Vec<_>>(),
            allowed
        );
        assert!(execute(&mut m, &Job::Write(one(k, 21))).is_err());
    }
    let mut values = one("Brightness", 66);
    values.insert("FPSCounterLoc".into(), 1);
    assert!(execute(&mut m, &Job::Write(values)).is_err());
    assert!(m.writes.is_empty());
    execute(&mut m, &Job::Write(one("OSDTimeOut", 25)))?;
    assert_eq!(m.writes[0], b"5b00820025\r");
    for (k, n) in [
        ("HDR", 1),
        ("PIPPBPOff", 1),
        ("PIPPBPOff", 2),
        ("EyeCare", 1),
        ("Crosshair", 1),
        ("MysticLight", 1),
        ("FPSCounter", 1),
        ("StaticScreenDetection", 1),
    ] {
        m.values.insert(k.into(), n);
        let s = read_all(&mut m)?;
        for key in DATA
            .limits
            .keys()
            .filter(|key| !matches!(key.as_str(), GAME | PRO))
        {
            assert_eq!(
                s.reason(key),
                read_context(&mut m, key)?.reason(key),
                "{key}"
            );
        }
    }
    Ok(())
}
#[test]
fn reset_preserves_named_presets() -> Result<()> {
    let dir = root().join(uuid::Uuid::new_v4().to_string());
    save(&dir.join("modes/test.json"), &55)?;
    save(&dir.join("presets.json"), &75)?;
    archive_modes(&dir)?;
    archive_modes(&dir)?;
    assert!(!dir.join("modes").exists());
    assert_eq!(read::<i32>(&dir.join("presets.json"))?, 75);
    Ok(())
}
#[test]
fn validate_before_writing() -> Result<()> {
    let mut m = Mock::new();
    m.values.insert("HDR".into(), 1);
    for j in [
        Job::Write(one("Brightness", 51)),
        Job::Write(one("Gamma", 3)),
        Job::Write(one("HueG", 49)),
        Job::Write(one("PIPPBPOff", 2)),
        Job::Write(one("Contrast", 101)),
        Job::Write(one("MysticLight", 20)),
        Job::Mode(PRO.into(), 8),
        Job::Mode(PRO.into(), 0),
        Job::Mode(PRO.into(), 4),
        Job::Action("unknown".into()),
        Job::Restore(
            json!({"format":"mpg271qrx-v1","mode":{"GamingMode":2},"signal":1,"settings":{"Sharpness":2,"InputSource":2}}),
            "bad".into(),
        ),
    ] {
        assert!(execute(&mut m, &j).is_err(), "{j:?}");
    }
    m.values.insert("HDR".into(), 0);
    m.values.insert(GAME.into(), 1);
    m.values.insert("SaturationG".into(), 160);
    assert!(execute(&mut m, &Job::Write(one("SaturationR", 49))).is_err());
    assert!(m.writes.is_empty());
    Ok(())
}
#[test]
fn preset_round_trip() -> Result<()> {
    let mut m = Mock::new();
    let mut p = Profile::capture(&read_all(&mut m)?)?;
    p.mode = one(PRO, 4);
    p.settings.insert("Brightness".into(), 45);
    p.settings.insert("SaturationR".into(), 25);
    execute(
        &mut m,
        &Job::Restore(serde_json::to_value(&p)?, "Art".into()),
    )?;
    assert_eq!(m.values["Brightness"], 45);
    assert_eq!(m.values["SaturationR"], 50);
    assert_eq!(m.writes[0], b"5b00300004\r");
    execute(&mut m, &Job::Mode(GAME.into(), 0))?;
    assert_eq!(m.values["Brightness"], 31);
    let Event::Profiles(rows, _) = execute(&mut m, &Job::Export)? else {
        panic!()
    };
    let f = root().join("bundle.json");
    save(
        &f,
        &json!({"format":"qrx-profiles-v1","profiles":rows.iter().map(|p|&p.0).collect::<Vec<_>>()}),
    )?;
    assert_eq!(import_file(&f)?.len(), 2);
    Ok(())
}
#[test]
fn catalog_coverage() {
    let mut seen = std::collections::BTreeSet::new();
    for k in DATA.queries.keys() {
        assert!(seen.insert(&DATA.queries[k]));
        assert_eq!(DATA.queries[k].len(), 5);
        assert!(DATA.labels.contains_key(k));
    }
    for (k, &[lo, hi]) in &DATA.limits {
        assert!(DATA.queries.contains_key(k) || channel(k).is_some());
        assert!(lo >= 0 && lo < hi && hi <= 100);
        assert!(!catalog::search(&DATA.labels[k]).is_empty(), "{}", k);
        if let Some(a) = DATA.choices.get(k) {
            assert_eq!(a.len(), (hi + 1) as usize);
        }
    }
}
#[test]
#[ignore]
fn read_device() -> Result<()> {
    let mut t = usb::Usb::open()?;
    let start = Instant::now();
    let s = read_all(&mut t)?;
    println!(
        "MPG 271QRX · FW {} · {}/{} controls · {:?} · {} Hz · {:.0} ms",
        s.firmware,
        s.values.len(),
        DATA.queries.len() + CHANNELS.len() * 3,
        s.hdr,
        s.values["RefreshRateHz"],
        start.elapsed().as_secs_f64() * 1000.
    );
    for (k, n) in &s.values {
        if k == PRO && s.active == Some(GAME) && *n == 0 {
            continue;
        }
        if DATA.limits.contains_key(k) && s.color_restriction(k).is_none() {
            assert!(valid(k, *n), "{k} outside range {n}");
        }
    }
    assert_eq!(s.values.len(), DATA.queries.len() + CHANNELS.len() * 3);
    let p = Profile::capture(&s)?;
    assert!(!p.settings.is_empty());
    println!(
        "V34 lighting active effect {:?}",
        s.lighting.map(|l| l.effect)
    );
    let hdr = desktop::windows_hdr(false);
    println!(
        "Windows HDR {hdr:?} · {} · menu timeout {} s",
        catalog::value("DisplayHDR", s.values["DisplayHDR"]),
        s.values["OSDTimeOut"]
    );
    Ok(())
}
#[test]
fn layout_coverage() {
    for l in desktop::LAYOUTS.iter() {
        let area = [-2560, -30, 0, 1370];
        let mut sum = 0;
        for z in &l.zones {
            let [x, y, r, b] = desktop::bounds(*z, area);
            sum += (r - x) * (b - y)
        }
        assert_eq!(sum, 2560 * 1400, "{}", l.name)
    }
}
#[test]
fn render_pages() -> Result<()> {
    unsafe {
        CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED as _);
        let h = CreateWindowExW(
            0,
            wide("STATIC").as_ptr(),
            null(),
            WS_POPUP,
            0,
            0,
            1500,
            1020,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!h.is_null());
        let mut s = State::new(h, h, false);
        let mut surf = Surface::new(h, false);
        let mut tray = Surface::new(h, true);
        surf.paint(&s)?;
        s.snap.values = one("Brightness", 40);
        s.snap.hdr = Some(false);
        surf.paint(&s)?;
        assert!(
            surf.u
                .spots
                .iter()
                .any(|v| matches!(&v.action, Act::Slider(k, ..) if k == "Brightness"))
        );
        s.online = true;
        s.snap = read_all(&mut Mock::new())?;
        s.timer = true;
        s.reported = true;
        for (key, n) in [
            ("FPSCounter", 1),
            ("FPSCounterLoc", 4),
            ("GameTimerCounterLoc", 4),
            ("Crosshair", 1),
            ("PIPPBPOff", 1),
            ("PIPLoc", 4),
        ] {
            s.snap.values.insert(key.into(), n);
        }
        s.workspace.screens.push(desktop::Display {
            id: 0,
            name: "Test".into(),
            msi: true,
            bounds: [0, 0, 2560, 1440],
            work: [0, 0, 2560, 1400],
        });
        s.connection = "USB connected".into();
        s.workspace.resize(10);
        s.library.data.presets.push(state::Preset {
            name: "Test".into(),
            id: "1".into(),
            profile: json!({"Brightness":55}),
        });
        let mut overlays = std::collections::BTreeSet::new();
        for (w, height) in [(1500, 1020), (760, 530)] {
            SetWindowPos(
                h,
                null_mut(),
                0,
                0,
                w,
                height,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSENDCHANGING,
            );
            for (i, page) in catalog::DATA.pages.iter().enumerate() {
                s.page = i;
                let tabs = page
                    .sections
                    .iter()
                    .map(|s| &s.tab)
                    .collect::<std::collections::BTreeSet<_>>();
                for idx in 0..tabs.len().max(1) {
                    s.tabs[i] = idx;
                    surf.u.scroll = 0.;
                    surf.paint(&s)?;
                    assert!(
                        surf.u
                            .spots
                            .iter()
                            .any(|spot| spot.action == Act::Command("close"))
                    );
                    for spot in &surf.u.spots {
                        if let Act::Place(o, _) = spot.action {
                            overlays.insert(o);
                        }
                        assert!(
                            spot.rect.0 >= 0.
                                && spot.rect.right() <= surf.u.w + 0.01
                                && spot.rect.bottom() <= surf.u.h + 0.01,
                            "control outside window on {}: {:?}",
                            page.name,
                            spot
                        );
                        if matches!(spot.action, Act::Tab(_)) {
                            assert!(
                                spot.rect.right() <= surf.u.w - 27.,
                                "tab overflow on {}: {:?}",
                                page.name,
                                spot
                            );
                        }
                    }
                    surf.u.scroll = surf.u.max;
                    surf.paint(&s)?;
                }
            }
        }
        assert_eq!(
            overlays,
            [
                Overlay::Counter,
                Overlay::Timer,
                Overlay::Aim,
                Overlay::Inset
            ]
            .into()
        );
        s.page = 0;
        s.snap.hdr = Some(true);
        s.snap.active = None;
        surf.u.reset();
        surf.paint(&s)?;
        assert!(surf.u.spots.iter().any(|spot| matches!(&spot.action,
            Act::Menu(items, _) if items.len() == 10 && items.iter().all(|(_, a)| matches!(a, Act::Mode(..)))
        )));
        s.snap = read_all(&mut Mock::new())?;
        for fallback in [false, true] {
            if fallback {
                surf.c = None;
                surf.c = Some(Canvas::new(h, true)?);
            }
            s.groups.fill(true);
            s.page = 0;
            s.tabs[0] = 0;
            surf.u.reset();
            surf.u.reduced_motion = true;
            surf.u.wheel_lines = Some(3);
            surf.paint(&s)?;
            let b = R(428., 200., 186., 32.);
            surf.u.act(
                &mut s,
                Act::Menu(view::options("test", (0..120).map(|i| i.to_string())), 0),
                b,
            )?;
            surf.paint(&s)?;
            surf.u.wheel(-1.);
            surf.paint(&s)?;
            let u = &mut surf.u;
            let vp = u.viewport(Region::Menu);
            u.pointer = (vp.0 + 12., vp.1 + 16.);
            assert_eq!(u.hit().unwrap().action, Act::Select("test", 3));
            assert!(u.spots.iter().all(|v| matches!(
                v.action,
                Act::Select("test", _) | Act::Scroll(Region::Menu)
            ) && v.rect.1 >= vp.1
                && v.rect.bottom() <= vp.bottom() + 0.01));
            u.key(&mut s, VK_END, false)?;
            surf.paint(&s)?;
            surf.u.pointer = (vp.0 + 12., vp.bottom() - 16.);
            assert_eq!(surf.u.hit().unwrap().action, Act::Select("test", 119));
            surf.u.key(&mut s, VK_ESCAPE, false)?;
            assert!(surf.u.popup.is_none());
        }
        SetWindowPos(h, null_mut(), 0, 0, 350, 249, SWP_NOZORDER | SWP_NOACTIVATE);
        tray.paint(&s)?;
        assert!(
            tray.u
                .spots
                .iter()
                .any(|v| matches!(&v.action,Act::Slider(k,..) if k=="Brightness"))
        );
        let canvas = surf.c.as_ref().unwrap();
        let mut u = Ui::default();
        let mut test_state = State::new(h, h, false);
        test_state.online = true;
        let (tx, rx) = std::sync::mpsc::channel();
        test_state.engine.tx = tx;
        let screen = R(30., 10., 320., 180.);
        let placement =
            view::Placement::new(screen, (36., 22.), test_state.coordinates(Overlay::Counter));
        u.spots.push(view::Spot {
            rect: R(30., 50., 320., 140.),
            action: Act::Place(Overlay::Counter, placement),
        });
        u.pointer = (placement.marker.0 + 2., placement.marker.1 + 4.);
        u.mouse_down(&mut test_state, canvas)?;
        assert_eq!(test_state.coordinates(Overlay::Counter).0, [102, 38]);
        u.motion(&mut test_state, 400., 220.)?;
        assert!(rx.try_recv().is_err());
        u.key(&mut test_state, VK_ESCAPE, false)?;
        u.mouse_up(&mut test_state, canvas)?;
        assert!(rx.try_recv().is_err());
        u.pointer = (349., 189.);
        u.mouse_down(&mut test_state, canvas)?;
        u.motion(&mut test_state, 360., -10.)?;
        assert!(rx.try_recv().is_err());
        u.mouse_up(&mut test_state, canvas)?;
        assert!(matches!(
            rx.try_recv()?,
            Job::Position(Overlay::Counter, 205, 0)
        ));
        u.key(&mut test_state, VK_DOWN, false)?;
        test_state.finish_move()?;
        assert!(matches!(
            rx.try_recv()?,
            Job::Position(Overlay::Counter, 205, 1)
        ));
        assert!(rx.try_recv().is_err());
        let mut monitor = Mock::new();
        test_state.snap = read_all(&mut monitor)?;
        u.drag = Some(view::Spot {
            rect: R(0., 0., 218., 32.),
            action: Act::Slider("Brightness".into(), 0, 100, 31),
        });
        u.motion(&mut test_state, 60., 16.)?;
        u.motion(&mut test_state, 159., 16.)?;
        assert!(rx.try_recv().is_err());
        u.mouse_up(&mut test_state, canvas)?;
        execute(&mut monitor, &rx.try_recv()?)?;
        assert_eq!(monitor.writes, [b"5b00400075\r".to_vec()]);
        assert!(rx.try_recv().is_err());
        drop(tray);
        drop(surf);
        DestroyWindow(h);
        CoUninitialize();
        Ok(())
    }
}

#[test]
fn serial_matches_windows_edid_formats() -> Result<()> {
    let mut edid = [0u8; 128];
    assert!(desktop::serial_from_edid(&edid[..16]).is_err());
    assert!(desktop::serial_from_edid(&edid).is_err());
    edid[12..16].copy_from_slice(&12345678u32.to_le_bytes());
    assert_eq!(desktop::serial_from_edid(&edid)?, "12345678");
    edid[57] = 255;
    edid[59..66].copy_from_slice(b"AB-123\n");
    assert_eq!(desktop::serial_from_edid(&edid)?, "AB-123");
    Ok(())
}

#[test]
fn import_rejects_duplicate_keys() -> Result<()> {
    let p = root().join("duplicates.json");
    fs::create_dir_all(root())?;
    fs::write(&p, br#"{"Brightness":150,"Brightness":50}"#)?;
    assert!(import_file(&p).is_err());
    fs::write(&p, br#"{"Brightness":25}"#)?;
    assert!(import_file(&p).is_err());
    Ok(())
}
#[test]
fn foreground_and_hdr_gate() -> Result<()> {
    let mut s = State::new(null_mut(), null_mut(), false);
    let (tx, rx) = std::sync::mpsc::channel();
    s.engine.tx = tx;
    s.online = true;
    s.snap.hdr = Some(false);
    let id = uuid::Uuid::new_v4().to_string();
    s.library.data.presets.push(state::Preset{id:id.clone(),name:"Cinema".into(),profile:json!({"format":"mpg271qrx-v1","mode":{"GamingMode":1},"signal":1,"settings":{"Sharpness":2}})});
    s.library.data.preset_links.insert("Mövie.exe".into(), id);
    assert!(s.link_for("MÖVIE.EXE".into())?);
    assert!(matches!(rx.try_recv(), Ok(Job::Refresh)));
    assert!(s.activity.contains("Waiting for HDR"));
    s.pending.pop_front();
    s.snap.hdr = Some(true);
    assert!(s.link_for("Mövie.exe".into())?);
    let job = rx.try_recv()?;
    assert!(matches!(job, Job::Restore(..)));
    s.pending.pop_front();
    s.finish(job, Ok(Event::State(s.snap.clone())))?;
    assert!(s.activity.contains("Applied Cinema"));
    assert!(!s.link_for("Mövie.exe".into())?);
    assert!(!s.link_for("Other.exe".into())?);
    assert!(rx.try_recv().is_err());
    assert!(s.link_for("Mövie.exe".into())?);
    let job = rx.try_recv()?;
    assert!(matches!(job, Job::Restore(..)));
    s.pending.pop_front();
    assert!(s.finish(job, Err(anyhow::anyhow!("USB timeout"))).is_err());
    assert!(matches!(rx.try_recv(), Ok(Job::Refresh)));
    s.pending.pop_front();
    assert!(!s.link_for("Mövie.exe".into())?);
    assert!(rx.try_recv().is_err());
    Ok(())
}

#[test]
fn failed_submission_keeps_preset_name() {
    let mut s = State::new(null_mut(), null_mut(), false);
    s.online = true;
    let mut u = Ui::default();
    u.act(&mut s, Act::Command("new"), R::default()).unwrap();
    u.type_text("Movie");
    assert!(u.act(&mut s, Act::Command("save"), R::default()).is_err());
    assert_eq!(u.get("name"), "Movie");
    assert_eq!(s.editor.as_deref(), Some(""));
    assert!(s.pending.is_empty() && !s.online);
}
#[test]
fn stale_button_presses_and_disconnect() -> Result<()> {
    let mut s = State::new(null_mut(), null_mut(), false);
    s.online = true;
    s.prefs.data["GKey"] = json!("Open settings");
    s.key_revision = 1;
    let key = |s: &mut State, revision, down| s.finish(Job::GKey(revision), Ok(Event::Key(down)));
    assert!(key(&mut s, 0, true)?.is_none());
    assert!(key(&mut s, 1, true)?.is_none());
    assert!(key(&mut s, 1, false)?.is_none());
    assert_eq!(key(&mut s, 1, true)?.as_deref(), Some("Open settings"));
    assert!(key(&mut s, 1, true)?.is_none());
    s.drafts = one("Brightness", 40);
    s.flush_at = Some(Instant::now());
    s.finish(Job::Refresh, Err(anyhow::anyhow!("USB disconnected")))?;
    assert!(s.drafts.is_empty() && s.flush_at.is_none());
    assert!(!s.online && !s.pressed);
    assert!(key(&mut s, 1, true)?.is_none());
    let basic = Snapshot {
        values: one("Brightness", 40),
        hdr: Some(false),
        ..Default::default()
    };
    let unplugged = anyhow::anyhow!("USB disconnected");
    s.finish(Job::Refresh, Ok(Event::Basic(basic, unplugged)))?;
    assert!(!s.online && s.connection == "USB disconnected");
    s.stage("Brightness", 55)?;
    assert!(s.stage("InputSource", 1).is_err());
    Ok(())
}

#[test]
fn text_selection_and_unicode() {
    let mut u = Ui::default();
    u.edit("name", "Design".into());
    u.mark = 1;
    u.type_text("é");
    assert_eq!(u.get("name"), "Dé");
    for unit in "🎨".encode_utf16() {
        u.type_unit(unit);
    }
    assert_eq!(u.get("name"), "Dé🎨");
    u.mark = u.caret;
    u.caret = 3;
    u.type_text("mo");
    assert_eq!(u.get("name"), "Démo");
    u.edit("min0", "100".into());
    u.mark = 0;
    u.type_text("a");
    assert_eq!(u.get("min0"), "100");
    u.type_text("31");
    assert_eq!(u.get("min0"), "31");
}

#[test]
fn scroll_timing_across_refresh_rates() {
    let start = Instant::now();
    for hz in [24, 60, 144, 360, 540] {
        let mut u = Ui {
            max: 900.,
            ..Default::default()
        };
        view::Motion::wheel(&mut u.scroll_motion, &mut u.scroll, 48., u.max, true, start);
        for n in 0..=(hz + 9) / 10 {
            let t = start + Duration::from_secs_f64(n as f64 / hz as f64);
            let last = u.scroll;
            u.advance(t);
            assert!((last..=48.).contains(&u.scroll), "{hz} Hz");
        }
        assert_eq!(u.scroll, 48.);
        assert!(!u.animating());
        let start = start + Duration::from_secs(1);
        for n in 0..8 {
            view::Motion::wheel(
                &mut u.scroll_motion,
                &mut u.scroll,
                48.,
                u.max,
                true,
                start + Duration::from_millis(3 * n),
            );
        }
        let now = start + Duration::from_millis(25);
        u.advance(now);
        let before = u.scroll;
        view::Motion::wheel(&mut u.scroll_motion, &mut u.scroll, -48., u.max, true, now);
        assert_eq!(before, u.scroll);
        u.advance(now + Duration::from_secs_f64(1. / hz as f64));
        assert!(u.scroll < before, "reversal at {hz} Hz");
        u.advance(now + Duration::from_millis(95));
        assert!(!u.animating());
    }
}
#[test]
fn wheel_preferences_and_precision() {
    let mut u = Ui {
        max: 1000.,
        h: 620.,
        pointer: (600., 300.),
        wheel_lines: Some(0),
        ..Default::default()
    };
    u.wheel(-1.);
    assert!(!u.scrolling());
    u.wheel_lines = Some(4);
    for _ in 0..8 {
        u.wheel(-0.125);
    }
    assert_eq!(u.scroll, 64.);
    assert!(u.scroll_motion.is_none());
    u.composited = true;
    assert!(u.settle(Instant::now() + Duration::from_millis(80)));
    assert!(!u.composited);
    u.reduced_motion = true;
    u.wheel_lines = Some(u32::MAX);
    u.wheel(-1.);
    assert_eq!(u.scroll, 636.);
    u.wheel(-1.);
    assert_eq!(u.scroll, u.max);
    u.wheel(3.);
    assert_eq!(u.scroll, 0.);
    assert!(!u.animating());
}
#[test]
fn scrolling_and_dragging() -> Result<()> {
    let mut ui = Ui {
        max: 900.,
        nav_max: 60.,
        wheel_lines: Some(3),
        h: 620.,
        pointer: (500., 200.),
        ..Default::default()
    };
    ui.wheel(-1.);
    ui.reset();
    ui.advance(Instant::now() + Duration::from_secs(1));
    assert_eq!(ui.scroll, 0.);
    ui.reduced_motion = true;
    ui.wheel(-1.);
    assert_eq!(ui.scroll, 48.);
    let mut state = State::new(null_mut(), null_mut(), false);
    let vp = ui.viewport(view::Region::Page);
    let (size, ratio) = view::thumb(vp.3, ui.max);
    let y = vp.1 + ratio * ui.scroll;
    ui.drag = Some(view::Spot {
        rect: R(990., y, 12., size),
        action: Act::Scroll(view::Region::Page),
    });
    ui.thumb_offset = 9.;
    ui.motion(&mut state, 996., y + 9.)?;
    assert!((ui.scroll - 48.).abs() < 0.01);
    Ok(())
}

#[test]
fn native_window_lifecycle() {
    unsafe {
        CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED as _);
        let class = wide("OpenGamingControl.TestFrame");
        let instance = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            ..Default::default()
        };
        assert_ne!(RegisterClassW(&wc), 0);
        let h = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class.as_ptr(),
            wide("Frame test").as_ptr(),
            MAIN_STYLE,
            -16000,
            -16000,
            1060,
            750,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        assert!(!h.is_null());
        let cloak = 1i32;
        DwmSetWindowAttribute(h, DWMWA_CLOAK as _, (&raw const cloak).cast(), 4);
        let mut s = State::new(h, null_mut(), false);
        s.online = true;
        s.snap = read_all(&mut Mock::new()).unwrap();
        let app = App {
            main: Surface::new(h, false),
            flyout: Surface {
                hwnd: null_mut(),
                c: None,
                u: Ui::default(),
                quick: true,
            },
            state: s,
            taskbar: 0xfffe,
            blink: Instant::now(),
            icon: true,
            timer_ms: 35,
            frames: FrameClock::new(h),
        };
        APP.with(|a| a.replace(Some(app)));
        assert_eq!(GetWindowLongW(h, GWL_STYLE) as u32 & WS_CAPTION, 0);
        ShowWindow(h, SW_SHOWNOACTIVATE);
        let dpi = scale(h);
        for (width, height) in [(1500., 1020.), (760., 530.)] {
            assert_ne!(
                SetWindowPos(
                    h,
                    null_mut(),
                    -16000,
                    -16000,
                    (width * dpi) as i32,
                    (height * dpi) as i32,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                ),
                0
            );
            InvalidateRect(h, null(), 0);
            UpdateWindow(h);
            let mut client = RECT::default();
            assert_ne!(GetClientRect(h, &mut client), 0);
            APP.with(|a| {
                let a = a.borrow();
                let app = a.as_ref().unwrap();
                let ui = &app.main.u;
                assert!(app.main.c.is_some(), "{}", app.state.error);
                assert_eq!(
                    (ui.w, ui.h),
                    (client.right as f32 / dpi, client.bottom as f32 / dpi)
                );
                for key in ["min", "max", "close", "repo"] {
                    let mut buttons = ui.spots.iter().filter(|s| s.action == Act::Command(key));
                    let button = buttons.next().expect("missing title bar button").rect;
                    assert!(button.right() <= ui.w && button.bottom() <= ui.h);
                    assert!(buttons.next().is_none(), "duplicate {key} button");
                }
            });
        }
        SendMessageW(h, UPDATE_AVAILABLE, 0, 0);
        UpdateWindow(h);
        APP.with(|a| {
            let a = a.borrow();
            let ui = &a.as_ref().unwrap().main.u;
            assert!(ui.spots.iter().any(|s| s.action == Act::Command("update")));
        });
        let caption = |right: i32, expected: u32, command: u32| {
            let mut size = RECT::default();
            GetClientRect(h, &mut size);
            let pos =
                ((17. * dpi) as isize) << 16 | (size.right - (right as f32 * dpi) as i32) as isize;
            SendMessageW(h, WM_LBUTTONDOWN, 1, pos);
            SendMessageW(h, WM_LBUTTONUP, 0, pos);
            let mut message = MSG::default();
            assert_ne!(
                PeekMessageW(&mut message, h, expected, expected, PM_REMOVE),
                0,
                "missing caption action {command}"
            );
            assert_eq!(message.wParam as u32, command);
        };
        APP.with(|a| {
            let mut data = a.borrow_mut();
            let app = data.as_mut().unwrap();
            let u = &mut app.main.u;
            u.popup = Some(Popup::new(
                R(500., 230., 194., 32.),
                u.w,
                u.h,
                view::options("test", vec!["item"; 100]),
                1,
            ));
            app.main.paint(&app.state).unwrap();
            assert!(app.main.u.popup.is_some());
        });
        caption(115, WM_SYSCOMMAND, SC_MINIMIZE);
        APP.with(|a| assert!(a.borrow().as_ref().unwrap().main.u.popup.is_none()));
        caption(69, WM_SYSCOMMAND, SC_MAXIMIZE);
        caption(23, WM_CLOSE, 0);
        APP.with(|a| {
            let mut data = a.borrow_mut();
            let app = data.as_mut().unwrap();
            app.state.serial = Some(("TEST-SERIAL".into(), Instant::now()));
        });
        SendMessageW(h, WM_ACTIVATE, 0, 0);
        APP.with(|a| assert!(a.borrow().as_ref().unwrap().state.serial.is_none()));
        let composed = APP.with(|a| {
            a.borrow()
                .as_ref()
                .unwrap()
                .main
                .c
                .as_ref()
                .unwrap()
                .composed()
        });
        let (jobs, requests) = std::sync::mpsc::channel();
        let (results, replies) = std::sync::mpsc::channel();
        let snapshot = APP.with(|a| {
            let mut data = a.borrow_mut();
            let app = data.as_mut().unwrap();
            app.state.engine.tx = jobs;
            app.state.engine.rx = replies;
            app.state.snap.clone()
        });
        SendMessageW(h, WM_DISPLAYCHANGE, 32, (768 << 16) | 1024);
        assert!(matches!(requests.try_recv(), Ok(Job::Refresh)));
        results.send(Ok(Event::State(snapshot))).unwrap();
        SendMessageW(h, ENGINE, 0, 0);
        APP.with(|a| {
            let data = a.borrow();
            let app = data.as_ref().unwrap();
            assert_eq!(app.main.c.as_ref().unwrap().composed(), composed);
        });
        UpdateWindow(h);
        ShowWindow(h, SW_SHOWMINNOACTIVE);
        assert_ne!(IsIconic(h), 0);
        ShowWindow(h, SW_SHOWNOACTIVATE);
        assert_eq!(IsIconic(h), 0);
        UpdateWindow(h);
        SendMessageW(h, WM_CLOSE, 0, 0);
        assert_eq!(IsWindowVisible(h), 0);
        APP.with(|a| assert!(a.borrow().as_ref().unwrap().main.c.is_some()));
        ShowWindow(h, SW_SHOWNOACTIVATE);
        UpdateWindow(h);
        APP.with(|a| assert!(a.borrow().as_ref().unwrap().main.c.is_some()));
        SendMessageW(h, WM_POWERBROADCAST, PBT_APMSUSPEND as _, 0);
        assert!(requests.try_recv().is_err());
        APP.with(|a| {
            let data = a.borrow();
            let app = data.as_ref().unwrap();
            assert!(app.state.serial.is_none());
            assert!(app.main.u.focus.is_none());
            assert_eq!(app.timer_ms, 0);
        });
        SendMessageW(h, WM_POWERBROADCAST, PBT_APMRESUMEAUTOMATIC as _, 0);
        assert!(matches!(requests.try_recv(), Ok(Job::Refresh)));
        assert!(requests.try_recv().is_err());
        drop(results);
        drop(requests);
        APP.with(|a| {
            let mut data = a.borrow_mut();
            let app = data.as_mut().unwrap();
            assert!(app.events().unwrap());
            assert!(app.state.pending.is_empty());
            assert!(!app.state.online);
            assert!(app.state.error.contains("worker stopped"));
        });
        APP.with(|a| a.replace(None));
        DestroyWindow(h);
        UnregisterClassW(class.as_ptr(), instance);
        CoUninitialize();
    }
}
#[test]
fn popup_placement_and_keyboard_navigation() -> Result<()> {
    let mut s = State::new(null_mut(), null_mut(), false);
    for (w, h, y, n) in [
        (760., 530., 48., 1),
        (760., 530., 495., 101),
        (1500., 1020., 510., 12),
    ] {
        let anchor = R(w - 236., y, 220., 32.);
        let mut u = Ui {
            w,
            h,
            ..Default::default()
        };
        let p = Popup::new(anchor, w, h, view::options("test", vec!["item"; n]), n / 2);
        assert!(p.r.0 >= 8. && p.r.right() <= w - 8. && p.r.1 >= 48. && p.r.bottom() <= h - 8.);
        assert!(p.r.bottom() <= anchor.1 || p.r.1 >= anchor.bottom());
        assert!(p.count() >= 1 && p.count() <= n);
        u.popup = Some(p);
        for key in [VK_HOME, VK_NEXT, VK_DOWN, VK_PRIOR, VK_UP, VK_END] {
            u.key(&mut s, key, false)?;
            let p = u.popup.as_ref().unwrap();
            let y = p.sel as f32 * Popup::ROW - p.offset;
            assert!(y >= 0. && y < p.count() as f32 * Popup::ROW);
            assert!((0.0..=p.max()).contains(&p.offset));
        }
        assert_eq!(u.popup.as_ref().unwrap().sel, n - 1);
        if u.popup.as_ref().unwrap().max() > 0. {
            u.popup.as_mut().unwrap().offset = 0.;
            u.key(&mut s, VK_RETURN, false)?;
            let p = u.popup.as_ref().unwrap();
            assert_eq!(p.max(), p.offset);
        }
        u.key(&mut s, VK_ESCAPE, false)?;
        assert!(u.popup.is_none());
    }
    Ok(())
}

#[test]
fn wheel_routes_to_sidebar_page_and_menu() {
    let mut u = Ui {
        w: 760.,
        h: 530.,
        max: 3600.,
        nav_max: 200.,
        pointer: (75., 208.),
        wheel_lines: Some(3),
        ..Default::default()
    };
    u.wheel(-1.);
    u.pointer.0 = 380.;
    u.wheel(-1.);
    u.advance(Instant::now() + Duration::from_secs(1));
    assert_eq!((u.nav, u.scroll), (48., 48.));
    u.popup = Some(Popup::new(
        R(500., 210., 172., 32.),
        u.w,
        u.h,
        view::options("test", vec!["Item"; 101]),
        0,
    ));
    u.wheel(-1.);
    u.advance(Instant::now() + Duration::from_secs(1));
    assert_eq!(u.position(Region::Menu).0, 102.);
    assert_eq!(u.popup.as_ref().unwrap().sel, 0);
    u.dismiss_popup();
    assert_eq!((u.nav, u.scroll), (48., 48.));
    assert!(!u.scrolling());
}
#[test]
fn search_opens_the_requested_overlay() -> Result<()> {
    let mut s = State::new(null_mut(), null_mut(), false);
    let mut u = Ui::default();
    for title in ["Show refresh rate", "Custom countdown"] {
        let i = catalog::INDEX
            .iter()
            .position(|h| h.title == title)
            .unwrap();
        u.act(&mut s, Act::Jump(i), R::default())?;
        assert_eq!((s.page, s.tabs[s.page]), (5, 1));
    }
    assert!(s.timer);
    Ok(())
}
#[test]
fn restore_and_position_maximized_then_minimized_window() -> Result<()> {
    unsafe {
        let (send, receive) = std::sync::mpsc::sync_channel(1);
        let window = std::thread::spawn(move || {
            let h = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                wide("STATIC").as_ptr(),
                wide("Placement fixture").as_ptr(),
                WS_OVERLAPPEDWINDOW,
                -16000,
                -16000,
                640,
                480,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            assert!(!h.is_null());
            let cloak = 1i32;
            assert!(DwmSetWindowAttribute(h, DWMWA_CLOAK as _, (&raw const cloak).cast(), 4) >= 0);
            ShowWindow(h, SW_SHOWMAXIMIZED);
            assert_ne!(IsZoomed(h), 0);
            ShowWindow(h, SW_SHOWMINNOACTIVE);
            assert_ne!(IsIconic(h), 0);
            send.send(h as isize).unwrap();
            SetTimer(h, 1, 5000, None);
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                if msg.message == WM_TIMER || msg.message == WM_CLOSE {
                    break;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            DestroyWindow(h);
        });
        let id = receive.recv_timeout(Duration::from_secs(5))?;
        let h = id as HWND;
        let w = desktop::Window {
            id,
            pid: std::process::id(),
            ..Default::default()
        };
        let work = desktop::displays()[0].work;
        let zone = desktop::bounds([0., 0., 0.5, 1.], work);
        let result = desktop::place(&w, zone, work);
        let normal = IsIconic(h) == 0 && IsZoomed(h) == 0;
        let mut r = RECT::default();
        GetWindowRect(h, &mut r);
        PostMessageW(h, WM_CLOSE, 0, 0);
        window.join().unwrap();
        result?;
        assert!(normal);
        assert_eq!([r.left, r.top, r.right, r.bottom], zone);
        assert!(desktop::place(&w, zone, work).is_err());
    }
    Ok(())
}
#[test]
fn six_axis_preserves_neighbors() -> Result<()> {
    let mut m = Mock::new();
    m.values.insert("HueR".into(), 19);
    m.values.insert("HueB".into(), 86);
    execute(&mut m, &Job::Write(one("HueG", 75)))?;
    assert_eq!(m.writes[0], b"5b004<0C{\x86\r");
    assert_eq!(m.values["HueR"], 19);
    assert_eq!(m.values["HueB"], 86);
    Ok(())
}
#[test]
fn overlay_placement_preserves_grip_and_reaches_edges() {
    let screen = R(20., 48., 360., 202.5);
    for o in [
        Overlay::Counter,
        Overlay::Timer,
        Overlay::Aim,
        Overlay::Inset,
    ] {
        let (w, h) = o.bounds(0);
        let size = if o == Overlay::Inset {
            (90., 50.625)
        } else {
            (36., 22.)
        };
        for xy in [[0, 0], [w / 2, h / 2], [w, h]] {
            let mut p = view::Placement::new(screen, size, (xy, [w, h]));
            let (x, y) = (p.marker.0 + 2., p.marker.1 + 5.);
            p.grab((x, y));
            assert_eq!(p.position((x, y)), xy);
            assert_eq!(p.position((-10., 0.)), [0, 0]);
            assert_eq!(p.position((400., 300.)), [w, h]);
        }
    }
}
#[test]
fn timer_and_overlay_commands() -> Result<()> {
    let mut m = Mock::new();
    assert!(start_timer(&mut m, 5, COUNTDOWNS).is_err());
    assert!(start_timer(&mut m, 1, [0, 1, 2, 3]).is_err());
    assert!(Overlay::Aim.send(&mut m, 1250, 684).is_err());
    assert!(m.writes.is_empty());
    execute(&mut m, &Job::Timer(2, [1, 90, 2700, 3600]))?;
    assert_eq!(m.writes[0], b"5b001f011N]0l020000000000\r");
    m.values.insert("Crosshair".into(), 1);
    Overlay::Aim.send(&mut m, 1250, 684)?;
    assert_eq!(m.writes[1], b"5b002<1250068400000000000\r");
    assert!(Overlay::Aim.send(&mut m, 2501, 684).is_err());
    m.values.insert("FPSCounterLoc".into(), 4);
    m.values.insert("GameTimerCounterLoc".into(), 4);
    Overlay::Counter.send(&mut m, 120, 70)?;
    Overlay::Timer.send(&mut m, 202, 77)?;
    assert_eq!(m.writes[2], b"5b002?0120007000000000000\r");
    assert_eq!(m.writes[3], b"5b002>0202007700000000000\r");
    Ok(())
}
