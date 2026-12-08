//! Atualização automática: confere a última versão publicada no GitHub (Releases) e, se for
//! mais nova, baixa o instalador e roda em modo silencioso. O instalador fecha o app, troca
//! o .exe e abre o app de novo.
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Networking::WinHttp::*;
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::{log, wide};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const REPO: &str = "JulianoCruzolini/trocartela";
const ASSET: &str = "TrocarTela-Instalador.exe";
const FIRST_CHECK: Duration = Duration::from_secs(20);
const INTERVAL: Duration = Duration::from_secs(6 * 3600);

/// Mensagens para a janela principal.
pub const WM_UPDATE_READY: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 3;
pub const WM_UPDATE_NONE: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 4;
pub const WM_UPDATE_FAIL: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 5;

/// Instalador baixado e a versão dele, para a thread principal executar.
pub static READY: Mutex<Option<(String, String)>> = Mutex::new(None);
static BUSY: AtomicBool = AtomicBool::new(false);

/// Liga a verificação periódica (thread própria).
pub fn start(main: HWND) {
    let main = main as usize;
    std::thread::spawn(move || {
        std::thread::sleep(FIRST_CHECK);
        loop {
            check(main as HWND, false);
            std::thread::sleep(INTERVAL);
        }
    });
}

/// "Procurar atualização" no menu: confere agora e avisa o resultado.
pub fn check_now(main: HWND) {
    let main = main as usize;
    std::thread::spawn(move || check(main as HWND, true));
}

fn check(main: HWND, manual: bool) {
    if BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    let r = run();
    BUSY.store(false, Ordering::SeqCst);
    unsafe {
        match r {
            Ok(Some((path, ver))) => {
                *READY.lock().unwrap() = Some((path, ver));
                PostMessageW(main, WM_UPDATE_READY, 0, 0);
            }
            Ok(None) => {
                if manual {
                    PostMessageW(main, WM_UPDATE_NONE, 0, 0);
                }
            }
            Err(e) => {
                log::line(&format!("atualização: falhou: {e}"));
                if manual {
                    PostMessageW(main, WM_UPDATE_FAIL, 0, 0);
                }
            }
        }
    }
}

fn run() -> Result<Option<(String, String)>, String> {
    let body = get(&format!("https://api.github.com/repos/{REPO}/releases/latest"))?;
    let json = String::from_utf8_lossy(&body);
    let tag = json_str(&json, "tag_name").ok_or("resposta sem tag_name")?;
    let remote = tag.trim_start_matches(['v', 'V']).to_string();
    if !newer(&remote, VERSION) {
        log::line(&format!("atualização: versão {VERSION} já é a mais nova (GitHub: {remote})"));
        return Ok(None);
    }
    let url = asset_url(&json, ASSET).ok_or_else(|| format!("a versão {remote} não tem o arquivo {ASSET}"))?;
    log::line(&format!("atualização: baixando a versão {remote} de {url}"));
    let data = get(&url)?;
    if data.len() < 100_000 || !data.starts_with(b"MZ") {
        return Err(format!("arquivo baixado inválido ({} bytes)", data.len()));
    }
    let dir = std::env::temp_dir().join("TrocarTela");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("TrocarTela-Instalador-{remote}.exe"));
    std::fs::write(&path, &data).map_err(|e| e.to_string())?;
    log::line(&format!("atualização: instalador salvo em {}", path.display()));
    Ok(Some((path.to_string_lossy().to_string(), remote)))
}

/// "1.10.0" > "1.9.3"
pub fn newer(remote: &str, local: &str) -> bool {
    let parse = |s: &str| -> Vec<u32> { s.split('.').map(|p| p.trim().parse().unwrap_or(0)).collect() };
    let (a, b) = (parse(remote), parse(local));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    false
}

/// Valor de texto de uma chave no JSON (simples, sem escapes complexos; basta para a API).
fn json_str(json: &str, key: &str) -> Option<String> {
    let k = format!("\"{key}\"");
    let i = json.find(&k)? + k.len();
    let rest = json[i..].trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    let end = rest.find('"')?;
    Some(rest[..end].replace("\\/", "/"))
}

