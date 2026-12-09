//! TrocarTela: mostra duas setinhas sobre a janela que está sob o mouse.
//! Clicar numa seta move a janela para o monitor vizinho, como Win+Shift+Seta.
#![windows_subsystem = "windows"]

mod autostart;
mod capture;
mod icon;
mod mover;
mod log;
mod overlay;
mod thumbs;
mod uia;
mod wheel;
mod diag;
mod update;

use std::cell::RefCell;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_EXCLUDED_FROM_PEEK};
use windows_sys::Win32::Graphics::Gdi::HFONT;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub use mover::Monitor;

/// Qual seta está sob o mouse / pressionada.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    None,
    Left,
    Right,
}

pub struct State {
    pub main: HWND,
    pub overlay: HWND,
    /// Janela sobre a qual as setas estão sendo mostradas.
    pub target: HWND,
    pub can_left: bool,
    pub can_right: bool,
    pub hover: Part,
    pub pressed: Part,
    pub visible: bool,
    pub last_seen: Instant,
    pub paused: bool,
    pub monitors: Vec<Monitor>,
    pub ov_rect: RECT,
    pub dpi: u32,
    pub font: HFONT,
    pub icon: HICON,
    /// O processo tem UIAccess (instalado e assinado): pode ficar acima das miniaturas.
    pub ui_access: bool,
    /// Retângulo da miniatura onde estão as setas.
    pub card: RECT,
    /// Cor do cabeçalho da miniatura (fundo das setas).
    pub bg: u32,
    pub visible_at: Option<Instant>,
    /// Setas na miniatura ligadas (a rodinha funciona sempre).
    pub arrows: bool,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Acessa o estado global (só existe uma thread de interface).
/// Regra: nunca chamar APIs que enviem mensagens às nossas janelas dentro de `st`.
pub fn st<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(s.borrow_mut().as_mut().expect("estado não inicializado")))
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

const WM_TRAY: u32 = WM_APP + 1;
const TIMER_ID: usize = 1;
/// Intervalo de verificação da posição do mouse (ms). 60 ms ≈ 16 checagens/s, custo desprezível.
const TICK_MS: u32 = 60;
const ID_PAUSE: usize = 1;
const ID_AUTOSTART: usize = 2;
const ID_EXIT: usize = 3;
const ID_ARROWS: usize = 4;
const ID_UPDATE: usize = 5;
const ID_LOG: usize = 6;

static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

fn main() {
    unsafe {
        // Apenas uma instância.
        std::panic::set_hook(Box::new(|info| log::line(&format!("ERRO FATAL: {info}"))));

        // Uma versão nova substitui a que estiver rodando: pede para as outras fecharem.
        let main_class = wide("TrocarTela.Main");
        for _ in 0..40 {
            let other = FindWindowExW(null_mut(), null_mut(), main_class.as_ptr(), null());
            if other.is_null() {
                break;
            }
            PostMessageW(other, WM_CLOSE, 0, 0);
            std::thread::sleep(std::time::Duration::from_millis(50));
        }

        // Uma instância por nome de executável (permite rodar uma cópia de teste ao lado).
        let stem = std::env::current_exe()
            .ok()
            .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().to_lowercase()))
            .unwrap_or_default();
        let name = wide(&format!("Local\\TrocarTela.InstanciaUnica.{stem}"));
        let _mutex = CreateMutexW(null(), 0, name.as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }

        // Coordenadas físicas reais em todos os monitores (essencial com escalas diferentes).
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

        let hinst = GetModuleHandleW(null());
        // Ícone embutido no .exe (assets/app.ico); se faltar, desenha um na hora.
        let icon = {
            let h = LoadImageW(hinst, 1 as _, IMAGE_ICON, GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON), 0);
            if h.is_null() { icon::create_app_icon() } else { h as HICON }
        };

        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(main_proc),
            hInstance: hinst,
            lpszClassName: main_class.as_ptr(),
            hIcon: icon,
            hIconSm: icon,
            ..zeroed()
        };
        RegisterClassExW(&wc);

        let ov_class = wide("TrocarTela.Overlay");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(overlay::overlay_proc),
            hInstance: hinst,
            lpszClassName: ov_class.as_ptr(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            ..zeroed()
        };
        RegisterClassExW(&wc);

        let title = wide("TrocarTela");
        // Janela principal oculta (recebe timer, bandeja e avisos de mudança de monitores).
        let main = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            main_class.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            hinst,
            null(),
        );
        // Janela das setas: sempre no topo, não rouba o foco, fora da barra de tarefas.
        let overlay = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            ov_class.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            0,
            0,
            10,
            10,
            null_mut(),
            null_mut(),
            hinst,
            null(),
        );
        if main.is_null() || overlay.is_null() {
            return;
        }
        // Ao passar o mouse numa miniatura, o Windows faz o "Peek": esconde todas as janelas
        // menos a da miniatura. As setas precisam ficar de fora disso.
        let yes: i32 = 1;
        DwmSetWindowAttribute(
            overlay,
            DWMWA_EXCLUDED_FROM_PEEK as u32,
            &yes as *const i32 as *const core::ffi::c_void,
            4,
        );

        STATE.with(|s| {
            *s.borrow_mut() = Some(State {
                main,
                overlay,
                target: null_mut(),
                can_left: false,
                can_right: false,
                hover: Part::None,
                pressed: Part::None,
                visible: false,
                last_seen: Instant::now(),
                paused: false,
                monitors: mover::enum_monitors(),
                ov_rect: zeroed(),
                dpi: 0,
                font: null_mut(),
                icon,
                ui_access: has_ui_access(),
                card: zeroed(),
                bg: 0x202020,
                visible_at: None,
                arrows: false,
            })
        });

        let tb = wide("TaskbarCreated");
        TASKBAR_CREATED.store(RegisterWindowMessageW(tb.as_ptr()), Ordering::Relaxed);
        wheel::register_toast_class();
        wheel::set_main(main);
        diag::log_startup(st(|s| s.ui_access), overlay::uia_ok());
        wheel::install();
        thumbs::track_activation();
        update::start(main);
        tray_add(main, icon);
        SetTimer(main, TIMER_ID, TICK_MS, None);

        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        tray_remove(main);
    }
}

