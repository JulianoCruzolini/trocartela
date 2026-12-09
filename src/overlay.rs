//! A janelinha com as duas setas: quando aparece, onde, desenho e cliques.
//!
//! No Windows 11 o conteúdo das miniaturas da barra de tarefas não é exposto (nem por UI
//! Automation). Por isso o app descobre qual botão da barra está sob o mouse (esse sim é
//! exposto) e calcula onde o Windows desenha cada miniatura (ver `thumbs.rs`).
use std::cell::Cell;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::mover::{self, Dir};
use crate::thumbs;
use crate::uia::Uia;
use crate::{log, st, wide, Part};

// Medidas em pixels a 100% de escala (multiplicadas pelo DPI do monitor).
const BASE_W: i32 = 64;
const BASE_H: i32 = 28;
/// Degradê à esquerda das setas: o título da miniatura some suavemente por baixo delas.
const FADE_W: i32 = 18;
/// Tempo que as setas continuam visíveis depois que o mouse sai da miniatura.
const HIDE_DELAY: Duration = Duration::from_millis(350);
const WM_MOUSELEAVE: u32 = 0x02A3;

const GLYPH_LEFT: &str = "\u{E76B}"; // ChevronLeft  (Segoe MDL2 Assets)
const GLYPH_RIGHT: &str = "\u{E76C}"; // ChevronRight

/// Janela (do Windows 11) que desenha as miniaturas da barra de tarefas.
const THUMBNAIL_CLASSES: &[&str] = &["XamlExplorerHostIslandWindow", "TaskListThumbnailWnd"];

pub fn scale(v: i32, dpi: u32) -> i32 {
    v * dpi as i32 / 96
}

thread_local! {
    static UIA: Option<Uia> = Uia::new();
    static LAST_PT: Cell<(i32, i32)> = const { Cell::new((i32::MIN, i32::MIN)) };
    static SEEN: std::cell::RefCell<std::collections::HashSet<String>> = std::cell::RefCell::new(Default::default());
}

/// Nomes de todos os botões de app de todas as barras de tarefas.
pub fn all_task_buttons() -> Vec<String> {
    unsafe {
        let mut bars = Vec::new();
        for cls in ["Shell_TrayWnd", "Shell_SecondaryTrayWnd"] {
            let c = wide(cls);
            let mut h: HWND = null_mut();
            loop {
                h = FindWindowExW(null_mut(), h, c.as_ptr(), null());
                if h.is_null() || bars.len() > 8 {
                    break;
                }
                bars.push(h);
            }
        }
        UIA.with(|u| u.as_ref().map(|u| u.task_buttons(&bars))).unwrap_or_default()
    }
}

/// UI Automation disponível (sem ele não dá para saber qual app está sob o mouse).
pub fn uia_ok() -> bool {
    UIA.with(|u| u.is_some())
}

/// Grava no log de diagnóstico uma única vez por chave.
pub fn log_once(key: &str, msg: impl FnOnce() -> String) {
    if !log::enabled() {
        return;
    }
    SEEN.with(|seen| {
        let mut seen = seen.borrow_mut();
        if seen.len() < 2000 && seen.insert(key.to_string()) {
            log::line(&msg());
        }
    });
}

