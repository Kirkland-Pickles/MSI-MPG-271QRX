use crate::{
    catalog::label,
    desktop::{displays, windows_hdr},
    protocol::{Snapshot, Values},
    usb::single_display,
};
use anyhow::{Context, Result, ensure};
use std::{ptr::null_mut, thread::sleep, time::Duration};
use windows_sys::Win32::{Devices::Display::*, Foundation::HANDLE};

const CODES: [(&str, u8); 3] = [
    ("Brightness", 0x10),
    ("Contrast", 0x12),
    ("Sharpness", 0x87),
];
struct Ddc(HANDLE);
impl Drop for Ddc {
    fn drop(&mut self) {
        unsafe {
            DestroyPhysicalMonitor(self.0);
        }
    }
}
impl Ddc {
    fn open() -> Result<Self> {
        let id = single_display(displays().into_iter().filter(|d| d.msi).collect())?.id as _;
        let (mut count, mut monitor) = (0, PHYSICAL_MONITOR::default());
        ensure!(
            unsafe {
                GetNumberOfPhysicalMonitorsFromHMONITOR(id, &mut count) != 0
                    && count == 1
                    && GetPhysicalMonitorsFromHMONITOR(id, 1, &mut monitor) != 0
            },
            "Windows can’t reach the QRX over its video cable."
        );
        Ok(Self(monitor.hPhysicalMonitor))
    }
    fn get(&self, code: u8) -> Result<i32> {
        let mut n = 0;
        ensure!(
            (0..3).any(|_| unsafe {
                GetVCPFeatureAndVCPFeatureReply(self.0, code, null_mut(), &mut n, null_mut()) != 0
            }),
            "The QRX did not answer over its video cable."
        );
        Ok(n as i32)
    }
}
pub fn read() -> Result<Snapshot> {
    let ddc = Ddc::open()?;
    let mut values = Values::new();
    for (k, code) in CODES {
        values.insert(k.into(), ddc.get(code)?);
    }
    Ok(Snapshot {
        values,
        hdr: Some(windows_hdr(false).unwrap_or(false)),
        ..Default::default()
    })
}
pub fn write(values: &Values) -> Result<()> {
    for (k, &n) in values {
        let &(_, code) = CODES
            .iter()
            .find(|c| c.0 == k)
            .context("Connect the monitor over USB first.")?;
        let ddc = Ddc::open()?;
        ensure!(
            (0..3).any(|_| {
                unsafe { SetVCPFeature(ddc.0, code, n as u32) };
                sleep(Duration::from_millis(50));
                ddc.get(code).ok() == Some(n)
            }),
            "{} was not confirmed by the monitor. Check the input and picture mode.",
            label(k)
        );
    }
    Ok(())
}