/// browser_download_url do arquivo com o nome pedido.
fn asset_url(json: &str, name: &str) -> Option<String> {
    let mut pos = 0;
    while let Some(i) = json[pos..].find("\"browser_download_url\"") {
        let at = pos + i;
        if let Some(u) = json_str(&json[at..], "browser_download_url") {
            if u.ends_with(&format!("/{name}")) {
                return Some(u);
            }
        }
        pos = at + 10;
    }
    None
}

struct H(*mut core::ffi::c_void);
impl Drop for H {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

/// GET por HTTPS (WinHTTP: usa o proxy e os certificados do Windows; segue redirecionamentos).
fn get(url: &str) -> Result<Vec<u8>, String> {
    let rest = url.strip_prefix("https://").ok_or("só https")?;
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let err = |what: &str| format!("{what} (erro {})", unsafe { windows_sys::Win32::Foundation::GetLastError() });
    unsafe {
        let ua = wide(&format!("TrocarTela/{VERSION}"));
        let mut s = WinHttpOpen(ua.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0);
        if s.is_null() {
            s = WinHttpOpen(ua.as_ptr(), WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, null(), null(), 0);
        }
        let s = H(s);
        if s.0.is_null() {
            return Err(err("WinHttpOpen"));
        }
        WinHttpSetTimeouts(s.0, 10_000, 10_000, 15_000, 60_000);
        let h = wide(host);
        let c = H(WinHttpConnect(s.0, h.as_ptr(), INTERNET_DEFAULT_HTTPS_PORT as u16, 0));
        if c.0.is_null() {
            return Err(err("WinHttpConnect"));
        }
        let verb = wide("GET");
        let p = wide(path);
        let r = H(WinHttpOpenRequest(c.0, verb.as_ptr(), p.as_ptr(), null(), null(), null(), WINHTTP_FLAG_SECURE));
        if r.0.is_null() {
            return Err(err("WinHttpOpenRequest"));
        }
        let hdr = wide("Accept: application/vnd.github+json, application/octet-stream\r\n");
        if WinHttpSendRequest(r.0, hdr.as_ptr(), u32::MAX, null(), 0, 0, 0) == 0 {
            return Err(err(&format!("sem conexão com {host}")));
        }
        if WinHttpReceiveResponse(r.0, null_mut()) == 0 {
            return Err(err(&format!("sem resposta de {host}")));
        }
        let mut status: u32 = 0;
        let mut len = 4u32;
        WinHttpQueryHeaders(
            r.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            &mut status as *mut u32 as *mut _,
            &mut len,
            null_mut(),
        );
        let mut out = Vec::new();
        loop {
            let mut avail = 0u32;
            if WinHttpQueryDataAvailable(r.0, &mut avail) == 0 {
                return Err(err("erro ao ler a resposta"));
            }
            if avail == 0 {
                break;
            }
            let start = out.len();
            out.resize(start + avail as usize, 0);
            let mut read = 0u32;
            if WinHttpReadData(r.0, out[start..].as_mut_ptr() as *mut _, avail, &mut read) == 0 {
                return Err(err("erro ao ler a resposta"));
            }
            out.truncate(start + read as usize);
            if out.len() > 50_000_000 {
                return Err("resposta grande demais".into());
            }
        }
        if status != 200 {
            return Err(format!("{host} respondeu {status}"));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn versoes() {
        assert!(newer("1.2.0", "1.1.9"));
        assert!(newer("1.10.0", "1.9.0"));
        assert!(!newer("1.2.0", "1.2.0"));
        assert!(!newer("1.1.0", "1.2.0"));
        assert!(newer("2", "1.9.9"));
    }
    #[test]
    fn json() {
        let j = r#"{"tag_name": "v1.2.0","assets":[{"browser_download_url":"https://x/a.zip"},{"browser_download_url":"https://github.com/u/r/releases/download/v1.2.0/TrocarTela-Instalador.exe"}]}"#;
        assert_eq!(json_str(j, "tag_name").as_deref(), Some("v1.2.0"));
        assert!(asset_url(j, ASSET).unwrap().ends_with("/TrocarTela-Instalador.exe"));
    }
}
