use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use crate::display::{self, DisplayMode, DisplaySnapshot};
use crate::sound;
use crate::win32::{
    self, rgb, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DT_CENTER,
    DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, FF_SWISS, FW_BOLD, FW_SEMIBOLD, HWND, HWND_TOPMOST,
    LPARAM, LRESULT, LWA_ALPHA, MSG, NULL_BRUSH, OUT_TT_PRECIS, PAINTSTRUCT, PS_SOLID, RECT,
    SM_CXSCREEN, SM_CYSCREEN, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_SHOWNOACTIVATE, TRANSPARENT_BK,
    UINT, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON, VK_XBUTTON1, VK_XBUTTON2, WM_CLOSE, WM_DESTROY,
    WM_DISPLAYCHANGE, WM_ERASEBKGND, WM_PAINT, WM_TIMER, WNDCLASSEXW, WPARAM, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP, WS_VISIBLE,
};

const CLASS_NAME: &str = "DisplayToggleOverlayClass";
const TIMER_POLL_ID: usize = 1;
const TIMER_RECENTER_ID: usize = 2;
const TIMER_VERIFY_ID: usize = 3;

const VERIFY_INTERVAL_MS: u32 = 300;
/// Consecutive matching polls required before declaring success (topology can flap).
const STABLE_POLLS: u32 = 2;
/// Re-issue DisplaySwitch at these elapsed times if the target is not yet active
/// (monitor asleep / slow handshake / reset can swallow the first request).
const RETRY_AT_MS: [u128; 2] = [3_000, 6_500];
const GIVE_UP_MS: u128 = 10_000;

const FADE_DURATION_MS: u64 = 220;
const TICK_MS: u32 = 25;
const MAX_ALPHA: u8 = 238;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Switching,
    Succeeded,
    Failed,
}

struct State {
    target: DisplayMode,
    phase: Phase,
    snapshot: DisplaySnapshot,
    started: Instant,
    retries: usize,
    match_streak: u32,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static MOUSE_ARMED: AtomicBool = AtomicBool::new(false);
static FADE_START: OnceLock<Instant> = OnceLock::new();

fn any_mouse_button_down() -> bool {
    const BUTTONS: [i32; 5] = [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2];
    BUTTONS
        .iter()
        .any(|&vk| (unsafe { win32::GetAsyncKeyState(vk) } as u16 & 0x8000) != 0)
}

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    guard.as_mut().map(f)
}

fn accent_for(mode: DisplayMode) -> u32 {
    match mode {
        DisplayMode::PcScreen => rgb(52, 211, 153),
        DisplayMode::SecondScreen => rgb(56, 189, 248),
        DisplayMode::Extend => rgb(167, 139, 250),
        DisplayMode::Duplicate => rgb(251, 146, 60),
    }
}

const FAIL_COLOR: u32 = rgb(248, 113, 113);
const PENDING_COLOR: u32 = rgb(250, 204, 21);

/// Polls the real topology and advances the state machine. Returns true if the
/// overlay needs repainting.
fn verify_tick(hwnd: HWND) -> bool {
    let snapshot = display::query_snapshot();
    let outcome = with_state(|st| {
        if st.phase != Phase::Switching {
            return None;
        }
        if let Some(snap) = snapshot {
            st.snapshot = snap;
        }
        let elapsed = st.started.elapsed().as_millis();

        if st.snapshot.mode() == Some(st.target) {
            st.match_streak += 1;
            if st.match_streak >= STABLE_POLLS {
                st.phase = Phase::Succeeded;
                return Some(Phase::Succeeded);
            }
        } else {
            st.match_streak = 0;
            if elapsed >= GIVE_UP_MS {
                st.phase = Phase::Failed;
                return Some(Phase::Failed);
            }
            if st.retries < RETRY_AT_MS.len() && elapsed >= RETRY_AT_MS[st.retries] {
                st.retries += 1;
                display::request_switch(st.target);
            }
        }
        Some(Phase::Switching)
    })
    .flatten();

    match outcome {
        Some(Phase::Succeeded) => {
            let target = with_state(|st| st.target).unwrap();
            display::record_confirmed_mode(target);
            sound::play_chime_async(target);
            unsafe { win32::KillTimer(hwnd, TIMER_VERIFY_ID) };
            true
        }
        Some(Phase::Failed) => {
            // Remember what is really active so the next toggle starts from the truth.
            if let Some(actual) = with_state(|st| st.snapshot.mode()).flatten() {
                display::record_confirmed_mode(actual);
            }
            sound::play_failure_async();
            unsafe { win32::KillTimer(hwnd, TIMER_VERIFY_ID) };
            true
        }
        Some(Phase::Switching) => true,
        None => false,
    }
}

