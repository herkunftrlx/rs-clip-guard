#![windows_subsystem = "windows"]

mod clipboard;
mod tray;

use std::cell::RefCell;
use std::process;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use rs_clip_guard::classify::{SecretKind, classify};
use rs_clip_guard::cli::{Command, parse_args};
use rs_clip_guard::history::{History, preview};
use rs_clip_guard::normalize::normalize_plain;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, RemoveClipboardFormatListener,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
    MOD_SHIFT, RegisterHotKey, SendInput, UnregisterHotKey, VIRTUAL_KEY, VK_CONTROL, VK_LCONTROL,
    VK_LMENU, VK_LSHIFT, VK_MENU, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetMessageW,
    GetWindowLongPtrW, KillTimer, MSG, PostQuitMessage, RegisterClassW, RegisterWindowMessageW,
    SetTimer, SetWindowLongPtrW, TranslateMessage, WM_CLIPBOARDUPDATE, WM_CLOSE, WM_DESTROY,
    WM_ENDSESSION, WM_HOTKEY, WM_RBUTTONUP, WM_TIMER, WNDCLASSW, WS_POPUP,
};
use windows::core::w;
use zeroize::Zeroizing;

const HOTKEY_HISTORY: i32 = 1;
const HOTKEY_PLAIN_PASTE: i32 = 2;
const TIMER_EXPIRE: usize = 1;
const VK_V: VIRTUAL_KEY = VIRTUAL_KEY(0x56);

static TASKBAR_CREATED_MSG: AtomicU32 = AtomicU32::new(0);

struct AppState {
    hwnd: HWND,
    expire_secs: u64,
    paused: bool,
    history: History,
    extra_expiries: Vec<(u32, Instant)>,
    last_self_seq: Option<u32>,
    timer_active: bool,
    tray: Option<tray::TrayIcon>,
}

impl AppState {
    fn tooltip(&self) -> String {
        if self.paused {
            String::from("clip-guard — Duraklatıldı")
        } else if self.has_armed_secrets() {
            format!(
                "clip-guard — Sır temizleme aktif ({}s)",
                self.expire_secs
            )
        } else {
            format!("clip-guard — Koruma aktif ({}s)", self.expire_secs)
        }
    }

    fn icon_state(&self) -> tray::IconState {
        if self.paused {
            tray::IconState::Paused
        } else if self.has_armed_secrets() {
            tray::IconState::Armed
        } else {
            tray::IconState::Guarding
        }
    }

    fn has_armed_secrets(&self) -> bool {
        self.history.has_secrets() || !self.extra_expiries.is_empty()
    }

    fn sync_tray(&mut self) {
        let state = self.icon_state();
        let tip = self.tooltip();
        if let Some(tray) = self.tray.as_mut() {
            tray.update(state, &tip);
        }
    }

    fn sync_timer(&mut self) {
        let now = Instant::now();
        let min_hist = self.history.next_expiry(now);
        let min_extra = self
            .extra_expiries
            .iter()
            .map(|(_, exp)| exp.saturating_duration_since(now))
            .min();
        let next = match (min_hist, min_extra) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };

        // SAFETY: `self.hwnd` is owned by the current UI thread.
        unsafe {
            match next {
                Some(dur) => {
                    let ms = dur.as_millis().clamp(50, 1000) as u32;
                    let _ = SetTimer(Some(self.hwnd), TIMER_EXPIRE, ms, None);
                    self.timer_active = true;
                }
                None if self.timer_active => {
                    let _ = KillTimer(Some(self.hwnd), TIMER_EXPIRE);
                    self.timer_active = false;
                }
                None => {}
            }
        }
    }

    fn snapshot_menu_items(&self) -> Vec<(u64, String)> {
        let now = Instant::now();
        self.history
            .recent(10)
            .into_iter()
            .map(|entry| (entry.id, preview(entry, now)))
            .collect()
    }

    fn on_clipboard_update(&mut self) {
        if self.paused {
            return;
        }
        let seq = clipboard::sequence_number();
        if self.last_self_seq == Some(seq) {
            self.last_self_seq = None;
            return;
        }

        let excluded = clipboard::has_exclude_monitor_format();
        let text = clipboard::read_unicode_text(self.hwnd);
        let now = Instant::now();
        let expiry = now + Duration::from_secs(self.expire_secs);

        match text {
            Some(content) if !content.is_empty() => {
                let kind = if excluded {
                    Some(SecretKind::PasswordManager)
                } else {
                    classify(&content)
                };
                let secret = kind.map(|k| (k, expiry));
                let clip_seq = secret.map(|_| seq);
                self.history.push(content, secret, clip_seq);
            }
            _ if excluded => {
                self.extra_expiries.push((seq, expiry));
            }
            _ => {}
        }

        self.sync_timer();
        self.sync_tray();
    }

    fn take_due_seqs(&mut self) -> Vec<u32> {
        let now = Instant::now();
        let mut due_seqs = self.history.expire(now);

        let mut kept_extra = Vec::with_capacity(self.extra_expiries.len());
        for (seq, expiry) in self.extra_expiries.drain(..) {
            if expiry <= now {
                due_seqs.push(seq);
            } else {
                kept_extra.push((seq, expiry));
            }
        }
        self.extra_expiries = kept_extra;
        due_seqs
    }

    fn record_plain_paste(&mut self, prev_seq: u32, new_seq: u32) {
        self.last_self_seq = Some(new_seq);
        self.history.update_clip_seq(prev_seq, new_seq);
        for (seq, _) in &mut self.extra_expiries {
            if *seq == prev_seq {
                *seq = new_seq;
            }
        }
    }

    fn shutdown(&mut self) {
        self.history.clear();
        self.extra_expiries.clear();
        // SAFETY: Releases clipboard listener, hotkeys, timer, and tray icon on the owning thread.
        unsafe {
            let _ = RemoveClipboardFormatListener(self.hwnd);
            let _ = UnregisterHotKey(Some(self.hwnd), HOTKEY_HISTORY);
            let _ = UnregisterHotKey(Some(self.hwnd), HOTKEY_PLAIN_PASTE);
            if self.timer_active {
                let _ = KillTimer(Some(self.hwnd), TIMER_EXPIRE);
                self.timer_active = false;
            }
        }
        if let Some(tray) = self.tray.as_ref() {
            let _ = tray.remove();
        }
    }
}

