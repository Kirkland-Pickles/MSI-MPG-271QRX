use crate::{
    catalog::{DATA, label},
    usb::{DisplayIssue, Transport},
};
use anyhow::{Context, Result, bail, ensure};
use std::collections::BTreeMap as Map;
pub type Values = Map<String, i32>;
pub type Routes = Map<String, String>;
pub const GAME: &str = "GamingMode";
pub const PRO: &str = "Perfessional";

pub fn parse<T: serde::de::DeserializeOwned>(s: &str) -> T {
    serde_json::from_str(s.trim_start_matches('\u{feff}')).expect("Invalid built-in data")
}
pub fn one(k: &str, v: i32) -> Values {
    Map::from([(k.to_string(), v)])
}
pub fn step(k: &str) -> i32 {
    match k {
        "OSDTimeOut" => 5,
        "RGBBrightness" => 20,
        _ => 1,
    }
}
pub fn valid(k: &str, v: i32) -> bool {
    !(k == "ScreenSize" && matches!(v, 4 | 6))
        && v % step(k) == 0
        && DATA
            .limits
            .get(k)
            .is_some_and(|&[a, b]| (a..=b).contains(&v))
}
pub fn validate(v: &Values) -> Result<()> {
    ensure!(!v.is_empty(), "No settings selected.");
    for (k, &n) in v {
        ensure!(
            valid(k, n) && !matches!(k.as_str(), GAME | PRO),
            "Invalid setting {} ({n}).",
            label(k)
        );
    }
    Ok(())
}
#[derive(Default, Debug, Clone)]
pub struct Snapshot {
    pub values: Values,
    pub hdr: Option<bool>,
    pub active: Option<&'static str>,
    pub firmware: String,
    pub lighting: Option<crate::lighting::Lights>,
}
fn advanced_color(key: &str) -> bool {
    matches!(key, "Gamma" | "Hue" | "Saturation") || channel(key).is_some()
}
impl Snapshot {
    pub fn color_restriction(&self, key: &str) -> Option<&'static str> {
        if !advanced_color(key) {
            return None;
        }
        if self.hdr != Some(false) {
            return Some("Switch to SDR in Windows to adjust this setting.");
        }
        let Some(mode) = self
            .active
            .and_then(|f| self.values.get(f).map(|&n| (f, n)))
        else {
            return Some("Refresh the monitor to identify its picture mode.");
        };
        if matches!(mode, (PRO, 4..=6)) {
            return Some("This color-space preset locks its color adjustments.");
        }
        if key.starts_with("Saturation")
            && key != "Saturation"
            && !matches!(mode, (GAME, 1) | (PRO, 2))
        {
            return Some("This picture mode locks individual saturation channels.");
        }
        None
    }
    pub fn field(&self) -> Result<&'static str> {
        self.active
            .context("Picture mode unavailable. Refresh the monitor.")
    }
    pub fn available(&self, k: &str) -> bool {
        self.reason(k).is_none()
    }
    pub fn reason(&self, k: &str) -> Option<&'static str> {
        let get = |s: &str| self.values.get(s).copied();
        if let Some(reason) = self.color_restriction(k) {
            return Some(reason);
        }
        if !get(k).is_some_and(|n| valid(k, n)) {
            return Some("This firmware did not report a supported value.");
        }
        let multi = get("PIPPBPOff");
        if self.hdr != Some(false)
            && matches!(
                k,
                "Brightness"
                    | "Contrast"
                    | "ColorTemperature"
                    | "ColorR"
                    | "ColorG"
                    | "ColorB"
                    | "EyeCare"
                    | "Nightvision"
                    | "AI_Vision"
                    | "OptixScope"
                    | "PIPPBPOff"
            )
        {
            return Some("Switch to SDR in Windows to adjust this setting.");
        }
        Some(match k {
            "DisplayHDR" if self.hdr != Some(true) => {
                "Enable HDR in Windows to select a brightness target."
            }
            "ScreenSize" | "DisplayHDR" | "HDMICEC" | "AdaptiveSync" | "OptixScope"
                if multi != Some(0) =>
            {
                "Turn off PIP/PBP first."
            }
            "Nightvision" if get("AI_Vision") != Some(0) => {
                "Turn off AI Vision to adjust shadow detail manually."
            }
            "ColorTemperature" if get("EyeCare") != Some(0) => {
                "Turn off Low blue light to change color temperature."
            }
            "ColorR" | "ColorG" | "ColorB"
                if get("ColorTemperature") != Some(3) || get("EyeCare") != Some(0) =>
            {
                "Turn off Low blue light and choose Custom color temperature."
            }
            "PIPSource" | "PIPLoc" | "PIPSize" if multi != Some(1) => {
                "Select Picture in picture first."
            }
            "PBPSource1" | "PBPSource2" | "PBPMode" if multi != Some(2) => {
                "Select Picture by picture first."
            }
            "SmartCrosshairColor" if get("Crosshair").unwrap_or_default() == 0 => {
                "Choose a crosshair first."
            }
            "OptixScopeRatio" | "OptixScopeSize" if get("OptixScope") != Some(1) => {
                "Enable Optix Scope first."
            }
            "RGBBrightness" if get("MysticLight") != Some(1) => "Turn on RGB lighting first.",
            "FPSCounterLoc" if get("FPSCounter") != Some(1) => {
                "Turn on the refresh rate counter first."
            }
            "StaticScreenDetectionStartin" | "StaticScreenDetectionTimerequired"
                if get("StaticScreenDetection") != Some(1) =>
            {
                "Enable static screen detection first."
            }
            _ if k
                .strip_suffix("ReducingLevel")
                .is_some_and(|p| get(p) != Some(1)) =>
            {
                "Enable detection to change the dimming level."
            }
            _ => return None,
        })
    }
}
pub fn ensure_available(s: &Snapshot, k: &str) -> Result<()> {
    if let Some(r) = s.reason(k) {
        bail!("{} · {r}", label(k))
    }
    Ok(())
}
fn number(b: &[u8]) -> Result<i32> {
    ensure!(
        b.len() == 3 && b.iter().all(u8::is_ascii_digit),
        "Unexpected QRX value."
    );
    Ok(std::str::from_utf8(b)?.parse()?)
}
fn read_value(t: &mut dyn Transport, k: &str) -> Result<i32> {
    if let Some((addr, keys)) = channel(k) {
        return Ok(triplet(t, addr, keys)?[k]);
    }
    let addr = DATA.queries.get(k).context("Unknown control.")?;
    number(&t.query(addr)?).with_context(|| format!("Could not read {}.", label(k)))
}
pub fn mode(t: &mut dyn Transport) -> Result<(&'static str, i32)> {
    let report = t.query("00120")?;
    match report.as_slice() {
        [_, b'0', slot @ b'0'..=b'5'] => Ok((GAME, i32::from(slot - b'0'))),
        [_, b'1', b'0'] => Ok((GAME, 0)),
        [_, b'1', slot @ b'1'..=b'7'] => Ok((PRO, i32::from(slot - b'0'))),
        _ => bail!("Unrecognized QRX picture mode."),
    }
}
pub fn uart_version(t: &mut dyn Transport) -> Result<i32> {
    let v = t.query("00150")?;
    ensure!(
        v.len() == 3 && v[0] == b'V' && v[1..].iter().all(u8::is_ascii_digit),
        "Unrecognized control version."
    );
    Ok(i32::from(v[1] - b'0') * 10 + i32::from(v[2] - b'0'))
}
fn wait_for_display(t: &dyn Transport) -> Result<()> {
    for delay in [80, 160, 320, 480, 640, 800, 1000, 1200, 1400] {
        match t.check() {
            Err(e) if e.downcast_ref::<DisplayIssue>() == Some(&DisplayIssue::Missing) => {
                t.wait(delay)
            }
            result => return result,
        }
    }
    t.check()
}
pub fn read_all(t: &mut dyn Transport) -> Result<Snapshot> {
    wait_for_display(t)?;
    let fw = t.query("001<0")?;
    number(&fw)?;
    ensure!(uart_version(t)? >= 21, "Unsupported QRX control version.");
    let mut values = Values::new();
    let mut failed = vec![];
    for k in DATA.queries.keys() {
        match read_value(t, k) {
            Ok(n) => {
                values.insert(k.clone(), n);
            }
            Err(_) => {
                failed.push(k);
                ensure!(
                    failed.len() <= 5,
                    "Monitor did not answer. Close other monitor utilities and refresh."
                );
            }
        }
    }
    for k in failed {
        if let Ok(n) = read_value(t, k) {
            values.insert(k.clone(), n);
        }
    }
    for (addr, keys) in CHANNELS {
        if let Ok(group) = triplet(t, addr, keys).or_else(|_| triplet(t, addr, keys)) {
            values.extend(group)
        }
    }
    ensure!(
        matches!(values.get("HDR"), Some(0 | 1)) && values.contains_key("InputSource"),
        "No signal information. Refresh the monitor."
    );
    let active = mode(t)
        .or_else(|_| {
            t.wait(100);
            mode(t)
        })
        .ok()
        .map(|(f, n)| {
            values.insert(f.into(), n);
            f
        });
    Ok(Snapshot {
        hdr: Some(values["HDR"] == 1),
        values,
        active,
        firmware: String::from_utf8(fw)?,
        lighting: t
            .read_led()
            .and_then(|p| crate::lighting::Lights::decode(&p))
            .ok(),
    })
}
fn changes_display_mode(k: &str) -> bool {
    matches!(
        k,
        "DisplayHDR" | "ScreenSize" | "OptixScope" | "AdaptiveSync" | "DSC"
    )
}
pub fn changes_signal_or_dependencies(k: &str) -> bool {
    changes_display_mode(k)
        || matches!(
            k,
            "InputSource"
                | "PIPPBPOff"
                | "HDMICEC"
                | "AI_Vision"
                | "EyeCare"
                | "ColorTemperature"
                | "KVM"
                | "Hue"
                | "Saturation"
                | "PBPSource1"
                | "PBPSource2"
                | "PIPSource"
        )
        || k.ends_with("KVMSetting")
}
pub fn read_context(t: &mut dyn Transport, k: &str) -> Result<Snapshot> {
    t.check()?;
    if k == "ScreenSize" {
        ensure!(
            uart_version(t)? >= 21,
            "This screen size menu requires UART 21 or later."
        );
    }
    let mut values = one(k, read_value(t, k)?);
    let hdr = read_value(t, "HDR")?;
    ensure!(hdr == 0 || hdr == 1, "Unknown signal type.");
    let extra: &[&str] = match k {
        "ColorR" | "ColorG" | "ColorB" => &["EyeCare", "ColorTemperature"],
        "RGBBrightness" => &["MysticLight"],
        "ScreenSize" | "DisplayHDR" | "HDMICEC" | "AdaptiveSync" | "OptixScope" | "PIPSource"
        | "PIPLoc" | "PIPSize" | "PBPSource1" | "PBPSource2" | "PBPMode" => &["PIPPBPOff"],
        "Nightvision" => &["AI_Vision"],
        "ColorTemperature" => &["EyeCare"],
        "SmartCrosshairColor" => &["Crosshair"],
        "OptixScopeRatio" | "OptixScopeSize" => &["OptixScope"],
        "FPSCounterLoc" => &["FPSCounter"],
        "StaticScreenDetectionStartin" | "StaticScreenDetectionTimerequired" => {
            &["StaticScreenDetection"]
        }
        _ if k.ends_with("ReducingLevel") => &[k.trim_end_matches("ReducingLevel")],
        _ => &[],
    };
    for &n in extra {
        values.insert(n.into(), read_value(t, n)?);
    }
    let active = if advanced_color(k) && hdr == 0 {
        let (family, slot) = mode(t)?;
        values.insert(family.into(), slot);
        Some(family)
    } else {
        None
    };
    Ok(Snapshot {
        values,
        active,
        hdr: Some(hdr == 1),
        ..Default::default()
    })
}
fn packet(k: &str, n: i32) -> Result<Vec<u8>> {
    ensure!(valid(k, n), "Invalid {} value.", label(k));
    let addr = DATA.queries.get(k).context("Unknown setting.")?;
    Ok(format!("5b{addr}{n:03}\r").into_bytes())
}
pub fn write(t: &mut dyn Transport, k: &str, n: i32) -> Result<Option<Snapshot>> {
    ensure!(valid(k, n), "Invalid setting {}.", label(k));
    let bytes = if let Some((addr, keys)) = channel(k) {
        let mut rgb = triplet(t, addr, keys)?;
        rgb.insert(k.into(), n);
        validate(&rgb)?;
        let mut data = format!("5b{addr}").into_bytes();
        data.extend(keys.map(|key| 48 + rgb[key] as u8));
        data.push(13);
        data
    } else {
        packet(k, n)?
    };
    t.check()?;
    t.output(&bytes)?;
    if changes_display_mode(k) {
        return confirm_display(t, k, n).map(Some);
    }
    let is_mode = matches!(k, GAME | PRO);
    for delay in [if is_mode { 140 } else { 35 }, 100, 220] {
        t.wait(delay);
        let confirmed = if is_mode {
            mode(t).ok() == Some((k, n))
        } else {
            read_value(t, k).ok() == Some(n)
        };
        if confirmed {
            return Ok(None);
        }
    }
    bail!(
        "{} was not confirmed by the monitor. Check the input and picture mode.",
        label(k)
    )
}
fn confirm_display(t: &mut dyn Transport, key: &str, target: i32) -> Result<Snapshot> {
    let read = |t: &mut dyn Transport| -> Result<Snapshot> {
        let snapshot = read_all(t)?;
        ensure!(
            snapshot.values.get(key) == Some(&target)
                && (key != "DisplayHDR" || snapshot.hdr == Some(true)),
            "The monitor hasn’t reported {} ({}).",
            label(key),
            crate::catalog::value(key, target)
        );
        Ok(snapshot)
    };
    t.wait(150);
    let mut result = read(t);
    for delay in [250, 600, 1000, 1800, 2500] {
        match &result {
            Ok(_) => break,
            Err(e) if e.downcast_ref::<DisplayIssue>() == Some(&DisplayIssue::Ambiguous) => break,
            Err(_) => {
                t.wait(delay);
                result = t.reconnect().and_then(|()| read(t));
            }
        }
    }
    result
}
pub fn action(t: &mut dyn Transport, key: &str) -> Result<Snapshot> {
    t.check()?;
    let bytes = match key {
        "FactoryReset" => b"5b00840001\r",
        "PanelProtect" => b"5b00;10001\r",
        "PIPDisplaySwap" | "PIPAudioSwap" => {
            ensure!(
                matches!(read_value(t, "PIPPBPOff")?, 1 | 2),
                "Choose PIP or PBP first."
            );
            if key == "PIPDisplaySwap" {
                b"5b00650000\r"
            } else {
                b"5b00660000\r"
            }
        }
        _ => bail!("Unknown monitor action."),
    };
    t.output(bytes)?;
    if matches!(key, "FactoryReset" | "PanelProtect") {
        return Ok(Snapshot::default());
    }
    t.wait(180);
    read_all(t)
}
pub const CHANNELS: [(&str, [&str; 3]); 4] = [
    ("004;0", ["SaturationR", "SaturationG", "SaturationB"]),
    ("004;1", ["SaturationC", "SaturationM", "SaturationY"]),
    ("004<0", ["HueR", "HueG", "HueB"]),
    ("004<1", ["HueC", "HueM", "HueY"]),
];
pub fn channel(k: &str) -> Option<(&'static str, [&'static str; 3])> {
    CHANNELS.into_iter().find(|(_, keys)| keys.contains(&k))
}
fn triplet(t: &mut dyn Transport, addr: &str, keys: [&str; 3]) -> Result<Values> {
    let bytes = t.query(addr)?;
    ensure!(
        bytes.len() == 3 && bytes.iter().all(|&b| b >= 48),
        "Unexpected color report."
    );
    Ok(keys
        .into_iter()
        .zip(bytes)
        .map(|(key, b)| (key.into(), (b - 48) as i32))
        .collect())
}
pub const COUNTDOWNS: [u16; 4] = [900, 1800, 2700, 3600];
pub fn start_timer(t: &mut dyn Transport, slot: i32, times: [u16; 4]) -> Result<()> {
    ensure!(
        (1..=4).contains(&slot) && times.iter().all(|n| (1..6000).contains(n)),
        "Choose a duration between 00:01 and 99:59."
    );
    let mut buf = [48; 26];
    buf[..6].copy_from_slice(b"5b001f");
    for (pair, total) in buf[6..14].as_chunks_mut::<2>().0.iter_mut().zip(times) {
        pair[0] += (total / 60) as u8;
        pair[1] += (total % 60) as u8;
    }
    buf[14] += slot as u8;
    buf[25] = 13;
    t.check()?;
    t.output(&buf)?;
    t.wait(120);
    ensure!(
        read_value(t, "GameTimer")? != 0,
        "The monitor did not confirm a running countdown."
    );
    Ok(())
}
#[derive(
    Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, serde::Serialize, serde::Deserialize,
)]
pub enum Overlay {
    Aim,
    Timer,
    Counter,
    Inset,
}
impl Overlay {
    pub fn bounds(self, size: i32) -> (i32, i32) {
        match self {
            Self::Aim => (2500, 1368),
            Self::Timer => (202, 77),
            Self::Counter => (205, 77),
            Self::Inset => match size {
                0 => (1920, 1080),
                1 => (1664, 936),
                _ => (1408, 792),
            },
        }
    }
    pub fn send(self, t: &mut dyn Transport, x: i32, y: i32) -> Result<()> {
        t.check()?;
        let (prefix, key, test) = match self {
            Self::Aim => ("5b002<", "Crosshair", None),
            Self::Timer => ("5b002>", "GameTimerCounterLoc", Some(4)),
            Self::Counter => ("5b002?", "FPSCounterLoc", Some(4)),
            Self::Inset => ("5b006<", "PIPLoc", Some(4)),
        };
        let state = read_value(t, key)?;
        ensure!(
            test.map_or(state > 0, |v| state == v),
            "Enable the overlay and select its custom position first."
        );
        let size = if self == Self::Inset {
            read_value(t, "PIPSize")?
        } else {
            0
        };
        let (w, h) = self.bounds(size);
        ensure!(
            (0..=w).contains(&x) && (0..=h).contains(&y),
            "The overlay size changed. Place it again."
        );
        let bytes = format!("{prefix}{x:04}{y:04}00000000000\r");
        t.output(bytes.as_bytes())
    }
}
