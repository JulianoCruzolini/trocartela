//! Onde o Windows 11 desenha as miniaturas da barra de tarefas.
//!
//! Medido no Windows 11 a 100% de escala: cada miniatura tem um cabeçalho de 40 px
//! (ícone + título + X), a imagem da janela cabe em 199 × 108 px mantendo a proporção,
//! e as miniaturas ficam lado a lado, centralizadas sobre o botão, 13 px acima da barra.
use std::cell::RefCell;
use std::mem::{size_of, zeroed};
use std::ptr::null_mut;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows_sys::Win32::Graphics::Gdi::{MonitorFromRect, MONITOR_DEFAULTTONEAREST};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::overlay::scale;
use crate::{capture, log, mover, st};

pub const HEADER_H: i32 = 40;
/// Espaço à direita do cabeçalho reservado para o X de fechar.
pub const CLOSE_AREA: i32 = 44;
const IMG_MAX_W: f64 = 199.0;
const IMG_MAX_H: f64 = 108.0;
const PAD_W: i32 = 17;
const PAD_BOTTOM: i32 = 8;
const MIN_CARD_W: i32 = 160;
const CARD_GAP: i32 = 0;
const ABOVE_TASKBAR: i32 = 13;
const EDGE_MARGIN: i32 = 8;

pub struct Card {
    pub hwnd: HWND,
    pub rect: RECT,
}

struct Button {
    name: String,
    app: String,
    count: usize,
    rect: RECT,
    taskbar: HWND,
    at: Instant,
}

thread_local! {
    static BUTTON: RefCell<Option<Button>> = const { RefCell::new(None) };
    /// Ordem descoberta das miniaturas (chave = botão + janelas), reaproveitada enquanto
    /// o mouse estiver nas miniaturas.
    static ORDER: RefCell<Option<(String, Vec<HWND>, Instant)>> = const { RefCell::new(None) };
}

/// "WhatsApp - 1 janela em execução" → ("WhatsApp", 1);
/// "Explorador de Arquivos- 5 executando o windows fixado" → ("Explorador de Arquivos", 5).
pub fn parse_button(name: &str) -> (String, usize) {
    let b = name.as_bytes();
    // "App - 1 janela em execução" / "App- 3 executando o windows" / "App - 2 running windows".
    // Prefere o "- N" seguido dessas palavras: uma notificação pode acrescentar mais texto
    // com números depois (ex.: "..., 3 notificações").
    let mut cut = None;
    let mut good = None;
    for (i, &c) in b.iter().enumerate() {
        if c == b'-' {
            let rest = name[i + 1..].trim_start();
            if rest.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                cut = Some(i);
                let words = rest.trim_start_matches(|c: char| c.is_ascii_digit()).to_lowercase();
                let words = words.trim_start();
                if good.is_none() && ["janela", "execut", "window", "running"].iter().any(|k| words.starts_with(k)) {
                    good = Some(i);
                }
            }
        }
    }
    let cut = good.or(cut);
    match cut {
        Some(i) => {
            let rest = name[i + 1..].trim_start();
            let n: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            (name[..i].trim().to_string(), n.parse().unwrap_or(1))
        }
        None => (name.trim().to_string(), 1),
    }
}

/// Retângulo do último botão sob o mouse, para o gancho da rodinha (outra thread).
pub static BUTTON_RECT: std::sync::Mutex<Option<(RECT, Instant)>> = std::sync::Mutex::new(None);

pub fn set_button(name: &str, rect: RECT, taskbar: HWND) {
    if let Ok(mut g) = BUTTON_RECT.lock() {
        *g = Some((rect, Instant::now()));
    }
    BUTTON.with(|b| {
        let mut b = b.borrow_mut();
        if let Some(old) = b.as_mut() {
            if old.name == name && old.rect.left == rect.left && old.rect.top == rect.top {
                old.at = Instant::now();
                return;
            }
        }
        let (app, count) = parse_button(name);
        *b = Some(Button { name: name.to_string(), app, count, rect, taskbar, at: Instant::now() });
    });
}

/// O mouse continua nas miniaturas: o botão segue valendo.
pub fn touch_button() {
    BUTTON.with(|b| {
        if let Some(b) = b.borrow_mut().as_mut() {
            b.at = Instant::now();
        }
    });
}

pub fn contains(r: &RECT, pt: POINT) -> bool {
    pt.x >= r.left && pt.x < r.right && pt.y >= r.top && pt.y < r.bottom
}

