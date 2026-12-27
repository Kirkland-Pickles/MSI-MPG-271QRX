use anyhow::{Result, bail, ensure};
use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::{null, null_mut},
    thread::sleep,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Devices::{DeviceAndDriverInstallation::*, HumanInterfaceDevice::*},
        Foundation::*,
        Storage::FileSystem::*,
        System::{IO::*, Threading::*},
    },
    core::GUID,
};

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
pub fn string(w: &[u16]) -> String {
    String::from_utf16_lossy(w.split(|c| *c == 0).next().unwrap_or_default())
}

pub struct Lock(OwnedHandle);
impl Lock {
    fn exchange() -> Result<(Self, Self)> {
        let monitor = Self::acquire(r"Global\MSIMonitorMacroKeyDetectorRunningFlag")?;
        let controller = Self::acquire("MSIMonitorControllerRunningFlag")?;
        Ok((monitor, controller))
    }
    fn acquire(name: &str) -> Result<Self> {
        unsafe {
            let h = CreateMutexExW(
                null(),
                wide(name).as_ptr(),
                0,
                SYNCHRONIZATION_SYNCHRONIZE | MUTEX_MODIFY_STATE,
            );
            if h.is_null() {
                return Err(io::Error::last_os_error().into());
            }
            let h = OwnedHandle::from_raw_handle(h);
            ensure!(
                matches!(
                    WaitForSingleObject(h.as_raw_handle(), 3000),
                    WAIT_OBJECT_0 | WAIT_ABANDONED
                ),
                "Another monitor operation is in progress."
            );
            Ok(Self(h))
        }
    }
}
impl Drop for Lock {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.0.as_raw_handle());
        }
    }
}