fn calc_window_rect() -> (i32, i32, i32, i32) {
    let screen_w = unsafe { win32::GetSystemMetrics(SM_CXSCREEN) }.max(640);
    let screen_h = unsafe { win32::GetSystemMetrics(SM_CYSCREEN) }.max(480);

    let win_w = ((screen_w as f32 * 0.38) as i32).clamp(520, 760);
    let win_h = ((win_w as f32 * 0.36) as i32).clamp(200, 270);

    let x = (screen_w - win_w) / 2;
    let y = (screen_h - win_h) / 2;
    (x, y, win_w, win_h)
}

unsafe fn apply_rounded_region(hwnd: HWND, width: i32, height: i32) {
    let radius = 32;
    let rgn = unsafe { win32::CreateRoundRectRgn(0, 0, width + 1, height + 1, radius, radius) };
    if !rgn.is_null() {
        // Windows owns the region after SetWindowRgn succeeds.
        unsafe { win32::SetWindowRgn(hwnd, rgn, 1) };
    }
}

unsafe fn recenter_window(hwnd: HWND) {
    let (x, y, w, h) = calc_window_rect();
    unsafe {
        win32::SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        apply_rounded_region(hwnd, w, h);
        win32::InvalidateRect(hwnd, std::ptr::null(), 0);
    }
}