unsafe fn tray_data(main: HWND) -> NOTIFYICONDATAW {
    let mut nid: NOTIFYICONDATAW = zeroed();
    nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = main;
    nid.uID = 1;
    nid
}

unsafe fn tray_add(main: HWND, icon: HICON) {
    let mut nid = tray_data(main);
    nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    nid.uCallbackMessage = WM_TRAY;
    nid.hIcon = icon;
    let tip: Vec<u16> = "TrocarTela - gire a rodinha sobre um app na barra de tarefas"
        .encode_utf16()
        .collect();
    let n = tip.len().min(nid.szTip.len() - 1);
    nid.szTip[..n].copy_from_slice(&tip[..n]);
    Shell_NotifyIconW(NIM_ADD, &nid);
}

unsafe fn tray_remove(main: HWND) {
    let nid = tray_data(main);
    Shell_NotifyIconW(NIM_DELETE, &nid);
}

unsafe fn show_tray_menu(main: HWND) {
    let (paused, arrows) = st(|s| (s.paused, s.arrows));
    let auto = autostart::is_enabled();
    let menu = CreatePopupMenu();
    let t_pause = wide("Pausar");
    let t_auto = wide("Iniciar com o Windows");
    let t_exit = wide("Sair");
    let t_arrows = wide("Setas na miniatura");
    let t_ver = wide(&format!("TrocarTela {}", update::VERSION));
    let t_update = wide("Procurar atualização");
    let t_log = wide("Abrir arquivo de log");
    let chk = |b: bool| if b { MF_CHECKED } else { MF_UNCHECKED };
    AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, t_ver.as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    AppendMenuW(menu, MF_STRING | chk(paused), ID_PAUSE, t_pause.as_ptr());
    AppendMenuW(menu, MF_STRING | chk(arrows), ID_ARROWS, t_arrows.as_ptr());
    AppendMenuW(menu, MF_STRING | chk(auto), ID_AUTOSTART, t_auto.as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    AppendMenuW(menu, MF_STRING, ID_UPDATE, t_update.as_ptr());
    AppendMenuW(menu, MF_STRING, ID_LOG, t_log.as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    AppendMenuW(menu, MF_STRING, ID_EXIT, t_exit.as_ptr());

    let mut pt: POINT = zeroed();
    GetCursorPos(&mut pt);
    // Necessário para o menu fechar ao clicar fora.
    SetForegroundWindow(main);
    let cmd = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
        pt.x,
        pt.y,
        0,
        main,
        null(),
    ) as usize;
    PostMessageW(main, WM_NULL, 0, 0);
    DestroyMenu(menu);

    match cmd {
        ID_PAUSE => {
            st(|s| s.paused = !paused);
            wheel::PAUSED.store(!paused, Ordering::Relaxed);
            overlay::hide();
        }
        ID_ARROWS => {
            st(|s| s.arrows = !arrows);
            overlay::hide();
        }
        ID_AUTOSTART => autostart::set(!auto),
        ID_UPDATE => {
            balloon(main, "Procurando atualização...", "");
            update::check_now(main);
        }
        ID_LOG => open_log(),
        ID_EXIT => {
            DestroyWindow(main);
        }
        _ => {}
    }
}

unsafe extern "system" fn main_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER if wp == TIMER_ID => {
            overlay::tick();
            0
        }
        update::WM_UPDATE_READY => {
            let ready = update::READY.lock().ok().and_then(|mut g| g.take());
            if let Some((path, ver)) = ready {
                balloon(hwnd, "Atualizando o TrocarTela", &format!("Instalando a versão {ver}..."));
                let (op, file, args) = (wide("open"), wide(&path), wide("/S"));
                let r = ShellExecuteW(null_mut(), op.as_ptr(), file.as_ptr(), args.as_ptr(), null(), SW_HIDE) as isize;
                log::line(&format!("atualização: instalador da versão {ver} iniciado (resultado {r})"));
            }
            0
        }
        update::WM_UPDATE_NONE => {
            balloon(hwnd, "TrocarTela está atualizado", &format!("Você já tem a versão mais nova ({}).", update::VERSION));
            0
        }
        update::WM_UPDATE_FAIL => {
            balloon(hwnd, "Não consegui procurar atualização", "Veja o arquivo de log para detalhes.");
            0
        }
        wheel::WM_WHEEL_TOAST => {
            wheel::show_pending_toast();
            0
        }
        wheel::WM_WHEEL_ACTION => {
            wheel::act(wp, lp);
            0
        }
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE | WM_DPICHANGED => {
            let mons = mover::enum_monitors();
            st(|s| s.monitors = mons);
            overlay::hide();
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_TRAY => {
            let ev = (lp as u32) & 0xFFFF;
            if ev == WM_RBUTTONUP || ev == WM_LBUTTONUP {
                show_tray_menu(hwnd);
            }
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, TIMER_ID);
            PostQuitMessage(0);
            0
        }
        _ if msg != 0 && msg == TASKBAR_CREATED.load(Ordering::Relaxed) => {
            // O Explorer reiniciou: recoloca o ícone na bandeja.
            let icon = st(|s| s.icon);
            tray_add(hwnd, icon);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Aviso (balão) do ícone da bandeja.
unsafe fn balloon(main: HWND, title: &str, text: &str) {
    let mut nid = tray_data(main);
    nid.uFlags = NIF_INFO;
    let copy = |dst: &mut [u16], s: &str| {
        let w: Vec<u16> = s.encode_utf16().collect();
        let n = w.len().min(dst.len() - 1);
        dst[..n].copy_from_slice(&w[..n]);
        dst[n] = 0;
    };
    copy(&mut nid.szInfoTitle, title);
    copy(&mut nid.szInfo, if text.is_empty() { " " } else { text });
    nid.dwInfoFlags = NIIF_INFO;
    Shell_NotifyIconW(NIM_MODIFY, &nid);
}

/// Abre o arquivo de log no Bloco de notas.
unsafe fn open_log() {
    let Some(p) = log::path() else { return };
    if !p.exists() {
        log::line("log aberto pelo menu");
    }
    let (op, file) = (wide("open"), wide(&p.to_string_lossy()));
    ShellExecuteW(null_mut(), op.as_ptr(), file.as_ptr(), null(), null(), SW_SHOWNORMAL);
}

fn has_ui_access() -> bool {
    use windows_sys::Win32::Security::{GetTokenInformation, TokenUIAccess, TOKEN_QUERY};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut tok: HANDLE = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) == 0 {
            return false;
        }
        let mut v: u32 = 0;
        let mut len = 0u32;
        let ok = GetTokenInformation(tok, TokenUIAccess, &mut v as *mut u32 as *mut _, 4, &mut len) != 0;
        CloseHandle(tok);
        ok && v != 0
    }
}