/// Chamado pelo timer.
pub fn tick() {
    unsafe {
        let (overlay, paused, last_seen, visible) =
            st(|s| (s.overlay, s.paused, s.last_seen, s.visible));
        if paused {
            return;
        }
        let mut pt: POINT = zeroed();
        if GetCursorPos(&mut pt) == 0 {
            return;
        }
        if !follow_thumbnail() {
            hide(); // a miniatura fechou: as setas somem junto
            return;
        }
        let under = WindowFromPoint(pt);
        if under == overlay {
            st(|s| s.last_seen = Instant::now());
            return; // mouse sobre as setas: mantém como está
        }
        if (GetAsyncKeyState(VK_LBUTTON as i32) as u16) & 0x8000 != 0 {
            hide();
            return;
        }
        if visible && LAST_PT.get() == (pt.x, pt.y) {
            st(|s| s.last_seen = Instant::now());
            return; // mouse parado: nada mudou
        }
        LAST_PT.set((pt.x, pt.y));

        let root = if under.is_null() { null_mut() } else { GetAncestor(under, GA_ROOT) };
        let cls = if root.is_null() { String::new() } else { thumbs::class_name(root) };

        if !st(|s| s.arrows) {
            // Só a rodinha: basta saber qual botão da barra está sob o mouse.
            if cls == "Shell_TrayWnd" || cls == "Shell_SecondaryTrayWnd" {
                taskbar_button_at(pt, root);
            }
            return;
        }

        let mut shown = false;
        if cls == "Shell_TrayWnd" || cls == "Shell_SecondaryTrayWnd" {
            // Sobre a barra de tarefas: guarda qual botão (aplicativo) está sob o mouse.
            if taskbar_button_at(pt, root) {
                // Com uma janela só, já mostra as setas na miniatura dela.
                let cards = thumbs::cards(false);
                if cards.len() == 1 {
                    shown = show_on_card(&cards[0], root);
                }
            }
        } else if THUMBNAIL_CLASSES.iter().any(|c| *c == cls) {
            // Sobre as miniaturas: qual delas está sob o mouse?
            let cards = thumbs::cards(true);
            if let Some(c) = cards.iter().find(|c| thumbs::contains(&c.rect, pt)) {
                thumbs::touch_button();
                shown = show_on_card(c, root);
            } else if visible && thumbs::near_any(&cards, pt) {
                // Perto das miniaturas (ou a medida calculada ficou um pouco menor que a
                // real): mantém as setas para o mouse conseguir chegar até elas.
                thumbs::touch_button();
                shown = true;
            }
        }
        if shown {
            st(|s| s.last_seen = Instant::now());
        } else if last_seen.elapsed() > HIDE_DELAY {
            hide();
        }
    }
}

/// Elementos de UI Automation sob o ponto, para o log ("classe 'nome' | pai | avô").
pub fn describe_at(pt: POINT) -> String {
    let chain = UIA.with(|u| u.as_ref().map(|u| u.chain_at(pt.x, pt.y, 3))).unwrap_or_default();
    if chain.is_empty() {
        return "(UI Automation não respondeu)".into();
    }
    chain
        .iter()
        .map(|n| format!("{} '{}' [{},{} {}x{}]", n.class, n.name, n.rect.left, n.rect.top, n.rect.right - n.rect.left, n.rect.bottom - n.rect.top))
        .collect::<Vec<_>>()
        .join(" | ")
}

/// Descobre o botão de app da barra de tarefas sob o mouse e guarda-o (para a rodinha).
/// Windows 11: elemento "Taskbar.TaskListButtonAutomationPeer".
/// Windows 10 (ou barra antiga): botão filho da lista "MSTaskListWClass".
unsafe fn taskbar_button_at(pt: POINT, root: HWND) -> bool {
    let Some(chain) = UIA.with(|u| u.as_ref().map(|u| u.chain_at(pt.x, pt.y, 3))) else {
        log_once("uia-ausente", || "UI Automation indisponível: não dá para saber qual app está sob o mouse".into());
        return false;
    };
    let classes: Vec<&str> = chain.iter().map(|n| n.class.as_str()).collect();
    let found = match chain.first() {
        Some(n) if n.class == "Taskbar.TaskListButtonAutomationPeer" => Some(n),
        Some(n) if n.class != "MSTaskListWClass" && classes.get(1) == Some(&"MSTaskListWClass") => Some(n),
        _ => None,
    };
    // Registra cada tipo de elemento diferente encontrado na barra (uma vez por tipo).
    let sig = classes.join(">");
    log_once(&format!("barra:{sig}"), || {
        format!(
            "barra de tarefas, elemento sob o mouse ({}): {}",
            if found.is_some() { "reconhecido como botão de app" } else { "não é botão de app" },
            chain
                .iter()
                .map(|n| format!("{} '{}'", n.class, n.name))
                .collect::<Vec<_>>()
                .join(" | ")
        )
    });
    match found {
        Some(n) if !n.name.is_empty() => {
            log_once(&format!("botao:{}", n.name), || format!("botão de app: '{}' em {:?}", n.name, (n.rect.left, n.rect.top, n.rect.right, n.rect.bottom)));
            thumbs::set_button(&n.name, n.rect, root);
            true
        }
        _ => button_by_rect(pt, root),
    }
}

