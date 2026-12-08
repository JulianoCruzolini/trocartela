//! Gera o ícone da bandeja em tempo de execução (quadrado azul com setas ⇆).
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, HICON, ICONINFO};

const S: i32 = 32;

fn inside_bg(x: f32, y: f32) -> bool {
    // Quadrado de 1..31 com cantos arredondados de raio 7.
    let (lo, hi, r) = (1.0, 31.0, 7.0);
    if !(lo..hi).contains(&x) || !(lo..hi).contains(&y) {
        return false;
    }
    let cx = x.clamp(lo + r, hi - r);
    let cy = y.clamp(lo + r, hi - r);
    (x - cx).powi(2) + (y - cy).powi(2) <= r * r
}

fn inside_arrows(x: f32, y: f32) -> bool {
    let dy = (y - 16.0).abs();
    let left = (5.0..=13.0).contains(&x) && dy <= x - 5.0;
    let right = (19.0..=27.0).contains(&x) && dy <= 27.0 - x;
    let bar = (12.0..=20.0).contains(&x) && dy <= 2.0;
    left || right || bar
}

pub fn create_app_icon() -> HICON {
    unsafe {
        let mut bi: BITMAPINFO = zeroed();
        bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = S;
        bi.bmiHeader.biHeight = -S; // de cima para baixo
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB;

        let mut bits = null_mut();
        let hdc = GetDC(null_mut());
        let color = CreateDIBSection(hdc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        ReleaseDC(null_mut(), hdc);
        if color.is_null() || bits.is_null() {
            return null_mut();
        }
        let px = std::slice::from_raw_parts_mut(bits as *mut u32, (S * S) as usize);

        // Supersampling 4x4 para bordas suaves.
        const N: i32 = 4;
        for y in 0..S {
            for x in 0..S {
                let (mut bg, mut fg) = (0u32, 0u32);
                for sy in 0..N {
                    for sx in 0..N {
                        let fx = x as f32 + (sx as f32 + 0.5) / N as f32;
                        let fy = y as f32 + (sy as f32 + 0.5) / N as f32;
                        if inside_bg(fx, fy) {
                            bg += 1;
                            if inside_arrows(fx, fy) {
                                fg += 1;
                            }
                        }
                    }
                }
                let a = bg * 255 / (N * N) as u32;
                let t = if bg > 0 { fg as f32 / bg as f32 } else { 0.0 };
                let mix = |c: f32| (c + (255.0 - c) * t) as u32;
                let (r, g, b) = (mix(0.0), mix(120.0), mix(215.0));
                px[(y * S + x) as usize] = (a << 24) | (r << 16) | (g << 8) | b;
            }
        }

        let mask = CreateBitmap(S, S, 1, 1, null());
        let ii = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
        let icon = CreateIconIndirect(&ii);
        DeleteObject(color);
        DeleteObject(mask);
        icon
    }
}
