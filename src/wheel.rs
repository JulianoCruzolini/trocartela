//! Rodinha e botões laterais do mouse sobre o botão de um app na barra de tarefas:
//! a janela do app vai para a outra tela, sem precisar ver o app nem abrir a miniatura.
//!
//! - Rodinha (com duas telas): qualquer giro manda para a outra tela. Com mais de duas,
//!   para cima vai para a direita e para baixo vai para a esquerda.
//! - Botão lateral "voltar" → tela da esquerda; "avançar" → tela da direita.
//! - App com várias janelas: move a usada por último; girar de novo move a próxima.
use std::cell::{Cell, RefCell};
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::GetDpiForMonitor;
use windows_sys::Win32::UI::HiDpi::MDT_EFFECTIVE_DPI;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::mover::{self, Dir, Monitor};
use crate::overlay::scale;
use crate::log;
use crate::{st, thumbs, wide};

/// Mensagem para a janela principal: wparam = ação, lparam = ponto (x, y).
pub const WM_WHEEL_ACTION: u32 = WM_APP + 2;
const ACT_UP: usize = 1;
const ACT_DOWN: usize = 2;
const ACT_BACK: usize = 3;
const ACT_FORWARD: usize = 4;
const ACT_MISS: usize = 5;

/// Um giro da rodinha gera vários "cliques" seguidos; só o primeiro de cada giro conta.
const WHEEL_GAP: Duration = Duration::from_millis(300);
/// Girar de novo dentro desse tempo move a próxima janela do mesmo app.
const CYCLE_WINDOW: Duration = Duration::from_secs(5);
const TOAST_MS: u32 = 1300;

pub static PAUSED: AtomicBool = AtomicBool::new(false);

thread_local! {
    static LAST_WHEEL: Cell<Option<Instant>> = const { Cell::new(None) };
    static LAST_MISS: Cell<Option<Instant>> = const { Cell::new(None) };
    static XDOWN_SWALLOWED: Cell<bool> = const { Cell::new(false) };
    static CYCLE: RefCell<Option<(String, Instant, Vec<HWND>)>> = const { RefCell::new(None) };
    static TOAST: Cell<HWND> = const { Cell::new(null_mut()) };
    static TOAST_TEXT: RefCell<String> = const { RefCell::new(String::new()) };
}

/// O gancho roda numa thread só dele, com fila de mensagens própria: assim o mouse nunca
/// espera pelo trabalho da thread principal (UI Automation, mover janelas...).
pub fn install() {
    std::thread::spawn(|| unsafe {
        let h = SetWindowsHookExW(WH_MOUSE_LL, Some(hook), GetModuleHandleW(null()), 0);
        if h.is_null() {
            crate::log::line(&format!("ERRO: não foi possível instalar o gancho do mouse (erro {})", GetLastError()));
            return;
        }
        crate::log::line("gancho do mouse instalado (rodinha e botões laterais)");
        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            DispatchMessageW(&msg);
        }
    });
}

fn over_taskbar_button(pt: POINT) -> bool {
    unsafe {
        let under = WindowFromPoint(pt);
        if under.is_null() {
            return false;
        }
        let root = GetAncestor(under, GA_ROOT);
        let cls = thumbs::class_name(root);
        if cls != "Shell_TrayWnd" && cls != "Shell_SecondaryTrayWnd" {
            return false;
        }
        let g = thumbs::BUTTON_RECT.lock().ok().and_then(|g| *g);
        let ok = g.is_some_and(|(r, t)| t.elapsed() < Duration::from_secs(60) && thumbs::contains(&r, pt));
        if !ok {
            // Rodinha na barra, mas fora de um botão conhecido: avisa a thread principal para
            // registrar no log o que há sob o mouse (no máximo uma vez a cada 2 s).
            let now = Instant::now();
            if LAST_MISS.get().is_none_or(|t| now - t > Duration::from_secs(2)) {
                LAST_MISS.set(Some(now));
                post(ACT_MISS, pt);
            }
        }
        ok
    }
}