/// Plano B: às vezes (botão piscando por causa de uma notificação, por exemplo) o UI Automation
/// devolve a barra inteira em vez do botão sob o mouse. Aí procura entre todos os botões da
/// barra o que contém o ponto. Guarda a lista por 1 s para não refazer a busca a cada passo.
unsafe fn button_by_rect(pt: POINT, root: HWND) -> bool {
    thread_local! {
        static CACHE: std::cell::RefCell<Option<(HWND, Instant, Vec<crate::uia::Node>)>> = const { std::cell::RefCell::new(None) };
    }
    let hit = CACHE.with(|c| {
        let mut c = c.borrow_mut();
        let fresh = matches!(&*c, Some((r, t, _)) if *r == root && t.elapsed() < Duration::from_secs(1));
        if !fresh {
            let nodes = UIA.with(|u| u.as_ref().map(|u| u.task_button_nodes(&[root]))).unwrap_or_default();
            *c = Some((root, Instant::now(), nodes));
        }
        c.as_ref().and_then(|(_, _, v)| {
            v.iter().find(|n| !n.name.is_empty() && thumbs::contains(&n.rect, pt)).map(|n| (n.name.clone(), n.rect))
        })
    });
    match hit {
        Some((name, rect)) => {
            log_once(&format!("botao-b:{name}"), || format!("botão de app (achado pela posição): '{name}' em {:?}", (rect.left, rect.top, rect.right, rect.bottom)));
            thumbs::set_button(&name, rect, root);
            true
        }
        None => false,
    }
}

/// Mostra as setas sobre a borda de cima da miniatura.
unsafe fn show_on_card(card: &thumbs::Card, host: HWND) -> bool {
    let mut dpi = GetDpiForWindow(host);
    if dpi == 0 {
        dpi = 96;
    }
    let (w, h) = (scale(BASE_W + FADE_W, dpi), scale(BASE_H, dpi));
    // Sem UIAccess, a miniatura fica numa camada do Windows acima de qualquer janela comum,
    // então as setas vão logo acima dela (coladas na borda de cima, alinhadas à direita).
    let (x, y) = if st(|s| s.ui_access) {
        // Com UIAccess as setas ficam acima da camada das miniaturas: no cabeçalho, ao lado do X.
        (
            card.rect.right - scale(thumbs::CLOSE_AREA, dpi) - w,
            card.rect.top + (scale(thumbs::HEADER_H, dpi) - h) / 2,
        )
    } else {
        (card.rect.right - scale(8, dpi) - w, card.rect.top - h)
    };
    st(|s| s.card = card.rect);
    show_at(card.hwnd, x, y, w, h, dpi)
}

unsafe fn show_at(target: HWND, x: i32, y: i32, w: i32, h: i32, dpi: u32) -> bool {
    let mons = st(|s| s.monitors.clone());
    if mons.len() < 2 {
        return false;
    }
    let Some(mi) = mover::window_monitor(target) else { return false };
    let can_left = mover::neighbor(&mons, &mi.rcMonitor, Dir::Left).is_some();
    let can_right = mover::neighbor(&mons, &mi.rcMonitor, Dir::Right).is_some();
    let rect = RECT { left: x, top: y, right: x + w, bottom: y + h };

    let (overlay, moved, repaint, dpi_changed, old_font) = st(|s| {
        let moved = !s.visible
            || s.target != target
            || s.ov_rect.left != rect.left
            || s.ov_rect.top != rect.top
            || s.ov_rect.right != rect.right
            || s.ov_rect.bottom != rect.bottom;
        let repaint = moved || s.can_left != can_left || s.can_right != can_right;
        let dpi_changed = s.dpi != dpi;
        if s.target != target {
            s.hover = Part::None;
            s.pressed = Part::None;
        }
        s.target = target;
        s.can_left = can_left;
        s.can_right = can_right;
        s.ov_rect = rect;
        s.visible = true;
        let old_font = if dpi_changed { s.font } else { null_mut() };
        s.dpi = dpi;
        (s.overlay, moved, repaint, dpi_changed, old_font)
    });

    if dpi_changed {
        let face = wide("Segoe MDL2 Assets");
        let font = CreateFontW(
            -scale(12, dpi),
            0,
            0,
            0,
            FW_NORMAL as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            ANTIALIASED_QUALITY as u32,
            DEFAULT_PITCH as u32,
            face.as_ptr(),
        );
        st(|s| s.font = font);
        if !old_font.is_null() {
            DeleteObject(old_font);
        }
    }
    if moved {
        {
            // Cor de fundo = cor do cabeçalho da miniatura, para as setas parecerem parte dela.
            let card = st(|s| s.card);
            if let Some(c) = sample_header(&card) {
                st(|s| s.bg = c);
            }
        }
        st(|s| {
            if s.visible_at.is_none() {
                s.visible_at = Some(Instant::now());
            }
        });
        render(overlay);
        SetWindowPos(overlay, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOOWNERZORDER);
        if log::enabled() {
            log::line(&format!("setas em {x},{y} para a janela {target:?}"));
        }
    }
    if repaint {
        render(overlay);
    }
    true
}