fn enumerate(hid: bool) -> Result<Vec<String>> {
    let class = GUID::from_u128(0x4d1e55b2_f16f_11cf_88cb_001111000030);
    let filter = wide("DISPLAY");
    let flags = CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;
    for _ in 0..3 {
        unsafe {
            let mut size = 0;
            let err = if hid {
                CM_Get_Device_Interface_List_SizeW(&mut size, &class, null(), 0)
            } else {
                CM_Get_Device_ID_List_SizeW(&mut size, filter.as_ptr(), flags)
            };
            ensure!(err == 0, "Windows enumeration failed ({err}).");
            let mut buf = vec![0; size.max(1) as usize];
            let err = if hid {
                CM_Get_Device_Interface_ListW(&class, null(), buf.as_mut_ptr(), size, 0)
            } else {
                CM_Get_Device_ID_ListW(filter.as_ptr(), buf.as_mut_ptr(), size, flags)
            };
            if err == CR_BUFFER_SMALL {
                continue;
            }
            ensure!(err == 0, "Windows enumeration failed ({err}).");
            let prefix = if hid {
                r"\\?\HID#VID_1462&PID_3FA4#"
            } else {
                r"DISPLAY\MSI3CD7\"
            };
            return Ok(buf
                .split(|v| *v == 0)
                .map(string)
                .filter(|v| v.to_ascii_uppercase().starts_with(prefix))
                .collect());
        }
    }
    bail!("USB interface list changed during enumeration.")
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayIssue {
    Missing,
    Ambiguous,
}
impl std::fmt::Display for DisplayIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Missing => "Windows can’t see the QRX. Check the video cable and selected input.",
            Self::Ambiguous => {
                "Windows found multiple QRX displays. Disconnect the other QRX and try again."
            }
        })
    }
}
impl std::error::Error for DisplayIssue {}
pub fn single_display<T>(mut ids: Vec<T>) -> Result<T> {
    match ids.len() {
        0 => Err(DisplayIssue::Missing.into()),
        1 => Ok(ids.swap_remove(0)),
        _ => Err(DisplayIssue::Ambiguous.into()),
    }
}
pub fn connected() -> bool {
    enumerate(true).is_ok_and(|paths| paths.len() == 1)
}
pub fn display() -> Result<String> {
    single_display(enumerate(false)?)
}
pub trait Transport {
    fn query(&mut self, addr: &str) -> Result<Vec<u8>>;
    fn output(&mut self, data: &[u8]) -> Result<()>;
    fn reconnect(&mut self) -> Result<()> {
        self.check()
    }
    fn read_led(&mut self) -> Result<[u8; 168]>;
    fn write_led(&mut self, p: &mut [u8; 168]) -> Result<()>;
    fn wait(&self, ms: u64) {
        sleep(Duration::from_millis(ms))
    }
    fn check(&self) -> Result<()> {
        display().map(|_| ())
    }
}
pub struct Usb {
    file: OwnedHandle,
    _lock: Lock,
}
impl Usb {
    pub fn open() -> Result<Self> {
        let lock = Lock::acquire(r"Local\OpenMonitorControl-1462-3fa4")?;
        let mut dev = Self {
            file: Self::open_file()?,
            _lock: lock,
        };
        dev.verify_model()?;
        Ok(dev)
    }
    fn open_file() -> Result<OwnedHandle> {
        let paths = enumerate(true)?;
        ensure!(!paths.is_empty(), "USB disconnected");
        ensure!(paths.len() == 1, "Multiple USB connections");
        let file = unsafe {
            let h = CreateFileW(
                wide(&paths[0]).as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                null_mut(),
            );
            if h == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error().into());
            }
            OwnedHandle::from_raw_handle(h)
        };
        let mut product = [0u16; 128];
        ensure!(
            unsafe {
                HidD_GetProductString(file.as_raw_handle(), product.as_mut_ptr().cast(), 256)
            } && string(&product) == "MSI Monitor MPG 271QRX QD-OLED",
            "Unsupported monitor connected"
        );
        Ok(file)
    }
    fn verify_model(&mut self) -> Result<()> {
        ensure!(
            self.query("00140")? == b"00\xaf",
            "Unsupported monitor connected"
        );
        Ok(())
    }
    fn send_packet(&self, data: &[u8]) -> Result<()> {
        ensure!(data.len() <= 63, "Invalid output size");
        let mut p = [0; 64];
        p[0] = 1;
        p[1..1 + data.len()].copy_from_slice(data);
        ensure!(
            self.transfer(&mut p, true, 1500)? == 64,
            "Incomplete HID request."
        );
        Ok(())
    }
    fn transfer(&self, packet: &mut [u8; 64], write: bool, timeout: u32) -> Result<usize> {
        unsafe {
            let h = self.file.as_raw_handle();
            let event = CreateEventW(null(), 1, 0, null());
            if event.is_null() {
                return Err(io::Error::last_os_error().into());
            }
            let event = OwnedHandle::from_raw_handle(event);
            let mut op = OVERLAPPED {
                hEvent: event.as_raw_handle(),
                ..Default::default()
            };
            let mut n = 0;
            let ok = if write {
                WriteFile(h, packet.as_ptr(), 64, &mut n, &mut op)
            } else {
                ReadFile(h, packet.as_mut_ptr(), 64, &mut n, &mut op)
            };
            if ok == 0 {
                if GetLastError() != ERROR_IO_PENDING {
                    return Err(io::Error::last_os_error().into());
                }
                if WaitForSingleObject(op.hEvent, timeout) != WAIT_OBJECT_0 {
                    CancelIoEx(h, &op);
                    GetOverlappedResult(h, &op, &mut n, 1);
                    bail!("MSI control report timed out.")
                }
                if GetOverlappedResult(h, &op, &mut n, 1) == 0 {
                    return Err(io::Error::last_os_error().into());
                }
            }
            Ok(n as usize)
        }
    }
}
impl Transport for Usb {
    fn reconnect(&mut self) -> Result<()> {
        self.check()?;
        self.file = Self::open_file()?;
        self.verify_model()
    }
    fn read_led(&mut self) -> Result<[u8; 168]> {
        let _locks = Lock::exchange()?;
        let mut id = [255; 64];
        id[..2].copy_from_slice(&[1, 0xb0]);
        ensure!(
            self.transfer(&mut id, true, 500)? == 64
                && self.transfer(&mut id, false, 500)? == 64
                && id[..2] == [1, 0x5a]
                && id[3] == 34,
            "Unsupported lighting controller."
        );
        let mut p = [0; 168];
        p[0] = 0x72;
        ensure!(
            unsafe { HidD_GetFeature(self.file.as_raw_handle(), p.as_mut_ptr().cast(), 168) }
                && p[0] == 0x72,
            "Could not read rear lighting."
        );
        Ok(p)
    }
    fn write_led(&mut self, p: &mut [u8; 168]) -> Result<()> {
        self.check()?;
        let _locks = Lock::exchange()?;
        ensure!(
            p[0] == 0x72
                && unsafe {
                    HidD_SetFeature(self.file.as_raw_handle(), p.as_mut_ptr().cast(), 168)
                },
            "Could not set rear lighting."
        );
        Ok(())
    }
    fn output(&mut self, data: &[u8]) -> Result<()> {
        let _locks = Lock::exchange()?;
        self.send_packet(data)
    }
    fn query(&mut self, addr: &str) -> Result<Vec<u8>> {
        ensure!(addr.len() == 5 && addr.is_ascii(), "Invalid address");
        let _locks = Lock::exchange()?;
        self.send_packet(format!("58{addr}\r").as_bytes())?;
        let until = Instant::now() + Duration::from_millis(250);
        let prefix = format!("\x015b{addr}");
        while Instant::now() < until {
            let mut p = [0; 64];
            let n = self.transfer(
                &mut p,
                false,
                until
                    .saturating_duration_since(Instant::now())
                    .as_millis()
                    .max(1) as u32,
            )?;
            if p[..n].starts_with(prefix.as_bytes())
                && let Some(end) = p[8..n].iter().position(|b| *b == 13)
            {
                return Ok(p[8..8 + end].to_vec());
            }
        }
        bail!("No matching reply from the monitor.")
    }
}
