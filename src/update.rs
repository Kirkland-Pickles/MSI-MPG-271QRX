const PROJECT: &str = "Kirkland-Pickles/MSI-MPG-271QRX";

pub fn url(path: &str) -> String {
    format!("https://github.com/{PROJECT}{path}")
}

pub fn check(window: isize) {
    let _ = std::thread::Builder::new().spawn(move || {
        if latest().is_some_and(|release| newer(&release, env!("CARGO_PKG_VERSION"))) {
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                    window as _,
                    crate::UPDATE_AVAILABLE,
                    0,
                    0,
                );
            }
        }
    });
}

fn newer(release: &serde_json::Value, current: &str) -> bool {
    fn version(tag: &str) -> Option<[u32; 3]> {
        let mut parts = tag.strip_prefix(['v', 'V']).unwrap_or(tag).split('.');
        let mut numbers = [0; 3];
        for n in &mut numbers {
            let part = parts.next()?;
            if !part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            *n = part.parse().ok()?;
        }
        parts.next().is_none().then_some(numbers)
    }
    release["draft"] == false
        && release["prerelease"] == false
        && matches!((release["tag_name"].as_str().and_then(version), version(current)), (Some(latest),Some(installed)) if latest > installed)
}

fn latest() -> Option<serde_json::Value> {
    use crate::usb::wide;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Networking::WinHttp::*;
    struct Http(*mut std::ffi::c_void);
    impl Drop for Http {
        fn drop(&mut self) {
            unsafe {
                if !self.0.is_null() {
                    WinHttpCloseHandle(self.0);
                }
            }
        }
    }
    unsafe {
        let s = Http(WinHttpOpen(
            wide("OpenGamingControl").as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        ));
        if s.0.is_null() || WinHttpSetTimeouts(s.0, 5000, 5000, 5000, 5000) == 0 {
            return None;
        }
        let c = Http(WinHttpConnect(s.0, wide("api.github.com").as_ptr(), 443, 0));
        if c.0.is_null() {
            return None;
        }
        let req = Http(WinHttpOpenRequest(
            c.0,
            null(),
            wide(&format!("/repos/{PROJECT}/releases/latest")).as_ptr(),
            null(),
            null(),
            null(),
            WINHTTP_FLAG_SECURE,
        ));
        if req.0.is_null()
            || WinHttpSendRequest(req.0, null(), 0, null(), 0, 0, 0) == 0
            || WinHttpReceiveResponse(req.0, null_mut()) == 0
        {
            return None;
        }
        let mut status = 0u32;
        let mut size = std::mem::size_of_val(&status) as u32;
        if WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&raw mut status).cast(),
            &mut size,
            null_mut(),
        ) == 0
            || status != 200
        {
            return None;
        }
        let mut bytes = vec![];
        let mut buf = [0u8; 8192];
        while bytes.len() < 1_000_000 {
            let mut n = 0;
            if WinHttpReadData(req.0, buf.as_mut_ptr().cast(), 8192, &mut n) == 0 {
                return None;
            }
            if n == 0 {
                return serde_json::from_slice(&bytes).ok();
            }
            bytes.extend(&buf[..n as usize]);
        }
        None
    }
}

#[test]
fn only_newer_stable_releases_trigger_a_notice() {
    let mut r = serde_json::json!({"tag_name":"v0.1.10","draft":false,"prerelease":false});
    assert!(newer(&r, "0.1.9"));
    assert!(!newer(&r, "0.1.10"));
    assert!(!newer(&r, "0.2.0"));
    for flag in ["prerelease", "draft"] {
        r[flag] = true.into();
        assert!(!newer(&r, "0.1.9"));
        r[flag] = false.into();
    }
    r["tag_name"] = "v1.0.0-beta".into();
    assert!(!newer(&r, "0.1.9"));
}
