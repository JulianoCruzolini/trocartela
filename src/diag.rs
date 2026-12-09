//! Informações do PC gravadas no log ao iniciar (para investigar problemas à distância).
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::{log, mover, thumbs, wide};

pub fn reg_str(root: HKEY, key: &str, value: &str) -> Option<String> {
    unsafe {
        let (k, v) = (wide(key), wide(value));
        let mut buf = [0u16; 512];
        let mut len = (buf.len() * 2) as u32;
        let r = RegGetValueW(root, k.as_ptr(), v.as_ptr(), RRF_RT_REG_SZ, null_mut(), buf.as_mut_ptr() as *mut _, &mut len);
        (r == 0).then(|| String::from_utf16_lossy(&buf[..(len as usize / 2).saturating_sub(1)]))
    }
}

pub fn reg_dword(root: HKEY, key: &str, value: &str) -> Option<u32> {
    unsafe {
        let (k, v) = (wide(key), wide(value));
        let mut d: u32 = 0;
        let mut len = 4u32;
        let r = RegGetValueW(root, k.as_ptr(), v.as_ptr(), RRF_RT_REG_DWORD, null_mut(), &mut d as *mut u32 as *mut _, &mut len);
        (r == 0).then_some(d)
    }
}

fn rect(r: &RECT) -> String {
    format!("({}, {}) {}x{}", r.left, r.top, r.right - r.left, r.bottom - r.top)
}

pub fn log_startup(ui_access: bool, uia_ok: bool) {
    const NT: &str = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion";
    const ADV: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced";
    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
    log::line("============================================================");
    log::line(&format!("TrocarTela {} iniciado: {exe}", crate::update::VERSION));
    let build: u32 = reg_str(HKEY_LOCAL_MACHINE, NT, "CurrentBuild").and_then(|b| b.parse().ok()).unwrap_or(0);
    log::line(&format!(
        "Windows: {} ({}), versão {}, build {}.{}, idioma {}",
        if build >= 22000 { "Windows 11" } else { "Windows 10 ou anterior" },
        reg_str(HKEY_LOCAL_MACHINE, NT, "ProductName").unwrap_or_default(),
        reg_str(HKEY_LOCAL_MACHINE, NT, "DisplayVersion").unwrap_or_default(),
        build,
        reg_dword(HKEY_LOCAL_MACHINE, NT, "UBR").unwrap_or(0),
        reg_str(HKEY_CURRENT_USER, "Control Panel\\International", "LocaleName").unwrap_or_default(),
    ));
    let mut mons = mover::enum_monitors();
    // Mesma numeração do aviso "→ Tela N": da esquerda para a direita, de cima para baixo.
    mons.sort_by_key(|m| (m.rect.left, m.rect.top));
    log::line(&format!("{} tela(s), numeradas da esquerda para a direita:", mons.len()));
    for (i, m) in mons.iter().enumerate() {
        let dpi = unsafe {
            use windows_sys::Win32::Graphics::Gdi::{MonitorFromRect, MONITOR_DEFAULTTONEAREST};
            use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
            let (mut x, mut y) = (0u32, 0u32);
            GetDpiForMonitor(MonitorFromRect(&m.rect, MONITOR_DEFAULTTONEAREST), MDT_EFFECTIVE_DPI, &mut x, &mut y);
            x
        };
        let primary = m.rect.left == 0 && m.rect.top == 0;
        log::line(&format!(
            "  tela {}: {} área útil {} escala {}%{}",
            i + 1,
            rect(&m.rect),
            rect(&m.work),
            dpi * 100 / 96,
            if primary { " (principal)" } else { "" }
        ));
    }
    unsafe {
        let cls = wide("Shell_TrayWnd");
        let tray = FindWindowW(cls.as_ptr(), null());
        let mut r: RECT = std::mem::zeroed();
        if !tray.is_null() {
            GetWindowRect(tray, &mut r);
        }
        let mut sec = Vec::new();
        let cls2 = wide("Shell_SecondaryTrayWnd");
        let mut h: HWND = null_mut();
        loop {
            h = FindWindowExW(null_mut(), h, cls2.as_ptr(), null());
            if h.is_null() || sec.len() > 8 {
                break;
            }
            let mut rr: RECT = std::mem::zeroed();
            GetWindowRect(h, &mut rr);
            sec.push(rect(&rr));
        }
        log::line(&format!(
            "barra de tarefas principal: {}; outras barras: {:?}",
            if tray.is_null() { "NÃO ENCONTRADA".to_string() } else { rect(&r) },
            sec
        ));
    }
    let opt = |v: Option<u32>| v.map(|v| v.to_string()).unwrap_or("-".into());
    log::line(&format!(
        "opções da barra: alinhamento(TaskbarAl)={} agrupar(TaskbarGlomLevel)={} barra em todas as telas(MMTaskbarEnabled)={} botões em(MMTaskbarMode)={}",
        opt(reg_dword(HKEY_CURRENT_USER, ADV, "TaskbarAl")),
        opt(reg_dword(HKEY_CURRENT_USER, ADV, "TaskbarGlomLevel")),
        opt(reg_dword(HKEY_CURRENT_USER, ADV, "MMTaskbarEnabled")),
        opt(reg_dword(HKEY_CURRENT_USER, ADV, "MMTaskbarMode")),
    ));
    log::line(&format!(
        "UI Automation: {}; UIAccess: {}; iniciar com o Windows: {}",
        if uia_ok { "ok" } else { "FALHOU" },
        if ui_access { "sim" } else { "não" },
        if crate::autostart::is_enabled() { "sim" } else { "não" }
    ));
    let _ = thumbs::class_name; // (mantém o import usado em outras builds)
}