/// Precisa ser rápido: o Windows desiste do gancho se ele demorar.
unsafe extern "system" fn hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && !PAUSED.load(Ordering::Relaxed) {
        let m = &*(lp as *const MSLLHOOKSTRUCT);
        let msg = wp as u32;
        let hi = (m.mouseData >> 16) as u16;
        match msg {
            WM_MOUSEWHEEL if over_taskbar_button(m.pt) => {
                let now = Instant::now();
                let first = LAST_WHEEL.get().is_none_or(|t| now - t >= WHEEL_GAP);
                LAST_WHEEL.set(Some(now));
                if first {
                    let act = if (hi as i16) > 0 { ACT_UP } else { ACT_DOWN };
                    post(act, m.pt);
                }
                return 1; // engole o giro (a barra de tarefas não usa)
            }
            WM_XBUTTONDOWN if over_taskbar_button(m.pt) => {
                XDOWN_SWALLOWED.set(true);
                post(if hi == 1 { ACT_BACK } else { ACT_FORWARD }, m.pt);
                return 1;
            }
            WM_XBUTTONUP if XDOWN_SWALLOWED.get() => {
                XDOWN_SWALLOWED.set(false);
                return 1;
            }
            _ => {}
        }
    }
    CallNextHookEx(null_mut(), code, wp, lp)
}

unsafe fn post(act: usize, pt: POINT) {
    let main = MAIN.load(Ordering::Relaxed) as HWND;
    let lp = ((pt.y as u32 as u64) << 32 | pt.x as u32 as u64) as LPARAM;
    PostMessageW(main, WM_WHEEL_ACTION, act, lp);
}

static MAIN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub fn set_main(h: HWND) {
    MAIN.store(h as usize, Ordering::Relaxed);
}

/// Executa a ação (fora do gancho, na fila normal de mensagens).
pub unsafe fn act(act: usize, lp: LPARAM) {
    let v = lp as u64;
    let pt = POINT { x: v as u32 as i32, y: (v >> 32) as u32 as i32 };
    let nome = match act {
        ACT_UP => "rodinha para cima",
        ACT_DOWN => "rodinha para baixo",
        ACT_BACK => "botão lateral voltar",
        ACT_FORWARD => "botão lateral avançar",
        _ => "rodinha",
    };
    if act == ACT_MISS {
        log::line(&format!(
            "{nome} na barra de tarefas em ({}, {}), mas fora de um botão de app reconhecido. Sob o mouse: {}",
            pt.x,
            pt.y,
            crate::overlay::describe_at(pt)
        ));
        return;
    }
    let Some((app, count, brect)) = thumbs::button_at(pt) else {
        log::line(&format!("{nome} em ({}, {}): botão não encontrado", pt.x, pt.y));
        return;
    };
    let mons: Vec<Monitor> = st(|s| s.monitors.clone());

    let mut wins = thumbs::app_windows_recent(&app, count);
    if wins.is_empty() {
        // Nem título nem processo batem (ex.: "Git Bash" é a janela "mintty"): usa as janelas
        // que não pertencem a nenhum outro botão da barra.
        wins = thumbs::unclaimed_windows(&app, count);
        log::line(&format!("'{app}': por eliminação, {} janela(s) sem outro botão", wins.len()));
    }
    log::line(&format!(
        "{nome} sobre '{app}' ({count} janela(s) segundo a barra): {} janela(s) encontrada(s): {}",
        wins.len(),
        wins.iter().map(|&w| thumbs::describe_window(w)).collect::<Vec<_>>().join("; ")
    ));
    let Some(hw) = pick_window(&app, &wins) else {
        log::line(&format!("nenhuma janela de '{app}'. Janelas abertas: {}", thumbs::describe_all_windows()));
        toast(&brect, &format!("Não achei a janela de {app}"));
        return;
    };

    let Some(mi) = mover::current_monitor(hw) else { return };
    let cur = mi.rcMonitor;
    if IsIconic(hw) != 0 {
        restore_toward(hw, &mons, &cur, act, brect);
        return;
    }
    let Some((dst, dir)) = target(&mons, &cur, act) else {
        let msg = if mons.len() < 2 { "Só há uma tela" } else { "Não há tela nessa direção" };
        log::line(&format!("não moveu: {msg} (tela atual {:?}, {} tela(s))", (cur.left, cur.top, cur.right, cur.bottom), mons.len()));
        toast(&brect, msg);
        return;
    };
    let n = screen_number(&mons, &dst.rect);
    let arrow = match dir {
        Dir::Left => "\u{2190}",
        Dir::Up => "\u{2191}",
        Dir::Right => "\u{2192}",
        Dir::Down => "\u{2193}",
    };
    // Mover numa thread à parte: se o app estiver ocupado, o Windows espera por ele e a
    // interface (e o mouse) não podem travar junto.
    let hung = IsHungAppWindow(hw) != 0;
    if hung {
        log::line("aviso: o Windows diz que essa janela não está respondendo; tentando mesmo assim");
    }
    let (hwv, main) = (hw as usize, MAIN.load(Ordering::Relaxed));
    std::thread::spawn(move || {
        let hw = hwv as HWND;
        let text = match mover::move_to(hw, &dst) {
            Ok(()) => {
                log::line(&format!("movida para a tela {n}: {}", thumbs::describe_window(hw)));
                format!("{arrow}  Tela {n}")
            }
            Err(e) => {
                log::line(&format!("ERRO ao mover para a tela {n}: {e}: {}", thumbs::describe_window(hw)));
                "Não consegui mover essa janela".to_string()
            }
        };
        if let Ok(mut g) = PENDING_TOAST.lock() {
            *g = Some((brect, text));
        }
        PostMessageW(main as HWND, WM_WHEEL_TOAST, 0, 0);
    });
}