/// Dentro da área das miniaturas com folga: 40 px dos lados, 60 px acima (onde ficam as
/// setas) e até a barra de tarefas embaixo.
pub fn near_any(cards: &[Card], pt: POINT) -> bool {
    let Some(first) = cards.first() else { return false };
    let mut u = first.rect;
    for c in cards {
        u.left = u.left.min(c.rect.left);
        u.right = u.right.max(c.rect.right);
        u.top = u.top.min(c.rect.top);
        u.bottom = u.bottom.max(c.rect.bottom);
    }
    pt.x >= u.left - 40 && pt.x < u.right + 40 && pt.y >= u.top - 60 && pt.y < u.bottom + 60
}

pub unsafe fn class_name(h: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = GetClassNameW(h, buf.as_mut_ptr(), buf.len() as i32);
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

unsafe fn window_text(h: HWND) -> String {
    let mut buf = [0u16; 512];
    let n = GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32);
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

struct Win {
    hwnd: HWND,
    title: String,
    pid: u32,
}

/// Janelas que aparecem na barra de tarefas (aproximação das regras do Windows).
unsafe fn taskbar_windows() -> Vec<Win> {
    unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> BOOL {
        let v = &mut *(lp as *mut Vec<Win>);
        if IsWindowVisible(h) == 0 {
            return 1;
        }
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        let owner = GetWindow(h, GW_OWNER);
        if ex & WS_EX_TOOLWINDOW != 0 || (!owner.is_null() && ex & WS_EX_APPWINDOW == 0) {
            return 1;
        }
        let mut cloaked: u32 = 0;
        DwmGetWindowAttribute(h, DWMWA_CLOAKED as _, &mut cloaked as *mut u32 as *mut _, 4);
        if cloaked != 0 {
            return 1;
        }
        let cls = class_name(h);
        if matches!(cls.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") {
            return 1;
        }
        let title = window_text(h);
        if title.is_empty() {
            return 1;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, &mut pid);
        v.push(Win { hwnd: h, title, pid });
        1
    }
    let (overlay, main) = st(|s| (s.overlay, s.main));
    let mut v: Vec<Win> = Vec::new();
    EnumWindows(Some(cb), &mut v as *mut _ as LPARAM);
    v.retain(|w| w.hwnd != overlay && w.hwnd != main);
    v
}

/// Texto para comparação: minúsculo e sem caracteres invisíveis (o Edge, por exemplo, põe
/// um espaço de largura zero em "Microsoft\u{200B} Edge" no título das janelas).
pub fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(c, '\u{200B}'..='\u{200F}' | '\u{FEFF}' | '\u{2060}'))
        .collect::<String>()
        .to_lowercase()
}

/// Nomes de um processo para reconhecer o aplicativo do botão: o nome do .exe e, das
/// propriedades do arquivo, a "Descrição" e o "Nome do produto" (ex.: "Microsoft Edge").
unsafe fn process_names(pid: u32) -> Vec<String> {
    use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    let mut names = Vec::new();
    let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if h.is_null() {
        return names;
    }
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len) != 0;
    CloseHandle(h);
    if !ok {
        return names;
    }
    let full = String::from_utf16_lossy(&buf[..len as usize]);
    if let Some(stem) = std::path::Path::new(&full).file_stem().and_then(|s| s.to_str()) {
        names.push(stem.to_string());
    }
    let mut path: Vec<u16> = buf[..len as usize].to_vec();
    path.push(0);
    let size = GetFileVersionInfoSizeW(path.as_ptr(), null_mut());
    if size == 0 {
        return names;
    }
    let mut data = vec![0u8; size as usize];
    if GetFileVersionInfoW(path.as_ptr(), 0, size, data.as_mut_ptr() as *mut _) == 0 {
        return names;
    }
    // Primeiro idioma/codificação da tabela de traduções.
    let mut p: *mut core::ffi::c_void = null_mut();
    let mut n: u32 = 0;
    let q = crate::wide("\\VarFileInfo\\Translation");
    let tr = if VerQueryValueW(data.as_ptr() as *const _, q.as_ptr(), &mut p, &mut n) != 0 && n >= 4 {
        let w = std::slice::from_raw_parts(p as *const u16, 2);
        format!("{:04x}{:04x}", w[0], w[1])
    } else {
        "040904b0".to_string()
    };
    for field in ["FileDescription", "ProductName"] {
        let q = crate::wide(&format!("\\StringFileInfo\\{tr}\\{field}"));
        if VerQueryValueW(data.as_ptr() as *const _, q.as_ptr(), &mut p, &mut n) != 0 && n > 0 {
            let s = std::slice::from_raw_parts(p as *const u16, n as usize);
            let s = String::from_utf16_lossy(s).trim_end_matches('\0').trim().to_string();
            if !s.is_empty() {
                names.push(s);
            }
        }
    }
    names
}