fn key_input(vk: VIRTUAL_KEY, key_up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if key_up {
                    KEYEVENTF_KEYUP
                } else {
                    Default::default()
                },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn send_ctrl_v_clean() {
    let inputs = [
        // Release held hotkey modifiers so the synthesized chord arrives as plain Ctrl+V.
        key_input(VK_LSHIFT, true),
        key_input(VK_RSHIFT, true),
        key_input(VK_SHIFT, true),
        key_input(VK_LMENU, true),
        key_input(VK_RMENU, true),
        key_input(VK_MENU, true),
        key_input(VK_LCONTROL, true),
        key_input(VK_RCONTROL, true),
        key_input(VK_CONTROL, true),
        key_input(VK_CONTROL, false),
        key_input(VK_V, false),
        key_input(VK_V, true),
        key_input(VK_CONTROL, true),
    ];
    // SAFETY: Valid contiguous slice of `INPUT` keyboard events.
    unsafe {
        let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

fn copy_from_history_by_id(cell: &RefCell<AppState>, hwnd: HWND, id: u64) {
    let payload = {
        let Ok(st) = cell.try_borrow() else {
            return;
        };
        st.history
            .get_by_id(id)
            .map(|entry| (entry.secret.is_some(), entry.text.clone()))
    };
    let Some((is_secret, text)) = payload else {
        return;
    };
    if let Ok(seq) = clipboard::write_unicode_text(hwnd, &text)
        && let Ok(mut st) = cell.try_borrow_mut()
    {
        st.last_self_seq = Some(seq);
        if is_secret {
            let expiry = Instant::now() + Duration::from_secs(st.expire_secs);
            st.history.refresh_secret_by_id(id, expiry, seq);
            st.sync_timer();
            st.sync_tray();
        }
    }
}

fn plain_paste(cell: &RefCell<AppState>, hwnd: HWND) {
    let prev_seq = clipboard::sequence_number();
    let Some(text) = clipboard::read_unicode_text(hwnd) else {
        return;
    };
    let normalized = Zeroizing::new(normalize_plain(&text));
    if let Ok(new_seq) = clipboard::write_unicode_text(hwnd, &normalized) {
        if let Ok(mut st) = cell.try_borrow_mut() {
            st.record_plain_paste(prev_seq, new_seq);
        }
        send_ctrl_v_clean();
    }
}

fn handle_menu_command(cell: &RefCell<AppState>, hwnd: HWND, cmd: u32, items: &[(u64, String)]) {
    if cmd == tray::CMD_QUIT {
        // SAFETY: Requests window destruction on the owning UI thread.
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    } else if cmd == tray::CMD_TOGGLE_PAUSE {
        if let Ok(mut st) = cell.try_borrow_mut() {
            st.paused = !st.paused;
            st.sync_tray();
        }
    } else if cmd >= tray::CMD_HISTORY_BASE {
        let idx = (cmd - tray::CMD_HISTORY_BASE) as usize;
        if let Some((entry_id, _)) = items.get(idx) {
            copy_from_history_by_id(cell, hwnd, *entry_id);
        }
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: `GWLP_USERDATA` points to a leaked `Box<RefCell<AppState>>` freed after the message loop exits.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<AppState> };
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let cell = unsafe { &*ptr };

    // Read registered message ID atomically so re-entrant clipboard messages never borrow `RefCell`.
    let taskbar_msg = TASKBAR_CREATED_MSG.load(Ordering::Relaxed);
    if taskbar_msg != 0 && msg == taskbar_msg {
        if let Ok(st) = cell.try_borrow() {
            let tip = st.tooltip();
            if let Some(tray) = st.tray.as_ref() {
                tray.re_add(&tip);
            }
        }
        return LRESULT(0);
    }

    match msg {
        WM_CLIPBOARDUPDATE => {
            if let Ok(mut st) = cell.try_borrow_mut() {
                st.on_clipboard_update();
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_EXPIRE => {
            // Release RefCell borrow before `EmptyClipboard()` can re-enter `wnd_proc` synchronously.
            let due_seqs = if let Ok(mut st) = cell.try_borrow_mut() {
                st.take_due_seqs()
            } else {
                return LRESULT(0);
            };
            for seq in due_seqs {
                let _ = clipboard::clear_if_sequence_matches(hwnd, seq);
            }
            if let Ok(mut st) = cell.try_borrow_mut() {
                st.sync_timer();
                st.sync_tray();
            }
            LRESULT(0)
        }
        WM_HOTKEY => {
            let id = wparam.0 as i32;
            if id == HOTKEY_HISTORY {
                // Release borrow before `TrackPopupMenu` runs its nested message loop.
                let items = match cell.try_borrow() {
                    Ok(st) => st.snapshot_menu_items(),
                    Err(_) => return LRESULT(0),
                };
                let previews: Vec<String> = items.iter().map(|(_, label)| label.clone()).collect();
                let cmd = tray::show_history_popup(hwnd, &previews);
                if cmd != 0 {
                    handle_menu_command(cell, hwnd, cmd, &items);
                }
            } else if id == HOTKEY_PLAIN_PASTE {
                plain_paste(cell, hwnd);
            }
            LRESULT(0)
        }
        tray::WM_TRAYICON => {
            let event = (lparam.0 & 0xFFFF) as u32;
            if event == WM_RBUTTONUP {
                let (paused, items) = match cell.try_borrow() {
                    Ok(st) => (st.paused, st.snapshot_menu_items()),
                    Err(_) => return LRESULT(0),
                };
                let previews: Vec<String> = items.iter().map(|(_, label)| label.clone()).collect();
                let cmd = tray::show_tray_menu(hwnd, paused, &previews);
                if cmd != 0 {
                    handle_menu_command(cell, hwnd, cmd, &items);
                }
            }
            LRESULT(0)
        }
        WM_CLOSE | WM_ENDSESSION => {
            if let Ok(mut st) = cell.try_borrow_mut() {
                st.shutdown();
            }
            if msg == WM_CLOSE {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            if let Ok(mut st) = cell.try_borrow_mut() {
                st.shutdown();
            }
            unsafe {
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn run(expire_secs: u64) -> Result<(), String> {
    // SAFETY: Configures per-monitor DPI awareness and registers/creates a hidden top-level window.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

        let hinstance = GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW failed: {e}"))?;
        let class_name = w!("RsClipGuardHiddenWindow");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance.into(),
            lpszClassName: class_name,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            Default::default(),
            class_name,
            w!("clip-guard"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinstance.into()),
            None,
        )
        .map_err(|e| format!("CreateWindowExW failed: {e}"))?;

        let taskbar_created_msg = RegisterWindowMessageW(w!("TaskbarCreated"));
        TASKBAR_CREATED_MSG.store(taskbar_created_msg, Ordering::Relaxed);
        let mut app = AppState {
            hwnd,
            expire_secs,
            paused: false,
            history: History::default(),
            extra_expiries: Vec::new(),
            last_self_seq: None,
            timer_active: false,
            tray: None,
        };
        let tip = app.tooltip();
        app.tray = tray::TrayIcon::add(hwnd, &tip, app.icon_state()).ok();

        let state_box = Box::new(RefCell::new(app));
        let state_ptr = Box::into_raw(state_box);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);

        if let Err(e) = AddClipboardFormatListener(hwnd) {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            let mut dropped = Box::from_raw(state_ptr);
            dropped.get_mut().shutdown();
            let _ = DestroyWindow(hwnd);
            return Err(format!("AddClipboardFormatListener failed: {e}"));
        }

        let _ = RegisterHotKey(
            Some(hwnd),
            HOTKEY_HISTORY,
            MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
            u32::from(VK_V.0),
        );
        let _ = RegisterHotKey(
            Some(hwnd),
            HOTKEY_PLAIN_PASTE,
            MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT,
            u32::from(VK_V.0),
        );

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        // Clear pointer before dropping so late messages cannot dangle.
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        let mut dropped = Box::from_raw(state_ptr);
        dropped.get_mut().shutdown();
    }

    Ok(())
}

fn main() {
    let cmd = match parse_args(std::env::args()) {
        Ok(cmd) => cmd,
        Err(_) => process::exit(2),
    };

    match cmd {
        Command::Help => {}
        Command::Run { expire_secs } => {
            if run(expire_secs).is_err() {
                process::exit(1);
            }
        }
    }
}
