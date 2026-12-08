//! Descobre qual janela é qual miniatura comparando imagens reduzidas (32×16 em tons de
//! cinza): a área da miniatura na tela × o conteúdo de cada janela (PrintWindow).
//! Só é usado quando o aplicativo tem várias janelas, pois a ordem das miniaturas não é
//! informada pelo Windows.
use std::mem::{size_of, zeroed};
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const W: i32 = 32;
const H: i32 = 16;
const PW_RENDERFULLCONTENT: PRINT_WINDOW_FLAGS = 2;

pub type Sig = Vec<u8>;

unsafe fn small_dib(dc: HDC) -> (HDC, HBITMAP, HGDIOBJ, *mut u32) {
    let mut bi: BITMAPINFO = zeroed();
    bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = W;
    bi.bmiHeader.biHeight = -H;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = BI_RGB;
    let mut bits = null_mut();
    let mem = CreateCompatibleDC(dc);
    let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    let old = SelectObject(mem, bmp);
    SetStretchBltMode(mem, HALFTONE);
    SetBrushOrgEx(mem, 0, 0, null_mut());
    (mem, bmp, old, bits as *mut u32)
}

unsafe fn to_sig(px: *const u32) -> Sig {
    if px.is_null() {
        return Vec::new();
    }
    let s = std::slice::from_raw_parts(px, (W * H) as usize);
    s.iter()
        .map(|p| {
            let (r, g, b) = ((p >> 16) & 255, (p >> 8) & 255, p & 255);
            ((r * 30 + g * 59 + b * 11) / 100) as u8
        })
        .collect()
}

/// Assinatura de um retângulo da tela.
pub fn screen(r: &RECT) -> Option<Sig> {
    unsafe {
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if w <= 0 || h <= 0 {
            return None;
        }
        let sdc = GetDC(null_mut());
        let (mem, bmp, old, px) = small_dib(sdc);
        let ok = StretchBlt(mem, 0, 0, W, H, sdc, r.left, r.top, w, h, SRCCOPY) != 0;
        let sig = ok.then(|| to_sig(px));
        SelectObject(mem, old);
        DeleteObject(bmp);
        DeleteDC(mem);
        ReleaseDC(null_mut(), sdc);
        sig
    }
}

/// Assinatura do conteúdo visível de uma janela (None se minimizada ou se falhar).
pub fn window(hwnd: HWND) -> Option<Sig> {
    unsafe {
        if IsIconic(hwnd) != 0 {
            return None;
        }
        let mut wr: RECT = zeroed();
        GetWindowRect(hwnd, &mut wr);
        let fr = crate::mover::frame_rect(hwnd);
        let (ww, wh) = (wr.right - wr.left, wr.bottom - wr.top);
        if ww <= 0 || wh <= 0 {
            return None;
        }
        let sdc = GetDC(null_mut());
        let full_dc = CreateCompatibleDC(sdc);
        let full = CreateCompatibleBitmap(sdc, ww, wh);
        let old_full = SelectObject(full_dc, full);
        let printed = PrintWindow(hwnd, full_dc, PW_RENDERFULLCONTENT) != 0;
        let (mem, bmp, old, px) = small_dib(sdc);
        let sig = if printed {
            let (x, y) = (fr.left - wr.left, fr.top - wr.top);
            let (w, h) = (fr.right - fr.left, fr.bottom - fr.top);
            (StretchBlt(mem, 0, 0, W, H, full_dc, x, y, w, h, SRCCOPY) != 0).then(|| to_sig(px))
        } else {
            None
        };
        SelectObject(mem, old);
        DeleteObject(bmp);
        DeleteDC(mem);
        SelectObject(full_dc, old_full);
        DeleteObject(full);
        DeleteDC(full_dc);
        ReleaseDC(null_mut(), sdc);
        sig
    }
}

/// Diferença média entre duas assinaturas (0 = iguais).
pub fn diff(a: &Sig, b: &Sig) -> u32 {
    if a.len() != b.len() || a.is_empty() {
        return 255;
    }
    let sum: u32 = a.iter().zip(b).map(|(x, y)| (*x as i32 - *y as i32).unsigned_abs()).sum();
    sum / a.len().max(1) as u32
}

/// Associa miniaturas a janelas. `cards[i]` = assinatura da i-ésima miniatura na tela,
/// `wins[j]` = assinatura da j-ésima janela. Devolve, para cada miniatura, o índice da
/// janela. Escolhe gulosamente os pares mais parecidos; sem imagem, por eliminação.
pub fn assign(cards: &[Option<Sig>], wins: &[Option<Sig>]) -> Vec<usize> {
    let n = cards.len();
    let mut pairs: Vec<(u32, usize, usize)> = Vec::new();
    for (i, c) in cards.iter().enumerate() {
        for (j, w) in wins.iter().enumerate() {
            let d = match (c, w) {
                (Some(c), Some(w)) => diff(c, w),
                _ => 255, // sem imagem: só por eliminação
            };
            pairs.push((d, i, j));
        }
    }
    pairs.sort();
    let mut card_of = vec![usize::MAX; n];
    let mut used = vec![false; wins.len()];
    for (_, i, j) in pairs {
        if card_of[i] == usize::MAX && !used[j] {
            card_of[i] = j;
            used[j] = true;
        }
    }
    // Se houver mais miniaturas que janelas, as que sobrarem ficam na ordem original.
    for (i, c) in card_of.iter_mut().enumerate() {
        if *c == usize::MAX {
            *c = i.min(wins.len().saturating_sub(1));
        }
    }
    card_of
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn associa_pelo_mais_parecido() {
        let a = vec![10u8; 512];
        let b = vec![200u8; 512];
        let c = vec![100u8; 512];
        let cards = vec![Some(b.clone()), None, Some(a.clone())];
        let wins = vec![Some(a), Some(b), Some(c)];
        assert_eq!(assign(&cards, &wins), vec![1, 2, 0]);
    }
}