thread_local! {
    static NAMES: RefCell<std::collections::HashMap<u32, Vec<String>>> = RefCell::new(Default::default());
}

/// Nomes do processo, normalizados e sem espaços (cache por PID).
fn names_cached(pid: u32) -> Vec<String> {
    if let Some(d) = NAMES.with(|m| m.borrow().get(&pid).cloned()) {
        return d;
    }
    let d: Vec<String> = unsafe { process_names(pid) }.iter().map(|d| squash(d)).collect();
    NAMES.with(|m| {
        let mut m = m.borrow_mut();
        if m.len() > 500 {
            m.clear();
        }
        m.insert(pid, d.clone());
    });
    d
}

/// norm() sem espaços nem hífens: "Grid Craft", "gridcraft" e "Grid-Craft" ficam iguais.
pub fn squash(s: &str) -> String {
    norm(s).chars().filter(|c| !c.is_whitespace() && *c != '-' && *c != '_').collect()
}

/// O processo é do aplicativo do botão?
fn process_is_app(pid: u32, app: &str) -> bool {
    let key = squash(app);
    !key.is_empty() && names_cached(pid).iter().any(|n| *n == key)
}

/// Janelas do aplicativo do botão: pelo título; se não bastar, pelo nome do programa
/// (descrição do .exe) e pelas outras janelas dos mesmos processos.
unsafe fn app_windows(app: &str, count: usize) -> Vec<Win> {
    let mut out = app_windows_z(app, count);
    // Ordem provisória; a ordem real é descoberta por comparação de imagens.
    out.sort_by_key(|w| w.hwnd as usize);
    out
}

/// Janelas do aplicativo na ordem de uso (a usada por último primeiro). Se alguma for de
/// um processo do próprio app, descarta as que só batem pelo título (ex.: uma aba do
/// navegador chamada "WhatsApp Web").
pub unsafe fn app_windows_recent(app: &str, count: usize) -> Vec<HWND> {
    let all = app_windows_z(app, count);
    let own: Vec<HWND> = all.iter().filter(|w| process_is_app(w.pid, app)).map(|w| w.hwnd).collect();
    let mut v: Vec<HWND> = if own.is_empty() { all.iter().map(|w| w.hwnd).collect() } else { own };
    // A ordem na tela não serve para janelas minimizadas (minimizar joga a janela para o fim):
    // usa a ordem em que foram ativadas por último; as nunca vistas ficam depois, na ordem da tela.
    v.sort_by_key(|&h| std::cmp::Reverse(last_active(h)));
    v
}

thread_local! {
    static ACTIVE: RefCell<std::collections::HashMap<usize, u64>> = RefCell::new(Default::default());
    static ACTIVE_SEQ: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn last_active(h: HWND) -> u64 {
    ACTIVE.with(|m| m.borrow().get(&(h as usize)).copied().unwrap_or(0))
}

/// Chamado quando uma janela vira a janela ativa (gancho EVENT_SYSTEM_FOREGROUND).
pub fn note_active(h: HWND) {
    let n = ACTIVE_SEQ.with(|c| {
        c.set(c.get() + 1);
        c.get()
    });
    ACTIVE.with(|m| {
        let mut m = m.borrow_mut();
        if m.len() > 2000 {
            m.retain(|&k, _| unsafe { IsWindow(k as HWND) } != 0);
        }
        m.insert(h as usize, n);
    });
}

thread_local! {
    /// Última minimização vista: depois dela o Windows ativa sozinho outra janela, e essa
    /// ativação automática não pode passar a minimizada para trás na ordem de uso.
    static LAST_MIN: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
}

/// Liga o registro de qual janela foi usada por último (na thread da interface).
/// Conta como uso: virar a janela ativa e ser minimizada.
pub unsafe fn track_activation() {
    use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
    unsafe extern "system" fn cb(_: HWINEVENTHOOK, ev: u32, h: HWND, obj: i32, _: i32, _: u32, _: u32) {
        if obj != 0 || h.is_null() {
            return;
        }
        let root = GetAncestor(h, GA_ROOT);
        if ev == EVENT_SYSTEM_MINIMIZESTART {
            note_active(root);
            LAST_MIN.with(|c| c.set(Some(Instant::now())));
        } else {
            let auto = LAST_MIN.with(|c| c.get().is_some_and(|t| t.elapsed() < Duration::from_millis(800)));
            if !auto {
                note_active(root);
            }
        }
    }
    SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, null_mut(), Some(cb), 0, 0, WINEVENT_OUTOFCONTEXT);
    SetWinEventHook(EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZESTART, null_mut(), Some(cb), 0, 0, WINEVENT_OUTOFCONTEXT);
    let fg = GetForegroundWindow();
    if !fg.is_null() {
        note_active(fg);
    }
}

