//! Arquivo de log (sempre ligado) para investigar problemas em outros PCs.
//! Fica em %LOCALAPPDATA%\TrocarTela\TrocarTela-log.txt e pode ser aberto pelo menu da bandeja.
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

const MAX_BYTES: u64 = 1_500_000;

pub fn dir() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    let d = PathBuf::from(base).join("TrocarTela");
    std::fs::create_dir_all(&d).ok()?;
    Some(d)
}

pub fn path() -> Option<&'static PathBuf> {
    static P: OnceLock<Option<PathBuf>> = OnceLock::new();
    P.get_or_init(|| {
        let p = dir()?.join("TrocarTela-log.txt");
        // Arquivo grande demais: guarda o anterior como .old e começa outro.
        if std::fs::metadata(&p).map(|m| m.len() > MAX_BYTES).unwrap_or(false) {
            let old = p.with_extension("old.txt");
            let _ = std::fs::remove_file(&old);
            let _ = std::fs::rename(&p, &old);
        }
        Some(p)
    })
    .as_ref()
}

pub fn enabled() -> bool {
    path().is_some()
}

fn now() -> String {
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    unsafe {
        let mut t = std::mem::zeroed();
        GetLocalTime(&mut t);
        let t: windows_sys::Win32::Foundation::SYSTEMTIME = t;
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
        )
    }
}

static LOCK: Mutex<()> = Mutex::new(());

pub fn line(s: &str) {
    let Some(p) = path() else { return };
    let _g = LOCK.lock();
    if std::fs::metadata(p).map(|m| m.len() > MAX_BYTES * 2).unwrap_or(false) {
        return;
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
        // Primeira gravação: BOM UTF-8 para o Bloco de notas mostrar os acentos certos.
        if f.metadata().map(|m| m.len() == 0).unwrap_or(false) {
            let _ = f.write_all(b"\xEF\xBB\xBF");
        }
        let _ = write!(f, "{}  {}\r\n", now(), s.replace('\n', "\r\n    "));
    }
}
