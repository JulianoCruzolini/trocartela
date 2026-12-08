//! Liga/desliga a inicialização automática (HKCU\...\Run).
use std::ptr::{null, null_mut};
use windows_sys::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows_sys::Win32::System::Registry::*;

use crate::wide;

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const VALUE: &str = "TrocarTela";

unsafe fn open(access: u32) -> Option<HKEY> {
    let key = wide(RUN_KEY);
    let mut h: HKEY = null_mut();
    (RegOpenKeyExW(HKEY_CURRENT_USER, key.as_ptr(), 0, access, &mut h) == 0).then_some(h)
}

pub fn is_enabled() -> bool {
    unsafe {
        let Some(h) = open(KEY_QUERY_VALUE) else { return false };
        let name = wide(VALUE);
        let ok = RegQueryValueExW(h, name.as_ptr(), null(), null_mut(), null_mut(), null_mut()) == 0;
        RegCloseKey(h);
        ok
    }
}

pub fn set(enable: bool) {
    unsafe {
        let Some(h) = open(KEY_SET_VALUE) else { return };
        let name = wide(VALUE);
        if enable {
            let mut buf = [0u16; 1024];
            let n = GetModuleFileNameW(null_mut(), buf.as_mut_ptr(), buf.len() as u32) as usize;
            let path = String::from_utf16_lossy(&buf[..n]);
            let data = wide(&format!("\"{path}\""));
            RegSetValueExW(
                h,
                name.as_ptr(),
                0,
                REG_SZ,
                data.as_ptr() as *const u8,
                (data.len() * 2) as u32,
            );
        } else {
            RegDeleteValueW(h, name.as_ptr());
        }
        RegCloseKey(h);
    }
}