/// Botão da barra de tarefas visto há pouco sob o mouse que contém o ponto: (app, janelas).
pub fn button_at(pt: POINT) -> Option<(String, usize, RECT)> {
    BUTTON.with(|b| {
        b.borrow().as_ref().and_then(|b| {
            (b.at.elapsed() < Duration::from_secs(60) && contains(&b.rect, pt))
                .then(|| (b.app.clone(), b.count, b.rect))
        })
    })
}

/// Janelas do aplicativo do botão, na ordem do Windows (de cima para baixo).
unsafe fn app_windows_z(app: &str, count: usize) -> Vec<Win> {
    let all = taskbar_windows();
    let key = norm(app);
    let mut pids: Vec<u32> = Vec::new();
    let mut out: Vec<Win> = Vec::new();
    let mut rest: Vec<Win> = Vec::new();
    for w in all {
        if norm(&w.title).contains(&key) {
            if !pids.contains(&w.pid) {
                pids.push(w.pid);
            }
            out.push(w);
        } else {
            rest.push(w);
        }
    }
    if out.len() < count {
        let (mut more, rest2): (Vec<Win>, Vec<Win>) = rest
            .into_iter()
            .partition(|w| pids.contains(&w.pid) || process_is_app(w.pid, app));
        out.append(&mut more);
        rest = rest2;
        let _ = rest;
    }
    out
}

/// Tamanho da miniatura de uma janela (a 96 dpi).
unsafe fn card_size(h: HWND) -> (i32, i32) {
    let r = if IsIconic(h) != 0 {
        let mut wp: WINDOWPLACEMENT = zeroed();
        wp.length = size_of::<WINDOWPLACEMENT>() as u32;
        GetWindowPlacement(h, &mut wp);
        if wp.flags & WPF_RESTORETOMAXIMIZED != 0 {
            // Minimizada a partir de maximizada: a miniatura tem o formato do monitor.
            mover::monitor_info(MonitorFromRect(&wp.rcNormalPosition, MONITOR_DEFAULTTONEAREST))
                .map(|m| m.rcWork)
                .unwrap_or(wp.rcNormalPosition)
        } else {
            wp.rcNormalPosition
        }
    } else {
        mover::frame_rect(h)
    };
    let ww = (r.right - r.left).max(1) as f64;
    let wh = (r.bottom - r.top).max(1) as f64;
    let s = (IMG_MAX_W / ww).min(IMG_MAX_H / wh);
    let (iw, ih) = ((ww * s).round() as i32, (wh * s).round() as i32);
    ((iw + PAD_W).max(MIN_CARD_W), ih + HEADER_H + PAD_BOTTOM)
}