/// Cor média da faixa de cima do cabeçalho da miniatura (acima do título).
unsafe fn sample_header(card: &RECT) -> Option<u32> {
    let w = card.right - card.left;
    if w < 40 {
        return None;
    }
    let dc = GetDC(null_mut());
    let y = card.top + 3;
    let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
    for i in 0..7 {
        let x = card.left + 16 + (w - 32) * i / 6;
        let c = GetPixel(dc, x, y);
        if c == CLR_INVALID {
            continue;
        }
        r += c & 255;
        g += (c >> 8) & 255;
        b += (c >> 16) & 255;
        n += 1;
    }
    ReleaseDC(null_mut(), dc);
    (n > 0).then(|| rgb((r / n) as u8, (g / n) as u8, (b / n) as u8))
}

fn color_diff(a: u32, b: u32) -> i32 {
    let d = |s: u32| ((a >> s) & 255) as i32 - ((b >> s) & 255) as i32;
    (d(0).abs() + d(8).abs() + d(16).abs()) / 3
}

/// Enquanto as setas estão visíveis: acompanha a cor do cabeçalho (a miniatura entra com
/// animação) e, se a miniatura sumiu, esconde as setas junto.
unsafe fn follow_thumbnail() -> bool {
    let (visible, card, bg, since, overlay) = st(|s| (s.visible, s.card, s.bg, s.visible_at, s.overlay));
    if !visible {
        return true;
    }
    let Some(c) = sample_header(&card) else { return true };
    let young = since.is_some_and(|t| t.elapsed() < Duration::from_millis(700));
    let d = color_diff(c, bg);
    if young {
        if d > 4 {
            st(|s| s.bg = c);
            render(overlay);
        }
        true
    } else {
        d <= 45
    }
}

pub fn hide() {
    let (overlay, was_visible) = st(|s| {
        let v = s.visible;
        s.visible = false;
        s.target = null_mut();
        s.hover = Part::None;
        s.pressed = Part::None;
        s.visible_at = None;
        (s.overlay, v)
    });
    if was_visible {
        unsafe {
            ShowWindow(overlay, SW_HIDE);
        }
    }
}

fn part_at(lp: LPARAM) -> Part {
    let x = (lp & 0xFFFF) as u16 as i16 as i32;
    let y = ((lp >> 16) & 0xFFFF) as u16 as i16 as i32;
    let r = st(|s| s.ov_rect);
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if x < 0 || y < 0 || x >= w || y >= h {
        Part::None
    } else if x < w / 2 {
        Part::Left
    } else {
        Part::Right
    }
}

fn enabled(p: Part) -> bool {
    st(|s| match p {
        Part::Left => s.can_left,
        Part::Right => s.can_right,
        Part::None => false,
    })
}

