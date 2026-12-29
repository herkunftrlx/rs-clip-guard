use std::cell::Cell;
use std::ptr::null_mut;

use rs_clip_guard::history::escape_menu_label;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject, GetDC, HGDIOBJ, ReleaseDC,
};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos,
    HICON, ICONINFO, MF_CHECKED, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, MF_UNCHECKED,
    PostMessageW, SetForegroundWindow, TPM_BOTTOMALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    TrackPopupMenu, WM_NULL,
};
use windows::core::{PCWSTR, w};

pub const WM_TRAYICON: u32 = 0x8000 + 2;

pub const CMD_TOGGLE_PAUSE: u32 = 1001;
pub const CMD_QUIT: u32 = 1099;
pub const CMD_HISTORY_BASE: u32 = 1200;

const TRAY_UID: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconState {
    Guarding,
    Armed,
    Paused,
}

fn encode_tooltip_128(text: &str) -> [u16; 128] {
    let mut out = [0u16; 128];
    let mut pos = 0usize;
    let mut tmp = [0u16; 2];
    for ch in text.chars() {
        let encoded = ch.encode_utf16(&mut tmp);
        if pos + encoded.len() > 127 {
            break;
        }
        out[pos..pos + encoded.len()].copy_from_slice(encoded);
        pos += encoded.len();
    }
    out[pos] = 0;
    out
}

fn rounded_rect_sdf(px: f32, py: f32, cx: f32, cy: f32, half_w: f32, half_h: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - (half_w - r);
    let qy = (py - cy).abs() - (half_h - r);
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let inside = qx.max(qy).min(0.0);
    outside + inside - r
}

fn create_app_icon(state: IconState) -> Result<HICON, String> {
    const SIZE: i32 = 32;
    let accent = match state {
        IconState::Guarding => [34u8, 211u8, 238u8], // cyan
        IconState::Armed => [245u8, 158u8, 11u8],    // amber
        IconState::Paused => [100u8, 116u8, 139u8],  // slate
    };

    // SAFETY: Creates a 32x32 DIB section and 1-bpp mask, converts to HICON, and frees both bitmaps.
    unsafe {
        let screen_dc = GetDC(None);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: SIZE,
                biHeight: -SIZE,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = null_mut();
        let color_bmp = CreateDIBSection(Some(screen_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            .map_err(|err| format!("CreateDIBSection(icon) failed: {err}"))?;
        let _ = ReleaseDC(None, screen_dc);
        if bits.is_null() {
            let _ = DeleteObject(HGDIOBJ(color_bmp.0));
            return Err(String::from("CreateDIBSection(icon) returned null"));
        }

        let pixels = std::slice::from_raw_parts_mut(bits.cast::<u8>(), (SIZE * SIZE * 4) as usize);
        for y in 0..SIZE {
            for x in 0..SIZE {
                let px = x as f32 + 0.5;
                let py = y as f32 + 0.5;
                let idx = ((y * SIZE + x) * 4) as usize;

                let sdf = rounded_rect_sdf(px, py, 16.0, 16.0, 14.5, 14.5, 7.5);
                let bg_cov = (0.7 - sdf).clamp(0.0, 1.0);
                if bg_cov <= 0.001 {
                    pixels[idx..idx + 4].copy_from_slice(&[0, 0, 0, 0]);
                    continue;
                }

                let mut r = 16.0f32;
                let mut g = 20.0f32;
                let mut b = 30.0f32;

                if sdf > -2.1 {
                    let ring = ((sdf + 2.1) / 1.5).clamp(0.0, 1.0);
                    r = r * (1.0 - ring) + f32::from(accent[0]) * ring;
                    g = g * (1.0 - ring) + f32::from(accent[1]) * ring;
                    b = b * (1.0 - ring) + f32::from(accent[2]) * ring;
                }

                // Stylized clipboard body + clip tab
                let body_sdf = rounded_rect_sdf(px, py, 16.0, 17.5, 6.8, 7.5, 2.0);
                let body_cov = (0.6 - body_sdf).clamp(0.0, 1.0);
                let clip_sdf = rounded_rect_sdf(px, py, 16.0, 9.8, 3.6, 1.8, 1.0);
                let clip_cov = (0.6 - clip_sdf).clamp(0.0, 1.0);

                if body_cov > 0.0 {
                    r = r * (1.0 - body_cov) + 34.0 * body_cov;
                    g = g * (1.0 - body_cov) + 42.0 * body_cov;
                    b = b * (1.0 - body_cov) + 58.0 * body_cov;
                }
                if clip_cov > 0.0 {
                    r = r * (1.0 - clip_cov) + f32::from(accent[0]) * clip_cov;
                    g = g * (1.0 - clip_cov) + f32::from(accent[1]) * clip_cov;
                    b = b * (1.0 - clip_cov) + f32::from(accent[2]) * clip_cov;
                }

                let a = (bg_cov * 255.0).round().clamp(0.0, 255.0) as u8;
                pixels[idx] = b.round().clamp(0.0, 255.0) as u8;
                pixels[idx + 1] = g.round().clamp(0.0, 255.0) as u8;
                pixels[idx + 2] = r.round().clamp(0.0, 255.0) as u8;
                pixels[idx + 3] = a;
            }
        }

        let mask_bmp = CreateBitmap(SIZE, SIZE, 1, 1, None);
        let icon_info = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask_bmp,
            hbmColor: color_bmp,
        };
        let icon_res = CreateIconIndirect(&icon_info);
        let _ = DeleteObject(HGDIOBJ(color_bmp.0));
        let _ = DeleteObject(HGDIOBJ(mask_bmp.0));
        icon_res.map_err(|err| format!("CreateIconIndirect failed: {err}"))
    }
}

pub struct TrayIcon {
    hwnd: HWND,
    hicon: HICON,
    state: IconState,
    removed: Cell<bool>,
}

impl TrayIcon {
    pub fn add(hwnd: HWND, tooltip: &str, state: IconState) -> Result<Self, String> {
        let hicon = create_app_icon(state)?;
        let tray = Self {
            hwnd,
            hicon,
            state,
            removed: Cell::new(false),
        };
        tray.add_to_shell(tooltip);
        Ok(tray)
    }

    pub fn update(&mut self, state: IconState, tooltip: &str) {
        if self.removed.get() || self.state == state {
            return;
        }
        let Ok(next_icon) = create_app_icon(state) else {
            return;
        };
        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_UID,
            uFlags: NIF_ICON | NIF_TIP,
            hIcon: next_icon,
            szTip: encode_tooltip_128(tooltip),
            ..Default::default()
        };
        let old = self.hicon;
        self.hicon = next_icon;
        self.state = state;
        // SAFETY: Valid `NOTIFYICONDATAW` and previously created `HICON`.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
            if !old.is_invalid() {
                let _ = DestroyIcon(old);
            }
        }
    }

    pub fn re_add(&self, tooltip: &str) {
        self.removed.set(false);
        self.add_to_shell(tooltip);
    }

    pub fn remove(&self) -> bool {
        if self.removed.replace(true) {
            return false;
        }
        if !self.hwnd.is_invalid() {
            let nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.hwnd,
                uID: TRAY_UID,
                ..Default::default()
            };
            // SAFETY: Removes the previously registered icon identified by `(hwnd, TRAY_UID)`.
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            }
        }
        true
    }

    fn add_to_shell(&self, tooltip: &str) {
        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_UID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAYICON,
            hIcon: self.hicon,
            szTip: encode_tooltip_128(tooltip),
            ..Default::default()
        };
        // SAFETY: Registers the tray icon using valid `hwnd` and `hicon`.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        let _ = self.remove();
        // SAFETY: Destroys the icon owned by this `TrayIcon`.
        unsafe {
            if !self.hicon.is_invalid() {
                let _ = DestroyIcon(self.hicon);
            }
        }
    }
}