/// Janela minimizada: abre na tela do lado para onde a rodinha girou (para cima → tela de
/// cima ou da direita; para baixo → de baixo ou da esquerda). Se já for a tela dela, só abre.
unsafe fn restore_toward(hw: HWND, mons: &[Monitor], cur: &RECT, act: usize, brect: RECT) {
    let dst = toward(mons, cur, act);
    let same = dst.map_or(true, |d| d.rect.left == cur.left && d.rect.top == cur.top);
    let n = screen_number(mons, &dst.map_or(*cur, |d| d.rect));
    // Seta conforme o arranjo das telas.
    let arrow = match (same, dst) {
        (false, Some(d)) => {
            let (cx, cy) = ((cur.left + cur.right) / 2, (cur.top + cur.bottom) / 2);
            let (dx, dy) = ((d.rect.left + d.rect.right) / 2 - cx, (d.rect.top + d.rect.bottom) / 2 - cy);
            if dx.abs() >= dy.abs() {
                if dx < 0 { "\u{2190}  " } else { "\u{2192}  " }
            } else if dy < 0 {
                "\u{2191}  "
            } else {
                "\u{2193}  "
            }
        }
        _ => "",
    };
    let (hwv, main) = (hw as usize, MAIN.load(Ordering::Relaxed));
    std::thread::spawn(move || {
        let hw = hwv as HWND;
        let moved = match (same, dst) {
            (false, Some(d)) => mover::move_to(hw, &d),
            _ => Ok(()),
        };
        let text = match moved {
            Ok(()) => {
                ShowWindow(hw, SW_RESTORE);
                SetForegroundWindow(hw);
                log::line(&format!(
                    "minimizada: aberta na tela {n}{}: {}",
                    if same { " (a mesma em que estava)" } else { "" },
                    thumbs::describe_window(hw)
                ));
                format!("{arrow}Tela {n}")
            }
            Err(e) => {
                log::line(&format!("ERRO ao abrir na tela {n}: {e}: {}", thumbs::describe_window(hw)));
                "Não consegui mover essa janela".to_string()
            }
        };
        if let Ok(mut g) = PENDING_TOAST.lock() {
            *g = Some((brect, text));
        }
        PostMessageW(main as HWND, WM_WHEEL_TOAST, 0, 0);
    });
}