pub unsafe extern "system" fn overlay_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_ERASEBKGND => 1,
        WM_SETCURSOR => {
            let hover = st(|s| s.hover);
            let cur = if enabled(hover) { IDC_HAND } else { IDC_ARROW };
            SetCursor(LoadCursorW(null_mut(), cur));
            1
        }
        WM_MOUSEMOVE => {
            let p = part_at(lp);
            let changed = st(|s| std::mem::replace(&mut s.hover, p) != p);
            if changed {
                render(hwnd);
            }
            let mut tme = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            TrackMouseEvent(&mut tme);
            0
        }
        WM_MOUSELEAVE => {
            st(|s| s.hover = Part::None);
            render(hwnd);
            0
        }
        WM_LBUTTONDOWN => {
            let p = part_at(lp);
            st(|s| s.pressed = p);
            SetCapture(hwnd);
            render(hwnd);
            0
        }
        WM_LBUTTONUP => {
            let p = part_at(lp);
            let (pressed, target, mons) =
                st(|s| (std::mem::replace(&mut s.pressed, Part::None), s.target, s.monitors.clone()));
            ReleaseCapture();
            if p == pressed && enabled(p) {
                let dir = if p == Part::Left { Dir::Left } else { Dir::Right };
                hide();
                mover::move_window(target, &mons, dir);
            } else {
                render(hwnd);
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe fn fill(dc: HDC, r: &RECT, color: COLORREF) {
    let b = CreateSolidBrush(color);
    FillRect(dc, r, b);
    DeleteObject(b);
}

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}

/// Desenha as setas com transparência por pixel (UpdateLayeredWindow): fundo na cor do
/// cabeçalho da miniatura, com um degradê à esquerda por cima do título.
unsafe fn render(hwnd: HWND) {
    let (hover, pressed, can_l, can_r, font, dpi, bg, r) =
        st(|s| (s.hover, s.pressed, s.can_left, s.can_right, s.font, s.dpi, s.bg, s.ov_rect));
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if w <= 0 || h <= 0 {
        return;
    }
    let dpi = dpi.max(96);
    let fade = scale(FADE_W, dpi);
    let mut bi: BITMAPINFO = zeroed();
    bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = BI_RGB;
    let sdc = GetDC(null_mut());
    let mem = CreateCompatibleDC(sdc);
    let mut bits = null_mut();
    let bmp = CreateDIBSection(sdc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    if bmp.is_null() || bits.is_null() {
        DeleteDC(mem);
        ReleaseDC(null_mut(), sdc);
        return;
    }
    let old_bmp = SelectObject(mem, bmp);
    let old_font = SelectObject(mem, font);
    SetBkMode(mem, TRANSPARENT as i32);

    let lum = ((bg & 255) * 30 + ((bg >> 8) & 255) * 59 + ((bg >> 16) & 255) * 11) / 100;
    let dark = lum < 140;
    let mix = |c: u32, t: u32, k: u32| -> u32 {
        let ch = |s: u32| (((c >> s) & 255) * (100 - k) + ((t >> s) & 255) * k) / 100;
        ch(0) | ch(8) << 8 | ch(16) << 16
    };
    let fg = if dark { rgb(255, 255, 255) } else { rgb(0, 0, 0) };
    fill(mem, &RECT { left: 0, top: 0, right: w, bottom: h }, bg);
    let half = (w - fade) / 2;
    let halves = [
        (Part::Left, can_l, GLYPH_LEFT, RECT { left: fade, top: 0, right: fade + half, bottom: h }),
        (Part::Right, can_r, GLYPH_RIGHT, RECT { left: fade + half, top: 0, right: w, bottom: h }),
    ];
    for (part, on, glyph, mut rr) in halves {
        if on && hover == part {
            // Destaque como o do X de fechar: um quadrado claro com cantos arredondados.
            let k = if pressed == part { 22 } else { 14 };
            let b = CreateSolidBrush(mix(bg, fg, k));
            let oldb = SelectObject(mem, b);
            let oldp = SelectObject(mem, GetStockObject(NULL_PEN));
            let p = scale(2, dpi);
            let rad = scale(6, dpi);
            RoundRect(mem, rr.left + p, rr.top + p, rr.right - p + 1, rr.bottom - p + 1, rad, rad);
            SelectObject(mem, oldp);
            SelectObject(mem, oldb);
            DeleteObject(b);
        }
        SetTextColor(mem, if on { fg } else { mix(bg, fg, 35) });
        let g = wide(glyph);
        DrawTextW(mem, g.as_ptr(), -1, &mut rr, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    }

    // Alfa por pixel (pré-multiplicado): degradê nos primeiros `fade` pixels.
    GdiFlush();
    let px = std::slice::from_raw_parts_mut(bits as *mut u32, (w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            let a = if x < fade { (x * 255 / fade.max(1)) as u32 } else { 255 };
            let p = &mut px[(y * w + x) as usize];
            let ch = |s: u32| ((*p >> s) & 255) * a / 255;
            *p = (a << 24) | (ch(16) << 16) | (ch(8) << 8) | ch(0);
        }
    }

    let size = SIZE { cx: w, cy: h };
    let src = POINT { x: 0, y: 0 };
    let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
    UpdateLayeredWindow(hwnd, sdc, null(), &size, mem, &src, 0, &blend, ULW_ALPHA);

    SelectObject(mem, old_font);
    SelectObject(mem, old_bmp);
    DeleteObject(bmp);
    DeleteDC(mem);
    ReleaseDC(null_mut(), sdc);
}