fn to_wide_nul(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn show_history_popup(hwnd: HWND, previews: &[String]) -> u32 {
    // SAFETY: Builds a temporary popup menu, runs it with `TPM_RETURNCMD`, and destroys it.
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return 0;
        };
        if previews.is_empty() {
            let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, w!("(Geçmiş boş)"));
        } else {
            for (idx, label) in previews.iter().take(10).enumerate() {
                let escaped = escape_menu_label(label);
                let wide = to_wide_nul(&escaped);
                let _ = AppendMenuW(
                    menu,
                    MF_STRING,
                    (CMD_HISTORY_BASE + idx as u32) as usize,
                    PCWSTR(wide.as_ptr()),
                );
            }
        }

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
            pt.x,
            pt.y,
            None,
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, Default::default(), Default::default());
        let _ = DestroyMenu(menu);
        cmd.0 as u32
    }
}

pub fn show_tray_menu(hwnd: HWND, paused: bool, previews: &[String]) -> u32 {
    // SAFETY: Builds a temporary popup menu with a History submenu, runs it with `TPM_RETURNCMD`,
    // and destroys the parent menu (which also destroys attached submenus).
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return 0;
        };
        let Ok(sub) = CreatePopupMenu() else {
            let _ = DestroyMenu(menu);
            return 0;
        };

        if previews.is_empty() {
            let _ = AppendMenuW(sub, MF_STRING | MF_GRAYED, 0, w!("(Geçmiş boş)"));
        } else {
            for (idx, label) in previews.iter().take(10).enumerate() {
                let escaped = escape_menu_label(label);
                let wide = to_wide_nul(&escaped);
                let _ = AppendMenuW(
                    sub,
                    MF_STRING,
                    (CMD_HISTORY_BASE + idx as u32) as usize,
                    PCWSTR(wide.as_ptr()),
                );
            }
        }

        let _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, w!("Geçmiş"));
        let pause_flags = if paused {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING | MF_UNCHECKED
        };
        let pause_label = if paused {
            w!("Devam Et")
        } else {
            w!("Duraklat")
        };
        let _ = AppendMenuW(menu, pause_flags, CMD_TOGGLE_PAUSE as usize, pause_label);
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, CMD_QUIT as usize, w!("Çıkış"));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
            pt.x,
            pt.y,
            None,
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, Default::default(), Default::default());
        let _ = DestroyMenu(menu);
        cmd.0 as u32
    }
}
