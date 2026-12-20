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
impl Snapshot {
    pub fn field(&self) -> Result<&'static str> {
        self.active
            .context("Picture mode unavailable. Refresh the monitor.")
    }
    pub fn available(&self, k: &str) -> bool {
        self.reason(k).is_none()
    }
    pub fn reason(&self, k: &str) -> Option<&'static str> {
        let get = |s: &str| self.values.get(s).copied();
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
    let v = t.query("00120")?;
    let f = match v.as_slice() {
        [48, 48, _] => GAME,
        [48, 49, _] => PRO,
        _ => bail!("Unrecognized QRX picture mode."),
    };
    let n = i32::from(v[2]) - 48;
    ensure!(valid(f, n), "Unknown {} slot.", label(f));
    Ok((f, n))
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
    let active = mode(t).ok().map(|(f, n)| {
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
pub fn changes_signal_or_dependencies(k: &str) -> bool {
    matches!(
        k,
        "InputSource"
            | "DSC"
            | "ScreenSize"
            | "PIPPBPOff"
            | "AdaptiveSync"
            | "OptixScope"
            | "DisplayHDR"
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
    ) || k.ends_with("KVMSetting")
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
    Ok(Snapshot {
        values,
        hdr: Some(hdr == 1),
        ..Default::default()
    })
}
fn packet(k: &str, n: i32) -> Result<Vec<u8>> {
    ensure!(valid(k, n), "Invalid {} value.", label(k));
    let addr = DATA.queries.get(k).context("Unknown setting.")?;
    Ok(format!("5b{addr}{n:03}\r").into_bytes())
}
pub fn write(t: &mut dyn Transport, k: &str, n: i32) -> Result<()> {
    ensure!(valid(k, n), "Invalid setting {}.", label(k));
    let bytes = if let Some((addr, keys)) = channel(k) {
        let mut rgb = triplet(t, addr, keys)?;
        rgb.insert(k.into(), n);
        let mut data = format!("5b{addr}").into_bytes();
        data.extend(keys.map(|key| 48 + rgb[key] as u8));
        data.push(13);
        data
    } else {
        packet(k, n)?
    };
    t.check()?;
    t.output(&bytes)?;
    if k == "DisplayHDR" {
        for delay in [150, 250, 400, 600, 850, 1000] {
            t.wait(delay);
            wait_for_display(t)?;
            if read_value(t, k).ok() == Some(n) && read_value(t, "HDR").ok() == Some(1) {
                return Ok(());
            }
        }
        bail!(
            "Couldn’t confirm {}. Check the HDR mode in the monitor menu.",
            crate::catalog::value(k, n)
        );
    }
    let is_mode = matches!(k, GAME | PRO);
    for delay in [if is_mode { 140 } else { 35 }, 100, 220] {
        t.wait(delay);
        if if is_mode {
            mode(t).ok() == Some((k, n))
        } else {
            read_value(t, k).ok() == Some(n)
        } {
            return Ok(());
        }
    }
    bail!(
        "{} was not confirmed by the monitor. Check the input and picture mode.",
        label(k)
    )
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
        bytes.len() == 3 && bytes.iter().all(|b| (48..=148).contains(b)),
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
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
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
            Self::Timer => (65, 38),
            Self::Counter => (67, 38),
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
            "The position no longer fits. Adjust the sliders and try again."
        );
        let bytes = format!("{prefix}{x:04}{y:04}00000000000\r");
        t.output(bytes.as_bytes())
    }
}
