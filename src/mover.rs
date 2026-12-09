//! Monitores, vizinhos à esquerda/direita e a movimentação da janela.
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy)]
pub struct Monitor {
    pub rect: RECT,
    pub work: RECT,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

pub fn enum_monitors() -> Vec<Monitor> {
    unsafe extern "system" fn cb(hm: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> BOOL {
        let v = &mut *(lp as *mut Vec<Monitor>);
        if let Some(mi) = monitor_info(hm) {
            v.push(Monitor { rect: mi.rcMonitor, work: mi.rcWork });
        }
        1
    }
    let mut v: Vec<Monitor> = Vec::new();
    unsafe {
        EnumDisplayMonitors(null_mut(), null(), Some(cb), &mut v as *mut _ as LPARAM);
    }
    v
}

pub fn monitor_info(hm: HMONITOR) -> Option<MONITORINFO> {
    unsafe {
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        (GetMonitorInfoW(hm, &mut mi) != 0).then_some(mi)
    }
}

pub fn window_monitor(h: HWND) -> Option<MONITORINFO> {
    unsafe { monitor_info(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST)) }
}

/// Monitor onde a janela está; se minimizada, onde ela vai reaparecer ao restaurar.
pub fn current_monitor(h: HWND) -> Option<MONITORINFO> {
    unsafe {
        if IsIconic(h) != 0 {
            let mut wp: WINDOWPLACEMENT = zeroed();
            wp.length = size_of::<WINDOWPLACEMENT>() as u32;
            if GetWindowPlacement(h, &mut wp) != 0 {
                let (ox, oy) = workspace_offset();
                let normal = offset(&wp.rcNormalPosition, ox, oy);
                return monitor_info(MonitorFromRect(&normal, MONITOR_DEFAULTTONEAREST));
            }
        }
        window_monitor(h)
    }
}

fn w(r: &RECT) -> i32 {
    r.right - r.left
}
fn h(r: &RECT) -> i32 {
    r.bottom - r.top
}

/// Monitor mais próximo na direção pedida (sem dar a volta, ao contrário do Win+Shift+Seta).
/// Um monitor só conta como "à esquerda/direita" se estiver de fato ao lado, não empilhado.
pub fn neighbor(mons: &[Monitor], cur: &RECT, dir: Dir) -> Option<Monitor> {
    let tol = w(cur) / 4;
    let ccx = (cur.left + cur.right) / 2;
    let ccy = (cur.top + cur.bottom) / 2;
    mons.iter()
        .filter(|m| {
            let r = &m.rect;
            let cx = (r.left + r.right) / 2;
            let cy = (r.top + r.bottom) / 2;
            let tol_v = h(cur) / 4;
            match dir {
                Dir::Left => r.right <= cur.left + tol && cx < ccx,
                Dir::Right => r.left >= cur.right - tol && cx > ccx,
                Dir::Up => r.bottom <= cur.top + tol_v && cy < ccy,
                Dir::Down => r.top >= cur.bottom - tol_v && cy > ccy,
            }
        })
        .min_by_key(|m| {
            let r = &m.rect;
            let overlap = if matches!(dir, Dir::Up | Dir::Down) {
                r.right.min(cur.right) - r.left.max(cur.left)
            } else {
                r.bottom.min(cur.bottom) - r.top.max(cur.top)
            };
            let dx = ((r.left + r.right) / 2 - ccx).abs();
            let dy = ((r.top + r.bottom) / 2 - ccy).abs();
            (overlap <= 0, dx, dy)
        })
        .copied()
}

/// Retângulo visível da janela (sem as bordas invisíveis de redimensionamento do Windows 10/11).
pub fn frame_rect(hw: HWND) -> RECT {
    unsafe {
        let mut r: RECT = zeroed();
        let hr = DwmGetWindowAttribute(
            hw,
            DWMWA_EXTENDED_FRAME_BOUNDS as _,
            &mut r as *mut RECT as *mut c_void,
            size_of::<RECT>() as u32,
        );
        if hr != 0 || w(&r) <= 0 {
            GetWindowRect(hw, &mut r);
        }
        r
    }
}

fn frac(offset: i32, slack: i32) -> f64 {
    if slack <= 0 {
        0.0
    } else {
        (offset as f64 / slack as f64).clamp(0.0, 1.0)
    }
}

/// Leva `r` da área `src` para a área `dst` mantendo a posição relativa;
/// o tamanho é mantido, reduzido só se não couber.
fn map_rect(r: &RECT, src: &RECT, dst: &RECT) -> RECT {
    let (rw, rh) = (w(r), h(r));
    let (nw, nh) = (rw.min(w(dst)), rh.min(h(dst)));
    let fx = frac(r.left - src.left, w(src) - rw);
    let fy = frac(r.top - src.top, h(src) - rh);
    let left = dst.left + (fx * (w(dst) - nw) as f64).round() as i32;
    let top = dst.top + (fy * (h(dst) - nh) as f64).round() as i32;
    RECT { left, top, right: left + nw, bottom: top + nh }
}

fn offset(r: &RECT, dx: i32, dy: i32) -> RECT {
    RECT { left: r.left + dx, top: r.top + dy, right: r.right + dx, bottom: r.bottom + dy }
}

/// rcNormalPosition usa "coordenadas de área de trabalho" (relativas à área útil do monitor
/// principal). Retorna o deslocamento para converter para coordenadas de tela.
fn workspace_offset() -> (i32, i32) {
    unsafe {
        let hm = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        match monitor_info(hm) {
            Some(mi) => (mi.rcWork.left - mi.rcMonitor.left, mi.rcWork.top - mi.rcMonitor.top),
            None => (0, 0),
        }
    }
}

/// Move a janela para o monitor vizinho. Preserva o estado maximizado e a posição relativa.
pub fn move_window(hw: HWND, mons: &[Monitor], dir: Dir) -> bool {
    unsafe {
        if hw.is_null() || IsWindow(hw) == 0 || IsHungAppWindow(hw) != 0 {
            return false;
        }
        let Some(mi) = current_monitor(hw) else { return false };
        let Some(dst) = neighbor(mons, &mi.rcMonitor, dir) else { return false };
        move_to(hw, &dst).is_ok()
    }
}

/// Move a janela para o monitor `dst`. Preserva o estado maximizado e a posição relativa.
/// Pode demorar se o app estiver ocupado (o Windows espera ele responder): chame fora da
/// thread da interface quando possível.
pub fn move_to(hw: HWND, dst: &Monitor) -> Result<(), String> {
    unsafe {
        if hw.is_null() || IsWindow(hw) == 0 {
            return Err("a janela não existe mais".into());
        }
        let Some(mi) = current_monitor(hw) else { return Err("não achei a tela da janela".into()) };
        let iconic = IsIconic(hw) != 0;
        if iconic || IsZoomed(hw) != 0 {
            // Minimizada ou maximizada: muda a posição "restaurada" para o monitor de destino.
            let mut wp: WINDOWPLACEMENT = zeroed();
            wp.length = size_of::<WINDOWPLACEMENT>() as u32;
            if GetWindowPlacement(hw, &mut wp) == 0 {
                return Err(format!("GetWindowPlacement falhou (erro {})", GetLastError()));
            }
            let (ox, oy) = workspace_offset();
            let normal = offset(&wp.rcNormalPosition, ox, oy);
            let src_work = monitor_info(MonitorFromRect(&normal, MONITOR_DEFAULTTONEAREST))
                .map(|m| m.rcWork)
                .unwrap_or(mi.rcWork);
            let moved = map_rect(&normal, &src_work, &dst.work);
            wp.rcNormalPosition = offset(&moved, -ox, -oy);
            if iconic {
                // Continua minimizada; ao restaurar, abre (ou maximiza) no outro monitor.
                wp.showCmd = SW_SHOWMINNOACTIVE as u32;
                wp.flags &= WPF_RESTORETOMAXIMIZED;
                if SetWindowPlacement(hw, &wp) == 0 {
                    return Err(format!("SetWindowPlacement falhou (erro {})", GetLastError()));
                }
                return Ok(());
            }
            // Maximizada: restaura já no monitor de destino e maximiza de novo.
            wp.showCmd = SW_SHOWNORMAL as u32;
            wp.flags = 0;
            if SetWindowPlacement(hw, &wp) == 0 {
                return Err(format!("SetWindowPlacement falhou (erro {})", GetLastError()));
            }
            ShowWindow(hw, SW_MAXIMIZE);
        } else {
            // Normal/encaixada: calcula com o retângulo visível e compensa as bordas invisíveis.
            let mut wr: RECT = zeroed();
            GetWindowRect(hw, &mut wr);
            let fr = frame_rect(hw);
            let (bl, bt) = (fr.left - wr.left, fr.top - wr.top);
            let (br, bb) = (wr.right - fr.right, wr.bottom - fr.bottom);
            let n = map_rect(&fr, &mi.rcWork, &dst.work);
            let ok = SetWindowPos(
                hw,
                null_mut(),
                n.left - bl,
                n.top - bt,
                w(&n) + bl + br,
                h(&n) + bt + bb,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
            );
            if ok == 0 {
                return Err(format!("SetWindowPos falhou (erro {})", GetLastError()));
            }
        }
        // Como no Win+Shift+Seta, a janela fica em foco depois de mover.
        SetForegroundWindow(hw);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(l: i32, t: i32, rr: i32, b: i32) -> RECT {
        RECT { left: l, top: t, right: rr, bottom: b }
    }
    fn m(rect: RECT) -> Monitor {
        Monitor { rect, work: RECT { bottom: rect.bottom - 40, ..rect } }
    }

    #[test]
    fn dois_monitores_lado_a_lado() {
        let a = m(r(0, 0, 1920, 1080));
        let b = m(r(1920, 0, 3840, 1080));
        let mons = [a, b];
        assert!(neighbor(&mons, &a.rect, Dir::Left).is_none());
        assert_eq!(neighbor(&mons, &a.rect, Dir::Right).unwrap().rect.left, 1920);
        assert_eq!(neighbor(&mons, &b.rect, Dir::Left).unwrap().rect.left, 0);
        assert!(neighbor(&mons, &b.rect, Dir::Right).is_none());
    }

    #[test]
    fn monitor_a_esquerda_do_principal_e_tres_telas() {
        let l = m(r(-2560, -200, 0, 1240));
        let c = m(r(0, 0, 1920, 1080));
        let rt = m(r(1920, 100, 3200, 1124));
        let mons = [c, rt, l];
        assert_eq!(neighbor(&mons, &c.rect, Dir::Left).unwrap().rect.left, -2560);
        assert_eq!(neighbor(&mons, &c.rect, Dir::Right).unwrap().rect.left, 1920);
        assert_eq!(neighbor(&mons, &rt.rect, Dir::Left).unwrap().rect.left, 0);
        assert_eq!(neighbor(&mons, &l.rect, Dir::Right).unwrap().rect.left, 0);
    }

    #[test]
    fn monitores_empilhados_nao_contam() {
        let a = m(r(0, 0, 1920, 1080));
        let b = m(r(200, -1080, 2120, 0));
        let mons = [a, b];
        assert!(neighbor(&mons, &a.rect, Dir::Left).is_none());
        assert!(neighbor(&mons, &a.rect, Dir::Right).is_none());
    }

    #[test]
    fn posicao_relativa_preservada() {
        let src = r(0, 0, 1920, 1040);
        let dst = r(1920, 0, 4480, 1400);
        // Encostada na esquerda e no topo continua encostada.
        let n = map_rect(&r(0, 0, 960, 1040), &src, &dst);
        assert_eq!((n.left, n.top, n.right - n.left, n.bottom - n.top), (1920, 0, 960, 1040));
        // Centralizada continua centralizada.
        let n = map_rect(&r(460, 220, 1460, 820), &src, &dst);
        assert_eq!(n.left + (n.right - n.left) / 2, 1920 + 2560 / 2);
        // Maior que o destino: reduz para caber.
        let n = map_rect(&r(0, 0, 1920, 1040), &r(0, 0, 1920, 1040), &r(-1280, 0, 0, 984));
        assert_eq!((n.left, n.top, n.right, n.bottom), (-1280, 0, 0, 984));
    }

    #[test]
    fn telas_empilhadas() {
        let m = |l, t, rr, b| Monitor { rect: r(l, t, rr, b), work: r(l, t, rr, b) };
        let ms = [m(0, 0, 1920, 1080), m(0, -1080, 1920, 0)];
        assert!(neighbor(&ms, &ms[0].rect, Dir::Left).is_none());
        assert!(neighbor(&ms, &ms[0].rect, Dir::Right).is_none());
        assert_eq!(neighbor(&ms, &ms[0].rect, Dir::Up).unwrap().rect.top, -1080);
        assert_eq!(neighbor(&ms, &ms[1].rect, Dir::Down).unwrap().rect.top, 0);
    }
}