/// Retângulos das miniaturas do botão sob o mouse (vazio se não houver botão recente).
/// `resolve`: com várias janelas, descobre qual miniatura é de qual janela comparando
/// imagens (só faz sentido com as miniaturas já desenhadas na tela).
pub fn cards(resolve: bool) -> Vec<Card> {
    let btn = BUTTON.with(|b| {
        b.borrow().as_ref().and_then(|b| {
            (b.at.elapsed() < Duration::from_secs(10)).then(|| (b.app.clone(), b.count, b.rect, b.taskbar, b.name.clone()))
        })
    });
    let Some((app, count, brect, taskbar, name)) = btn else { return Vec::new() };
    unsafe {
        let wins = app_windows(&app, count);
        if wins.is_empty() {
            if log::enabled() {
                crate::overlay::log_once(&format!("vazio:{name}"), || dump_windows(&name, &app));
            }
            return Vec::new();
        }
        let mut dpi = GetDpiForWindow(taskbar);
        if dpi == 0 {
            dpi = 96;
        }
        let sizes: Vec<(i32, i32)> = wins
            .iter()
            .map(|w| {
                let (cw, ch) = card_size(w.hwnd);
                (scale(cw, dpi), scale(ch, dpi))
            })
            .collect();
        let row_h = sizes.iter().map(|s| s.1).max().unwrap_or(0);
        let gap = scale(CARD_GAP, dpi);
        let total: i32 = sizes.iter().map(|s| s.0).sum::<i32>() + gap * (sizes.len() as i32 - 1);
        let cx = (brect.left + brect.right) / 2;
        let mut left = cx - total / 2;
        if let Some(mi) = mover::monitor_info(MonitorFromRect(&brect, MONITOR_DEFAULTTONEAREST)) {
            let m = mi.rcMonitor;
            let margin = scale(EDGE_MARGIN, dpi);
            left = left.min(m.right - margin - total).max(m.left + margin);
        }
        let bottom = brect.top - scale(ABOVE_TASKBAR, dpi);
        let mut cards = Vec::new();
        for (w, (cw, _)) in wins.iter().zip(&sizes) {
            cards.push(Card { hwnd: w.hwnd, rect: RECT { left, top: bottom - row_h, right: left + cw, bottom } });
            left += cw + gap;
        }
        if resolve && wins.len() > 1 && wins.len() <= 12 {
            resolve_order(&name, &wins, &mut cards, scale(HEADER_H, dpi), scale(PAD_W / 2 + 4, dpi));
        }
        if log::enabled() {
            let d: Vec<String> = wins
                .iter()
                .zip(&cards)
                .map(|(w, c)| {
                    let f = mover::frame_rect(w.hwnd);
                    format!(
                        "'{}' hwnd={:?} pid={} janela={},{} {}x{} min={} max={} -> {},{} {}x{}",
                        w.title, w.hwnd, w.pid, f.left, f.top, f.right - f.left, f.bottom - f.top,
                        IsIconic(w.hwnd), IsZoomed(w.hwnd),
                        c.rect.left, c.rect.top, c.rect.right - c.rect.left, c.rect.bottom - c.rect.top
                    )
                })
                .collect();
            crate::overlay::log_once(&format!("cards:{name}:{}", d.join("|")), || {
                format!("botão '{name}' (app '{app}', {count}): {}", d.join(" ; "))
            });
        }
        cards
    }
}