/// Tela na direção do giro, independente de onde a janela está: com duas telas, para cima
/// é a de cima (empilhadas) ou a da direita (lado a lado); para baixo, a de baixo ou a da
/// esquerda. Com mais telas, a vizinha nessa direção (ou a própria tela, se não houver).
fn toward(mons: &[Monitor], cur: &RECT, act: usize) -> Option<Monitor> {
    let up = matches!(act, ACT_UP | ACT_FORWARD);
    if mons.len() == 2 {
        let c = |m: &Monitor| ((m.rect.left + m.rect.right) / 2, (m.rect.top + m.rect.bottom) / 2);
        let (a, b) = (c(&mons[0]), c(&mons[1]));
        let vertical = (a.1 - b.1).abs() > (a.0 - b.0).abs();
        let pick = |want_first: bool| if want_first { mons[0] } else { mons[1] };
        return Some(if vertical {
            // para cima → a de cima (menor y)
            pick((a.1 < b.1) == up)
        } else {
            // para cima → a da direita (maior x)
            pick((a.0 > b.0) == up)
        });
    }
    let order: &[Dir] = if up { &[Dir::Right, Dir::Up] } else { &[Dir::Left, Dir::Down] };
    order
        .iter()
        .find_map(|&d| mover::neighbor(mons, cur, d))
        .or_else(|| mons.iter().find(|m| m.rect.left == cur.left && m.rect.top == cur.top).copied())
}

/// Aviso pedido por uma thread de movimento (mostrado na thread da interface).
static PENDING_TOAST: std::sync::Mutex<Option<(RECT, String)>> = std::sync::Mutex::new(None);
pub const WM_WHEEL_TOAST: u32 = WM_APP + 6;

pub unsafe fn show_pending_toast() {
    let t = PENDING_TOAST.lock().ok().and_then(|mut g| g.take());
    if let Some((r, text)) = t {
        toast(&r, &text);
    }
}

/// Tela de destino. Com duas telas, sempre a outra (lado a lado ou uma em cima da outra).
/// Com mais: rodinha para cima → direita (ou acima), para baixo → esquerda (ou abaixo);
/// botão voltar → esquerda (ou acima), avançar → direita (ou abaixo).
fn target(mons: &[Monitor], cur: &RECT, act: usize) -> Option<(Monitor, Dir)> {
    let center = |r: &RECT| ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    if mons.len() == 2 {
        let other = *mons.iter().find(|m| m.rect.left != cur.left || m.rect.top != cur.top)?;
        let ((cx, cy), (ox, oy)) = (center(cur), center(&other.rect));
        let dir = if (ox - cx).abs() >= (oy - cy).abs() {
            if ox < cx { Dir::Left } else { Dir::Right }
        } else if oy < cy {
            Dir::Up
        } else {
            Dir::Down
        };
        return Some((other, dir));
    }
    let order: &[Dir] = match act {
        ACT_UP => &[Dir::Right, Dir::Up, Dir::Left, Dir::Down],
        ACT_DOWN => &[Dir::Left, Dir::Down, Dir::Right, Dir::Up],
        ACT_BACK => &[Dir::Left, Dir::Up],
        _ => &[Dir::Right, Dir::Down],
    };
    order.iter().find_map(|&d| mover::neighbor(mons, cur, d).map(|m| (m, d)))
}

/// Janela a mover: a usada por último; repetindo logo em seguida, a próxima ainda não movida.
fn pick_window(app: &str, wins: &[HWND]) -> Option<HWND> {
    if wins.is_empty() {
        return None;
    }
    CYCLE.with(|c| {
        let mut c = c.borrow_mut();
        let now = Instant::now();
        let mut moved = match c.take() {
            Some((a, t, m)) if a == app && now - t < CYCLE_WINDOW => m,
            _ => Vec::new(),
        };
        let hw = match wins.iter().find(|w| !moved.contains(w)) {
            Some(&w) => w,
            None => {
                moved.clear();
                wins[0]
            }
        };
        moved.push(hw);
        *c = Some((app.to_string(), now, moved));
        Some(hw)
    })
}

/// Número da tela contando da esquerda para a direita (1, 2, ...).
fn screen_number(mons: &[Monitor], r: &RECT) -> usize {
    let mut v: Vec<RECT> = mons.iter().map(|m| m.rect).collect();
    v.sort_by_key(|m| (m.left, m.top));
    v.iter().position(|m| m.left == r.left && m.top == r.top).map(|i| i + 1).unwrap_or(0)
}

// ---------------------------------------------------------------- aviso ("→ Tela 2")

pub unsafe fn register_toast_class() {
    let cls = wide("TrocarTela.Aviso");
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(toast_proc),
        hInstance: GetModuleHandleW(null()),
        lpszClassName: cls.as_ptr(),
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        ..zeroed()
    };
    RegisterClassExW(&wc);
}