unsafe fn paint_overlay(hwnd: HWND) {
    let mut ps = std::mem::MaybeUninit::<PAINTSTRUCT>::zeroed();
    let hdc = unsafe { win32::BeginPaint(hwnd, ps.as_mut_ptr()) };
    if hdc.is_null() {
        return;
    }

    let mut rc = RECT::default();
    unsafe { win32::GetClientRect(hwnd, &mut rc) };
    let w = rc.right - rc.left;
    let h = rc.bottom - rc.top;

    let Some((accent_color, label_text, title_text, detail_text)) = with_state(|st| {
        let dots = ".".repeat(1 + (st.started.elapsed().as_millis() / 400 % 3) as usize);
        match st.phase {
            Phase::Switching => (
                PENDING_COLOR,
                format!("SWITCHING TO {}{}", st.target.title().to_uppercase(), dots),
                format!("Now: {}", st.snapshot.summary()),
                st.snapshot.names(),
            ),
            Phase::Succeeded => (
                accent_for(st.target),
                "\u{2714}  SWITCHED".to_string(),
                st.snapshot.summary().to_string(),
                st.snapshot.names(),
            ),
            Phase::Failed => (
                FAIL_COLOR,
                format!("\u{2716}  FAILED TO SWITCH TO {}", st.target.title().to_uppercase()),
                format!("Still: {}", st.snapshot.summary()),
                st.snapshot.names(),
            ),
        }
    }) else {
        unsafe { win32::EndPaint(hwnd, ps.as_ptr()) };
        return;
    };

    // Background fill
    let bg_brush = unsafe { win32::CreateSolidBrush(rgb(20, 22, 30)) };
    unsafe {
        win32::FillRect(hdc, &rc, bg_brush);
        win32::DeleteObject(bg_brush);
    }

    // Subtle rounded border
    let border_pen = unsafe { win32::CreatePen(PS_SOLID, 2, rgb(58, 65, 84)) };
    let null_brush = unsafe { win32::GetStockObject(NULL_BRUSH) };
    unsafe {
        let old_pen = win32::SelectObject(hdc, border_pen);
        let old_brush = win32::SelectObject(hdc, null_brush);
        win32::RoundRect(hdc, 1, 1, w - 1, h - 1, 30, 30);
        win32::SelectObject(hdc, old_pen);
        win32::SelectObject(hdc, old_brush);
        win32::DeleteObject(border_pen);
    }

    // Top accent bar
    let accent_h = 8;
    let accent_rc = RECT {
        left: 0,
        top: 0,
        right: w,
        bottom: accent_h,
    };
    let accent_brush = unsafe { win32::CreateSolidBrush(accent_color) };
    unsafe {
        win32::FillRect(hdc, &accent_rc, accent_brush);
        win32::DeleteObject(accent_brush);
    }

    unsafe { win32::SetBkMode(hdc, TRANSPARENT_BK) };

    let font_face = win32::wide("Segoe UI");

    // Small muted label
    let label_font_h = -(h / 8).clamp(16, 22);
    let label_font = unsafe {
        win32::CreateFontW(
            label_font_h,
            0,
            0,
            0,
            FW_SEMIBOLD,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_TT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            DEFAULT_PITCH | FF_SWISS,
            font_face.as_ptr(),
        )
    };
    let mut label_rc = RECT {
        left: 24,
        top: (h as f32 * 0.10) as i32,
        right: w - 24,
        bottom: (h as f32 * 0.28) as i32,
    };
    let label_w = win32::wide(&label_text);
    unsafe {
        let old_font = win32::SelectObject(hdc, label_font);
        win32::SetTextColor(hdc, accent_color);
        win32::DrawTextW(
            hdc,
            label_w.as_ptr(),
            -1,
            &mut label_rc,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        win32::SelectObject(hdc, old_font);
        win32::DeleteObject(label_font);
    }

    // Large bold display mode title
    let title_font_h = -(h as f32 * 0.26) as i32;
    let title_font = unsafe {
        win32::CreateFontW(
            title_font_h,
            0,
            0,
            0,
            FW_BOLD,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_TT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            DEFAULT_PITCH | FF_SWISS,
            font_face.as_ptr(),
        )
    };
    let mut title_rc = RECT {
        left: 24,
        top: (h as f32 * 0.28) as i32,
        right: w - 24,
        bottom: (h as f32 * 0.66) as i32,
    };
    let title_w = win32::wide(&title_text);
    unsafe {
        let old_font = win32::SelectObject(hdc, title_font);
        win32::SetTextColor(hdc, rgb(248, 250, 252));
        win32::DrawTextW(
            hdc,
            title_w.as_ptr(),
            -1,
            &mut title_rc,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        win32::SelectObject(hdc, old_font);
        win32::DeleteObject(title_font);
    }

    // Actual connected monitor names
    let detail_font = unsafe {
        win32::CreateFontW(
            -(h / 10).clamp(15, 22),
            0,
            0,
            0,
            FW_SEMIBOLD,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_TT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            DEFAULT_PITCH | FF_SWISS,
            font_face.as_ptr(),
        )
    };
    let mut detail_rc = RECT {
        left: 24,
        top: (h as f32 * 0.68) as i32,
        right: w - 24,
        bottom: (h as f32 * 0.88) as i32,
    };
    let detail_w = win32::wide(&detail_text);
    unsafe {
        let old_font = win32::SelectObject(hdc, detail_font);
        win32::SetTextColor(hdc, rgb(148, 163, 184));
        win32::DrawTextW(
            hdc,
            detail_w.as_ptr(),
            -1,
            &mut detail_rc,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
        );
        win32::SelectObject(hdc, old_font);
        win32::DeleteObject(detail_font);
        win32::EndPaint(hwnd, ps.as_ptr());
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: UINT,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            unsafe { paint_overlay(hwnd) };
            0
        }
        WM_DISPLAYCHANGE => {
            unsafe { recenter_window(hwnd) };
            0
        }
        WM_TIMER => {
            if wparam == TIMER_RECENTER_ID {
                unsafe {
                    win32::KillTimer(hwnd, TIMER_RECENTER_ID);
                    recenter_window(hwnd);
                }
                return 0;
            }
            if wparam == TIMER_VERIFY_ID {
                if verify_tick(hwnd) {
                    unsafe { win32::InvalidateRect(hwnd, std::ptr::null(), 0) };
                }
                return 0;
            }
            if wparam == TIMER_POLL_ID {
                if let Some(fade_start) = FADE_START.get() {
                    let elapsed = fade_start.elapsed().as_millis() as u64;
                    if elapsed >= FADE_DURATION_MS {
                        unsafe {
                            win32::KillTimer(hwnd, TIMER_POLL_ID);
                            win32::DestroyWindow(hwnd);
                        }
                    } else {
                        let remaining = 1.0 - (elapsed as f32 / FADE_DURATION_MS as f32).clamp(0.0, 1.0);
                        let alpha = (MAX_ALPHA as f32 * remaining).round() as u8;
                        unsafe { win32::SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA) };
                    }
                    return 0;
                }

                let down = any_mouse_button_down();
                if !MOUSE_ARMED.load(Ordering::Relaxed) {
                    // Wait until any button held at launch is released first.
                    if !down {
                        MOUSE_ARMED.store(true, Ordering::Relaxed);
                    }
                } else if down {
                    let _ = FADE_START.set(Instant::now());
                }
                return 0;
            }
            0
        }
        WM_CLOSE => {
            unsafe { win32::DestroyWindow(hwnd) };
            0
        }
        WM_DESTROY => {
            unsafe { win32::PostQuitMessage(0) };
            0
        }
        _ => unsafe { win32::DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// How the overlay should start.
pub enum Start {
    /// A switch to `DisplayMode` was requested; verify it. `launched` is false if
    /// DisplaySwitch.exe could not even be started.
    Verify(DisplayMode, bool),
    /// Just show the current state (no switching).
    Preview(DisplayMode),
}

/// Shows a large centered overlay that tracks the real display state until any
/// mouse button press is detected, then fades out quickly and exits.
pub fn show_overlay(start: Start) {
    let snapshot = display::query_snapshot().unwrap_or_default();
    let (mode, phase) = match start {
        Start::Verify(target, true) => (target, Phase::Switching),
        Start::Verify(target, false) => (target, Phase::Failed),
        Start::Preview(mode) => (mode, Phase::Succeeded),
    };
    match phase {
        Phase::Succeeded => sound::play_chime_async(mode),
        Phase::Failed => sound::play_failure_async(),
        Phase::Switching => {}
    }
    *STATE.lock().unwrap_or_else(|e| e.into_inner()) = Some(State {
        target: mode,
        phase,
        snapshot,
        started: Instant::now(),
        retries: 0,
        match_streak: 0,
    });
    MOUSE_ARMED.store(!any_mouse_button_down(), Ordering::Relaxed);

    let class_name_w = win32::wide(CLASS_NAME);
    let window_title_w = win32::wide(mode.title());

    unsafe {
        // Close any existing overlay from a rapid previous toggle.
        let existing = win32::FindWindowW(class_name_w.as_ptr(), std::ptr::null());
        if !existing.is_null() {
            win32::PostMessageW(existing, WM_CLOSE, 0, 0);
        }

        let hinstance = win32::GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as UINT,
            style: 0,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class_name_w.as_ptr(),
            hIconSm: std::ptr::null_mut(),
        };
        win32::RegisterClassExW(&wc);

        let (x, y, w, h) = calc_window_rect();
        let ex_style =
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
        let style = WS_POPUP | WS_VISIBLE;

        let hwnd = win32::CreateWindowExW(
            ex_style,
            class_name_w.as_ptr(),
            window_title_w.as_ptr(),
            style,
            x,
            y,
            w,
            h,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinstance,
            std::ptr::null_mut(),
        );
        if hwnd.is_null() {
            return;
        }

        apply_rounded_region(hwnd, w, h);
        win32::SetLayeredWindowAttributes(hwnd, 0, MAX_ALPHA, LWA_ALPHA);
        win32::ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        win32::UpdateWindow(hwnd);

        win32::SetTimer(hwnd, TIMER_POLL_ID, TICK_MS, std::ptr::null());
        if phase == Phase::Switching {
            win32::SetTimer(hwnd, TIMER_VERIFY_ID, VERIFY_INTERVAL_MS, std::ptr::null());
        }
        // Re-center once after ~1.5s in case DisplaySwitch finishes switching after launch.
        win32::SetTimer(hwnd, TIMER_RECENTER_ID, 1_500, std::ptr::null());

        let mut msg = std::mem::MaybeUninit::<MSG>::zeroed();
        while win32::GetMessageW(msg.as_mut_ptr(), std::ptr::null_mut(), 0, 0) > 0 {
            let msg_ref = msg.assume_init_ref();
            win32::TranslateMessage(msg_ref);
            win32::DispatchMessageW(msg_ref);
        }
    }
}