unsafe fn resolve_order(name: &str, wins: &[Win], cards: &mut [Card], header: i32, inset: i32) {
    let mut ids: Vec<usize> = wins.iter().map(|w| w.hwnd as usize).collect();
    ids.sort();
    let key = format!("{name}:{ids:?}");
    let cached = ORDER.with(|o| {
        let mut o = o.borrow_mut();
        match o.as_mut() {
            Some((k, order, at)) if *k == key && at.elapsed() < Duration::from_secs(5) => {
                *at = Instant::now();
                Some(order.clone())
            }
            _ => None,
        }
    });
    let order = match cached {
        Some(o) => o,
        None => {
            let shots: Vec<Option<capture::Sig>> = cards
                .iter()
                .map(|c| {
                    let r = c.rect;
                    capture::screen(&RECT {
                        left: r.left + inset,
                        top: r.top + header + inset / 2,
                        right: r.right - inset,
                        bottom: r.bottom - inset,
                    })
                })
                .collect();
            let sigs: Vec<Option<capture::Sig>> = wins.iter().map(|w| capture::window(w.hwnd)).collect();
            let a = capture::assign(&shots, &sigs);
            let order: Vec<HWND> = a.iter().map(|&j| wins[j].hwnd).collect();
            if log::enabled() {
                let t: Vec<String> = order.iter().map(|h| window_text(*h)).collect();
                log::line(&format!("ordem descoberta das miniaturas: {}", t.join(" | ")));
            }
            ORDER.with(|o| *o.borrow_mut() = Some((key, order.clone(), Instant::now())));
            order
        }
    };
    for (c, h) in cards.iter_mut().zip(order) {
        c.hwnd = h;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn titulo_do_edge_com_espaco_invisivel() {
        let titulo = "Nova guia - Pessoal \u{2014} Microsoft\u{200B} Edge";
        assert!(norm(titulo).contains(&norm("Microsoft Edge")));
    }
    #[test]
    fn nome_do_botao() {
        assert_eq!(parse_button("Microsoft Edge - 1 janela em execução fixado"), ("Microsoft Edge".to_string(), 1));
        assert_eq!(parse_button("Explorador de Arquivos- 5 executando o windows fixado"), ("Explorador de Arquivos".to_string(), 5));
        assert_eq!(parse_button("Steam- 2 executando o windows"), ("Steam".to_string(), 2));
    }
}

/// Diagnóstico: todas as janelas visíveis de nível superior.
fn dump_windows(name: &str, app: &str) -> String {
    unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> BOOL {
        let v = &mut *(lp as *mut Vec<String>);
        if IsWindowVisible(h) == 0 {
            return 1;
        }
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        let owner = GetWindow(h, GW_OWNER);
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, &mut pid);
        let mut cloaked: u32 = 0;
        DwmGetWindowAttribute(h, DWMWA_CLOAKED as _, &mut cloaked as *mut u32 as *mut _, 4);
        v.push(format!(
            "[{:?} '{}' classe={} pid={} desc='{}' ex={:#x} dono={:?} cloaked={}]",
            h,
            window_text(h),
            class_name(h),
            pid,
            names_cached(pid).join("|"),
            ex,
            owner,
            cloaked
        ));
        1
    }
    let mut v: Vec<String> = Vec::new();
    unsafe { EnumWindows(Some(cb), &mut v as *mut _ as LPARAM) };
    format!("nenhuma janela para o botão '{name}' (app '{}'): {}", norm(app), v.join(" "))
}

/// Para o log: título, classe, processo e estado de uma janela.
pub fn describe_window(h: HWND) -> String {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, &mut pid);
        let estado = if IsIconic(h) != 0 {
            "minimizada"
        } else if IsZoomed(h) != 0 {
            "maximizada"
        } else {
            "normal"
        };
        let r = crate::mover::frame_rect(h);
        format!(
            "'{}' classe={} processo={} {estado} em {:?}",
            window_text(h),
            class_name(h),
            names_cached(pid).join("|"),
            (r.left, r.top, r.right, r.bottom)
        )
    }
}

/// Para o log: todas as janelas visíveis de nível superior.
pub fn describe_all_windows() -> String {
    unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> BOOL {
        let v = &mut *(lp as *mut Vec<String>);
        if IsWindowVisible(h) == 0 || window_text(h).is_empty() {
            return 1;
        }
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        let owner = GetWindow(h, GW_OWNER);
        let mut cloaked: u32 = 0;
        DwmGetWindowAttribute(h, DWMWA_CLOAKED as _, &mut cloaked as *mut u32 as *mut _, 4);
        v.push(format!("[{} ex={:#x} dono={} cloaked={}]", describe_window(h), ex, !owner.is_null(), cloaked));
        1
    }
    let mut v: Vec<String> = Vec::new();
    unsafe { EnumWindows(Some(cb), &mut v as *mut _ as LPARAM) };
    v.join(" ")
}

/// Janelas da barra de tarefas que não pertencem a nenhum outro botão: quando o nome do
/// botão não aparece no título nem no processo (ex.: atalho "Git Bash" abre "mintty").
/// Só devolve algo se sobrar exatamente o número de janelas do botão (senão seria chute).
pub unsafe fn unclaimed_windows(app: &str, count: usize) -> Vec<HWND> {
    let buttons = crate::overlay::all_task_buttons();
    let mut claimed: Vec<HWND> = Vec::new();
    for b in &buttons {
        let (other, n) = parse_button(b);
        if norm(&other) == norm(app) {
            continue;
        }
        for w in app_windows_z(&other, n) {
            claimed.push(w.hwnd);
        }
    }
    let left: Vec<Win> = taskbar_windows().into_iter().filter(|w| !claimed.contains(&w.hwnd)).collect();
    log::line(&format!(
        "botões na barra: {:?}; janelas sem botão: {}",
        buttons,
        left.iter().map(|w| format!("'{}'", w.title)).collect::<Vec<_>>().join(", ")
    ));
    if left.len() == count {
        left.into_iter().map(|w| w.hwnd).collect()
    } else {
        Vec::new()
    }
}