unsafe fn toast_window() -> HWND {
    let h = TOAST.get();
    if !h.is_null() {
        return h;
    }
    let cls = wide("TrocarTela.Aviso");
    let title = wide("TrocarTela");
    let h = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
        cls.as_ptr(),
        title.as_ptr(),
        WS_POPUP,
        0,
        0,
        10,
        10,
        null_mut(),
        null_mut(),
        GetModuleHandleW(null()),
        null(),
    );
    if h.is_null() {
        return h;
    }
    SetLayeredWindowAttributes(h, 0, 240, LWA_ALPHA);
    // Cantos arredondados do Windows 11.
    let round: u32 = 2; // DWMWCP_ROUND
    DwmSetWindowAttribute(h, 33, &round as *const u32 as *const _, 4);
    TOAST.set(h);
    h
}

unsafe fn toast_font(dpi: u32) -> HFONT {
    let face = wide("Segoe UI Semibold");
    let mut lf: LOGFONTW = zeroed();
    lf.lfHeight = -scale(15, dpi);
    lf.lfQuality = CLEARTYPE_QUALITY as u8;
    let n = (face.len() - 1).min(31);
    lf.lfFaceName[..n].copy_from_slice(&face[..n]);
    CreateFontIndirectW(&lf)
}

fn dpi_at(r: &RECT) -> u32 {
    unsafe {
        let hm = MonitorFromRect(r, MONITOR_DEFAULTTONEAREST);
        let (mut x, mut y) = (96u32, 96u32);
        GetDpiForMonitor(hm, MDT_EFFECTIVE_DPI, &mut x, &mut y);
        x.max(96)
    }
}

/// Mostra um aviso curto logo acima do botão da barra de tarefas.
unsafe fn toast(button: &RECT, text: &str) {
    let h = toast_window();
    if h.is_null() {
        return;
    }
    TOAST_TEXT.with(|t| *t.borrow_mut() = text.to_string());
    let dpi = dpi_at(button);
    // Mede o texto.
    let dc = GetDC(h);
    let font = toast_font(dpi);
    let old = SelectObject(dc, font);
    let w16: Vec<u16> = text.encode_utf16().collect();
    let mut sz: SIZE = zeroed();
    GetTextExtentPoint32W(dc, w16.as_ptr(), w16.len() as i32, &mut sz);
    SelectObject(dc, old);
    DeleteObject(font);
    ReleaseDC(h, dc);

    let (pw, ph) = (scale(14, dpi), scale(8, dpi));
    let (w, hh) = (sz.cx + 2 * pw, sz.cy + 2 * ph);
    let cx = (button.left + button.right) / 2;
    let mut x = cx - w / 2;
    // A barra pode estar embaixo (padrão) ou em cima: o aviso fica do lado de dentro da tela.
    let mon = mover::monitor_info(MonitorFromRect(button, MONITOR_DEFAULTTONEAREST));
    let mut y = button.top - hh - scale(10, dpi);
    if let Some(mi) = mon {
        let m = mi.rcMonitor;
        if y < m.top {
            y = button.bottom + scale(10, dpi);
        }
        x = x.clamp(m.left + 4, (m.right - w - 4).max(m.left + 4));
    }
    SetWindowPos(h, HWND_TOPMOST, x, y, w, hh, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    InvalidateRect(h, null(), 1);
    UpdateWindow(h);
    SetTimer(h, 1, TOAST_MS, None);
}

unsafe extern "system" fn toast_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut rc: RECT = zeroed();
            GetClientRect(hwnd, &mut rc);
            let bg = CreateSolidBrush(0x00302C2C);
            FillRect(dc, &rc, bg);
            DeleteObject(bg);
            let mut wr: RECT = zeroed();
            GetWindowRect(hwnd, &mut wr);
            let font = toast_font(dpi_at(&wr));
            let old = SelectObject(dc, font);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, 0x00FFFFFF);
            let mut t: Vec<u16> = TOAST_TEXT.with(|t| t.borrow().encode_utf16().collect());
            DrawTextW(dc, t.as_mut_ptr(), t.len() as i32, &mut rc, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            SelectObject(dc, old);
            DeleteObject(font);
            EndPaint(hwnd, &ps);
            0
        }
        WM_TIMER => {
            KillTimer(hwnd, 1);
            ShowWindow(hwnd, SW_HIDE);
            0
        }
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
