//! Native pixel-only window without external crates or C build scripts.
//!
//! Every backend presents an opaque 32-bit RGB framebuffer (`0xFFRRGGBB`)
//! produced by our software renderer. No native widgets are created inside
//! the window on any OS.

pub use crate::keys::Key;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorShape {
    Arrow,
    Hand,
    IBeam,
    /// Left-right arrow: an edge that can be dragged.
    Sides,
}

#[derive(Debug, Clone)]
pub enum Event {
    Close,
    Resize(u32, u32),
    Key {
        key: Key,
        ctrl: bool,
        alt: bool,
        shift: bool,
    },
    MouseMove(f32, f32),
    MouseDown(f32, f32),
    MouseUp(f32, f32),
    /// Positive `dy` scrolls up (wheel away from the user), negative scrolls down.
    MouseWheel(f32, f32),
    /// Otra aplicación pide abrir una dirección.
    #[allow(dead_code)]
    Open(String),
}

/// Lo que se ha copiado en esta ventana. En X11 se lo da ella a quien lo pida.
static FALLBACK_CLIP: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

pub struct Window {
    inner: imp::Window,
}

impl Window {
    pub fn new(title: &str, width: u32, height: u32) -> Result<Self, String> {
        Ok(Self {
            inner: imp::Window::new(title, width.max(64), height.max(64))?,
        })
    }

    pub fn size(&self) -> (u32, u32) {
        self.inner.size()
    }

    pub fn update(&mut self, pixels: &[u32], width: u32, height: u32) {
        self.inner.update(pixels, width, height);
    }

    pub fn set_title(&self, title: &str) {
        self.inner.set_title(title);
    }

    pub fn set_cursor(&mut self, shape: CursorShape) {
        self.inner.set_cursor(shape);
    }

    pub fn get_clipboard(&self) -> Option<String> {
        self.inner.get_clipboard()
    }

    pub fn set_clipboard(&self, text: &str) {
        self.inner.set_clipboard(text);
    }

    /// Minimizes to taskbar / dock via the native window manager.
    pub fn minimize(&self) {
        self.inner.minimize();
    }

    /// Toggles between maximized and restored using the native window manager.
    pub fn toggle_maximize(&self) {
        self.inner.toggle_maximize();
    }

    pub fn is_maximized(&self) -> bool {
        self.inner.is_maximized()
    }

    /// Starts a native window-move drag (also handles Aero Snap and, on Windows,
    /// double-click on the dragged caption area to maximize/restore).
    pub fn start_drag(&self) {
        self.inner.start_drag();
    }

    /// Requests a normal window close (same path as the OS close button).
    pub fn close(&self) {
        self.inner.close();
    }

    /// Lo que necesita saber un teléfono: si se está escribiendo (teclado en la
    /// pantalla) y si se puede ir atrás.
    #[allow(unused_variables)]
    pub fn tell(&self, typing: bool, back: bool) {
        #[cfg(any(target_os = "android", feature = "embed"))]
        self.inner.tell(typing, back);
    }

    pub fn poll(&mut self) -> Vec<Event> {
        self.inner.poll()
    }

    pub fn wait(&mut self, timeout_ms: u64) {
        self.inner.wait(timeout_ms);
    }
}

// ============================================================================
// Windows: Win32 + GDI StretchDIBits
// ============================================================================
#[cfg(all(windows, not(feature = "embed")))]
mod imp {
    use super::{CursorShape, Event, Key, FALLBACK_CLIP};
    use std::ffi::c_void;
    use std::ptr;
    use std::sync::Once;

    type Hwnd = *mut c_void;
    type Hdc = *mut c_void;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Point {
        x: i32,
        y: i32,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    #[repr(C)]
    struct MinMaxInfo {
        reserved: Point,
        max_size: Point,
        max_pos: Point,
        min_track: Point,
        max_track: Point,
    }
    #[repr(C)]
    struct MonitorInfo {
        cb_size: u32,
        rc_monitor: Rect,
        rc_work: Rect,
        dw_flags: u32,
    }
    #[repr(C)]
    struct Msg {
        hwnd: Hwnd,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        pt: Point,
        private: u32,
    }
    #[repr(C)]
    struct PaintStruct {
        hdc: Hdc,
        erase: i32,
        rect: Rect,
        restore: i32,
        inc_update: i32,
        reserved: [u8; 32],
    }
    #[repr(C)]
    struct BitmapInfoHeader {
        size: u32,
        width: i32,
        height: i32,
        planes: u16,
        bit_count: u16,
        compression: u32,
        size_image: u32,
        xppm: i32,
        yppm: i32,
        clr_used: u32,
        clr_important: u32,
    }
    #[repr(C)]
    struct BitmapInfo {
        header: BitmapInfoHeader,
        masks: [u32; 3],
    }
    #[repr(C)]
    struct WndClassW {
        style: u32,
        wnd_proc: Option<unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize>,
        cls_extra: i32,
        wnd_extra: i32,
        instance: *mut c_void,
        icon: *mut c_void,
        cursor: *mut c_void,
        background: *mut c_void,
        menu_name: *const u16,
        class_name: *const u16,
    }
    #[repr(C)]
    struct CreateStructW {
        create_params: *mut c_void,
        instance: *mut c_void,
        menu: *mut c_void,
        parent: Hwnd,
        cy: i32,
        cx: i32,
        y: i32,
        x: i32,
        style: i32,
        name: *const u16,
        class: *const u16,
        ex_style: u32,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(name: *const u16) -> *mut c_void;
        fn GlobalAlloc(flags: u32, bytes: usize) -> *mut c_void;
        fn GlobalLock(mem: *mut c_void) -> *mut c_void;
        fn GlobalUnlock(mem: *mut c_void) -> i32;
        fn GlobalFree(mem: *mut c_void) -> *mut c_void;
        fn GlobalSize(mem: *mut c_void) -> usize;
    }
    #[link(name = "gdi32")]
    extern "system" {
        fn StretchDIBits(
            hdc: Hdc,
            x_dest: i32,
            y_dest: i32,
            w_dest: i32,
            h_dest: i32,
            x_src: i32,
            y_src: i32,
            w_src: i32,
            h_src: i32,
            bits: *const c_void,
            bmi: *const BitmapInfo,
            usage: u32,
            rop: u32,
        ) -> i32;
    }
    #[link(name = "user32")]
    extern "system" {
        fn RegisterClassW(cls: *const WndClassW) -> u16;
        fn CreateWindowExW(
            ex_style: u32,
            class_name: *const u16,
            window_name: *const u16,
            style: u32,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            parent: Hwnd,
            menu: *mut c_void,
            instance: *mut c_void,
            param: *mut c_void,
        ) -> Hwnd;
        fn DefWindowProcW(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize;
        fn DestroyWindow(hwnd: Hwnd) -> i32;
        fn ShowWindow(hwnd: Hwnd, cmd: i32) -> i32;
        fn UpdateWindow(hwnd: Hwnd) -> i32;
        fn PeekMessageW(msg: *mut Msg, hwnd: Hwnd, min: u32, max: u32, remove: u32) -> i32;
        fn TranslateMessage(msg: *const Msg) -> i32;
        fn DispatchMessageW(msg: *const Msg) -> isize;
        fn PostQuitMessage(code: i32);
        fn GetClientRect(hwnd: Hwnd, rect: *mut Rect) -> i32;
        fn AdjustWindowRect(rect: *mut Rect, style: u32, menu: i32) -> i32;
        fn SetWindowTextW(hwnd: Hwnd, text: *const u16) -> i32;
        fn LoadCursorW(instance: *mut c_void, name: *const u16) -> *mut c_void;
        fn SetCursor(cursor: *mut c_void) -> *mut c_void;
        fn GetDC(hwnd: Hwnd) -> Hdc;
        fn ReleaseDC(hwnd: Hwnd, hdc: Hdc) -> i32;
        fn BeginPaint(hwnd: Hwnd, ps: *mut PaintStruct) -> Hdc;
        fn EndPaint(hwnd: Hwnd, ps: *const PaintStruct) -> i32;
        fn ValidateRect(hwnd: Hwnd, rect: *const Rect) -> i32;
        fn SetWindowLongPtrW(hwnd: Hwnd, index: i32, value: isize) -> isize;
        fn GetWindowLongPtrW(hwnd: Hwnd, index: i32) -> isize;
        fn SetCapture(hwnd: Hwnd) -> Hwnd;
        fn ReleaseCapture() -> i32;
        fn GetKeyState(vk: i32) -> i16;
        fn OpenClipboard(hwnd: Hwnd) -> i32;
        fn CloseClipboard() -> i32;
        fn EmptyClipboard() -> i32;
        fn GetClipboardData(format: u32) -> *mut c_void;
        fn SetClipboardData(format: u32, mem: *mut c_void) -> *mut c_void;
        fn SetProcessDPIAware() -> i32;
        fn MsgWaitForMultipleObjectsEx(
            count: u32,
            handles: *const *mut c_void,
            ms: u32,
            wake_mask: u32,
            flags: u32,
        ) -> u32;
        fn ScreenToClient(hwnd: Hwnd, pt: *mut Point) -> i32;
        fn PostMessageW(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> i32;
        fn SendMessageW(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize;
        fn IsZoomed(hwnd: Hwnd) -> i32;
        fn MonitorFromWindow(hwnd: Hwnd, flags: u32) -> *mut c_void;
        fn GetMonitorInfoW(hmonitor: *mut c_void, info: *mut MonitorInfo) -> i32;
        fn SetWindowPos(
            hwnd: Hwnd,
            after: Hwnd,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> i32;
        fn GetSystemMetrics(index: i32) -> i32;
    }
    #[repr(C)]
    struct NccalcsizeParams {
        rgrc: [Rect; 3],
        lppos: *mut c_void,
    }
    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: Hwnd,
            attr: u32,
            value: *const c_void,
            size: u32,
        ) -> i32;
    }

    const WS_OVERLAPPEDWINDOW: u32 = 0x00CF0000;
    const CW_USEDEFAULT: i32 = -2147483648;
    const SW_SHOW: i32 = 5;
    const SW_MAXIMIZE: i32 = 3;
    const SW_MINIMIZE: i32 = 6;
    const SW_RESTORE: i32 = 9;
    const RESIZE_BORDER: i32 = 5;
    const PM_REMOVE: u32 = 1;
    const GWLP_USERDATA: i32 = -21;
    const BI_RGB: u32 = 0;
    const DIB_RGB_COLORS: u32 = 0;
    const SRCCOPY: u32 = 0x00CC0020;

    const WM_CREATE: u32 = 0x0001;
    const WM_NCCREATE: u32 = 0x0081;
    const WM_NCCALCSIZE: u32 = 0x0083;
    const WM_NCHITTEST: u32 = 0x0084;
    const WM_NCPAINT: u32 = 0x0085;
    const WM_NCACTIVATE: u32 = 0x0086;
    const WM_NCLBUTTONDOWN: u32 = 0x00A1;
    const HTCLIENT: isize = 1;
    const HTCAPTION: usize = 2;
    const HTLEFT: isize = 10;
    const HTRIGHT: isize = 11;
    const HTTOP: isize = 12;
    const HTTOPLEFT: isize = 13;
    const HTTOPRIGHT: isize = 14;
    const HTBOTTOM: isize = 15;
    const HTBOTTOMLEFT: isize = 16;
    const HTBOTTOMRIGHT: isize = 17;
    const WM_DESTROY: u32 = 0x0002;
    const WM_CLOSE: u32 = 0x0010;
    const WM_SIZE: u32 = 0x0005;
    const WM_PAINT: u32 = 0x000F;
    const WM_ERASEBKGND: u32 = 0x0014;
    const WM_GETMINMAXINFO: u32 = 0x0024;
    const WM_SETCURSOR: u32 = 0x0020;
    const WM_KEYDOWN: u32 = 0x0100;
    const WM_SYSKEYDOWN: u32 = 0x0104;
    const WM_CHAR: u32 = 0x0102;
    const WM_SYSCHAR: u32 = 0x0106;
    const WM_LBUTTONDOWN: u32 = 0x0201;
    const WM_LBUTTONUP: u32 = 0x0202;
    const WM_LBUTTONDBLCLK: u32 = 0x0203;
    const WM_MOUSEMOVE: u32 = 0x0200;
    const WM_MOUSEWHEEL: u32 = 0x020A;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    struct WinState {
        frame: Vec<u32>,
        fw: u32,
        fh: u32,
        events: Vec<Event>,
        cursor: CursorShape,
        arrow: *mut c_void,
        hand_cur: *mut c_void,
        ibeam_cur: *mut c_void,
        sides_cur: *mut c_void,
    }

    fn cursor_handle(state: &WinState) -> *mut c_void {
        match state.cursor {
            CursorShape::Arrow => state.arrow,
            CursorShape::Hand => state.hand_cur,
            CursorShape::IBeam => state.ibeam_cur,
            CursorShape::Sides => state.sides_cur,
        }
    }

    fn draw_into(hdc: Hdc, state: &WinState, target_w: i32, target_h: i32) {
        if state.frame.is_empty() || state.fw == 0 || state.fh == 0 || hdc.is_null() {
            return;
        }
        let info = BitmapInfo {
            header: BitmapInfoHeader {
                size: std::mem::size_of::<BitmapInfoHeader>() as u32,
                width: state.fw as i32,
                height: -(state.fh as i32),
                planes: 1,
                bit_count: 32,
                compression: BI_RGB,
                size_image: (state.fw * state.fh * 4) as u32,
                xppm: 0,
                yppm: 0,
                clr_used: 0,
                clr_important: 0,
            },
            masks: [0; 3],
        };
        unsafe {
            StretchDIBits(
                hdc,
                0,
                0,
                target_w,
                target_h,
                0,
                0,
                state.fw as i32,
                state.fh as i32,
                state.frame.as_ptr() as *const c_void,
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
        }
    }

    fn client_size(hwnd: Hwnd) -> (i32, i32) {
        unsafe {
            let mut r = Rect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            GetClientRect(hwnd, &mut r);
            ((r.right - r.left).max(1), (r.bottom - r.top).max(1))
        }
    }

    fn key_from_vk(vk: u32, ctrl: bool, alt: bool) -> Option<Key> {
        Some(match vk {
            0x26 => Key::Up,
            0x28 => Key::Down,
            0x25 => Key::Left,
            0x27 => Key::Right,
            0x21 => Key::PageUp,
            0x22 => Key::PageDown,
            0x24 => Key::Home,
            0x23 => Key::End,
            0x1B => Key::Escape,
            0x20 => Key::Space,
            0x08 => Key::Backspace,
            0x09 => Key::Tab,
            0x2E => Key::Delete,
            0x0D => Key::Return,
            0x74 => Key::F5,
            // Plain letters come through WM_CHAR with exact layout/shift/AltGr
            // mapping; VK letters are only shortcuts (Ctrl+R, Alt+..., etc.).
            0x41..=0x5A if ctrl || alt => {
                Key::Char((vk as u8 as char).to_ascii_lowercase())
            }
            _ => return None,
        })
    }

    fn push(hwnd: Hwnd, ev: Event) {
        unsafe {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WinState;
            if !ptr.is_null() {
                (*ptr).events.push(ev);
            }
        }
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: Hwnd,
        msg: u32,
        wparam: usize,
        lparam: isize,
    ) -> isize {
        if msg == WM_NCCREATE {
            let cs = lparam as *const CreateStructW;
            if !cs.is_null() {
                let state = (*cs).create_params as *mut WinState;
                if !state.is_null() {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, state as isize);
                }
            }
        }
        let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WinState;
        if state_ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let state = &mut *state_ptr;
        match msg {
            WM_CLOSE => {
                state.events.push(Event::Close);
                return 0;
            }
            WM_DESTROY => {
                state.events.push(Event::Close);
                PostQuitMessage(0);
                return 0;
            }
            WM_ERASEBKGND | WM_NCPAINT => return 1,
            WM_NCCALCSIZE => {
                if wparam != 0 {
                    // Borderless: client rect equals the whole window rect. When maximized,
                    // Windows keeps an 8px invisible WS_THICKFRAME around rcWork; inset the
                    // client by that frame so our software canvas fills rcWork exactly and
                    // never covers the taskbar.
                    if IsZoomed(hwnd) != 0 {
                        let params = lparam as *mut NccalcsizeParams;
                        if !params.is_null() {
                            let pad_x = GetSystemMetrics(32) + GetSystemMetrics(92);
                            let pad_y = GetSystemMetrics(33) + GetSystemMetrics(92);
                            let r = &mut (*params).rgrc[0];
                            r.left += pad_x;
                            r.top += pad_y;
                            r.right -= pad_x;
                            r.bottom -= pad_y;
                        }
                    }
                    return 0;
                }
            }
            WM_NCACTIVATE => {
                // Do not let Windows draw a default title bar on focus changes.
                return 1;
            }
            WM_NCHITTEST => {
                if IsZoomed(hwnd) == 0 {
                    let mut pt = Point {
                        x: (lparam & 0xffff) as u16 as i16 as i32,
                        y: ((lparam >> 16) & 0xffff) as u16 as i16 as i32,
                    };
                    ScreenToClient(hwnd, &mut pt);
                    let (w, h) = client_size(hwnd);
                    let w = w as i32;
                    let h = h as i32;
                    let outer = 8;
                    let left = pt.x >= -outer && pt.x < RESIZE_BORDER;
                    let right = pt.x >= w - RESIZE_BORDER && pt.x < w + outer;
                    let top = pt.y >= -outer && pt.y < RESIZE_BORDER;
                    let bottom = pt.y >= h - RESIZE_BORDER && pt.y < h + outer;
                    if left && top {
                        return HTTOPLEFT;
                    }
                    if right && top {
                        return HTTOPRIGHT;
                    }
                    if left && bottom {
                        return HTBOTTOMLEFT;
                    }
                    if right && bottom {
                        return HTBOTTOMRIGHT;
                    }
                    if left {
                        return HTLEFT;
                    }
                    if right {
                        return HTRIGHT;
                    }
                    if top {
                        return HTTOP;
                    }
                    if bottom {
                        return HTBOTTOM;
                    }
                }
                return HTCLIENT;
            }
            WM_GETMINMAXINFO => {
                let info = lparam as *mut MinMaxInfo;
                if !info.is_null() {
                    (*info).min_track.x = 620;
                    (*info).min_track.y = 400;
                    let mon = MonitorFromWindow(hwnd, 2); // MONITOR_DEFAULTTONEAREST
                    if !mon.is_null() {
                        let mut mi = MonitorInfo {
                            cb_size: std::mem::size_of::<MonitorInfo>() as u32,
                            rc_monitor: Rect {
                                left: 0,
                                top: 0,
                                right: 0,
                                bottom: 0,
                            },
                            rc_work: Rect {
                                left: 0,
                                top: 0,
                                right: 0,
                                bottom: 0,
                            },
                            dw_flags: 0,
                        };
                        if GetMonitorInfoW(mon, &mut mi) != 0 {
                            let mw = (mi.rc_work.right - mi.rc_work.left).max(1);
                            let mh = (mi.rc_work.bottom - mi.rc_work.top).max(1);
                            (*info).max_pos.x = mi.rc_work.left - mi.rc_monitor.left;
                            (*info).max_pos.y = mi.rc_work.top - mi.rc_monitor.top;
                            (*info).max_size.x = mw;
                            (*info).max_size.y = mh;
                            (*info).max_track.x = mw;
                            (*info).max_track.y = mh;
                        }
                    }
                }
                return 0;
            }
            WM_SIZE => {
                if wparam != 1 {
                    // SIZE_MINIMIZED = 1
                    let (w, h) = client_size(hwnd);
                    state.events.push(Event::Resize(w as u32, h as u32));
                }
                return 0;
            }
            WM_PAINT => {
                let mut ps: PaintStruct = std::mem::zeroed();
                let hdc = BeginPaint(hwnd, &mut ps);
                let (w, h) = client_size(hwnd);
                draw_into(hdc, state, w, h);
                EndPaint(hwnd, &ps);
                return 0;
            }
            WM_SETCURSOR => {
                if (lparam & 0xffff) as i32 == 1 {
                    // HTCLIENT
                    SetCursor(cursor_handle(state));
                    return 1;
                }
            }
            WM_KEYDOWN => {
                let ctrl = GetKeyState(0x11) & 0x8000u16 as i16 != 0;
                let alt = GetKeyState(0x12) & 0x8000u16 as i16 != 0;
                let shift = GetKeyState(0x10) & 0x8000u16 as i16 != 0;
                if let Some(key) = key_from_vk(wparam as u32, ctrl, alt) {
                    state.events.push(Event::Key {
                        key,
                        ctrl,
                        alt,
                        shift,
                    });
                }
                return 0;
            }
            WM_SYSKEYDOWN => {
                let alt = GetKeyState(0x12) & 0x8000u16 as i16 != 0;
                let ctrl = GetKeyState(0x11) & 0x8000u16 as i16 != 0;
                if alt {
                    let shift = GetKeyState(0x10) & 0x8000u16 as i16 != 0;
                    if let Some(key) = key_from_vk(wparam as u32, ctrl, true) {
                        state.events.push(Event::Key {
                            key,
                            ctrl: false,
                            alt: true,
                            shift,
                        });
                        return 0;
                    }
                }
            }
            WM_CHAR => {
                let code = wparam as u32;
                let alt = GetKeyState(0x12) & 0x8000u16 as i16 != 0;
                let ctrl = GetKeyState(0x11) & 0x8000u16 as i16 != 0;
                let shift = GetKeyState(0x10) & 0x8000u16 as i16 != 0;
                // Skip control codes (Ctrl+V etc. already sent in WM_KEYDOWN),
                // plain space (sent as Key::Space in WM_KEYDOWN), and plain Alt
                // menu accelerators. AltGr sets Ctrl+Alt so its chars pass.
                if !(alt && !ctrl) && code != 0x20 && code >= 0x20 && code != 0x7f {
                    if let Some(ch) = char::from_u32(code) {
                        if !ch.is_control() {
                            state.events.push(Event::Key {
                                key: Key::Char(ch),
                                ctrl: false,
                                alt: false,
                                shift,
                            });
                        }
                    }
                }
                return 0;
            }
            WM_SYSCHAR => return 0,
            WM_MOUSEMOVE => {
                let x = (lparam & 0xffff) as u16 as i16 as i32 as f32;
                let y = ((lparam >> 16) & 0xffff) as u16 as i16 as i32 as f32;
                state.events.push(Event::MouseMove(x, y));
                return 0;
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let x = (lparam & 0xffff) as u16 as i16 as i32 as f32;
                let y = ((lparam >> 16) & 0xffff) as u16 as i16 as i32 as f32;
                SetCapture(hwnd);
                state.events.push(Event::MouseDown(x, y));
                return 0;
            }
            WM_LBUTTONUP => {
                let x = (lparam & 0xffff) as u16 as i16 as i32 as f32;
                let y = ((lparam >> 16) & 0xffff) as u16 as i16 as i32 as f32;
                ReleaseCapture();
                state.events.push(Event::MouseUp(x, y));
                return 0;
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam >> 16) & 0xffff) as u16 as i16 as f32;
                state
                    .events
                    .push(Event::MouseWheel(0.0, delta / 120.0));
                return 0;
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    pub struct Window {
        hwnd: Hwnd,
        state: Box<WinState>,
    }

    impl Window {
        pub fn new(title: &str, width: u32, height: u32) -> Result<Self, String> {
            static INIT: Once = Once::new();
            unsafe {
                SetProcessDPIAware();
                let instance = GetModuleHandleW(ptr::null());
                INIT.call_once(|| {
                    let class_name = wide("AsteroidDesktopWindow");
                    let cls = WndClassW {
                        style: 0x0003 | 0x0008, // CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS
                        wnd_proc: Some(wnd_proc),
                        cls_extra: 0,
                        wnd_extra: 0,
                        instance,
                        icon: ptr::null_mut(),
                        cursor: LoadCursorW(ptr::null_mut(), 32512usize as *const u16),
                        background: ptr::null_mut(),
                        menu_name: ptr::null(),
                        class_name: class_name.as_ptr(),
                    };
                    RegisterClassW(&cls);
                });
                let style = WS_OVERLAPPEDWINDOW;
                let arrow = LoadCursorW(ptr::null_mut(), 32512usize as *const u16);
                let hand_cur = LoadCursorW(ptr::null_mut(), 32649usize as *const u16);
                let ibeam_cur = LoadCursorW(ptr::null_mut(), 32513usize as *const u16);
                let sides_cur = LoadCursorW(ptr::null_mut(), 32644usize as *const u16);
                let mut state = Box::new(WinState {
                    frame: Vec::new(),
                    fw: 0,
                    fh: 0,
                    events: Vec::new(),
                    cursor: CursorShape::Arrow,
                    arrow,
                    hand_cur,
                    ibeam_cur,
                    sides_cur,
                });
                let hwnd = CreateWindowExW(
                    0,
                    wide("AsteroidDesktopWindow").as_ptr(),
                    wide(title).as_ptr(),
                    style,
                    CW_USEDEFAULT,
                    CW_USEDEFAULT,
                    width.max(200) as i32,
                    height.max(120) as i32,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    instance,
                    (&mut *state as *mut WinState).cast::<c_void>(),
                );
                if hwnd.is_null() {
                    return Err("No se pudo crear la ventana Win32".into());
                }
                let _ = WM_CREATE;
                // Rounded corners on Windows 11 (DWMWA_WINDOW_CORNER_PREFERENCE=33,
                // DWMWCP_ROUND=2); silently unsupported on older Windows.
                let round_pref: u32 = 2;
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    33,
                    (&round_pref as *const u32).cast::<c_void>(),
                    std::mem::size_of::<u32>() as u32,
                );
                ShowWindow(hwnd, SW_SHOW);
                // SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED
                SetWindowPos(hwnd, ptr::null_mut(), 0, 0, 0, 0, 0x0027);
                UpdateWindow(hwnd);
                Ok(Self { hwnd, state })
            }
        }

        pub fn size(&self) -> (u32, u32) {
            let (w, h) = client_size(self.hwnd);
            (w as u32, h as u32)
        }

        pub fn update(&mut self, pixels: &[u32], width: u32, height: u32) {
            if width == 0 || height == 0 || pixels.len() < (width * height) as usize {
                return;
            }
            self.state.fw = width;
            self.state.fh = height;
            self.state.frame.clear();
            self.state.frame.extend_from_slice(&pixels[..(width * height) as usize]);
            unsafe {
                let hdc = GetDC(self.hwnd);
                if !hdc.is_null() {
                    let (w, h) = client_size(self.hwnd);
                    draw_into(hdc, &self.state, w, h);
                    ReleaseDC(self.hwnd, hdc);
                }
                ValidateRect(self.hwnd, ptr::null());
            }
        }

        pub fn set_title(&self, title: &str) {
            unsafe {
                SetWindowTextW(self.hwnd, wide(title).as_ptr());
            }
        }

        pub fn set_cursor(&mut self, shape: CursorShape) {
            self.state.cursor = shape;
            unsafe {
                SetCursor(cursor_handle(&self.state));
            }
        }

        pub fn minimize(&self) {
            unsafe {
                ShowWindow(self.hwnd, SW_MINIMIZE);
            }
        }

        pub fn toggle_maximize(&self) {
            unsafe {
                if IsZoomed(self.hwnd) != 0 {
                    ShowWindow(self.hwnd, SW_RESTORE);
                } else {
                    ShowWindow(self.hwnd, SW_MAXIMIZE);
                }
            }
        }

        pub fn is_maximized(&self) -> bool {
            unsafe { IsZoomed(self.hwnd) != 0 }
        }

        pub fn start_drag(&self) {
            unsafe {
                // Native caption move loop: window dragging, Aero Snap and
                // double-click maximize/restore are handled by Windows.
                ReleaseCapture();
                SendMessageW(self.hwnd, WM_NCLBUTTONDOWN, HTCAPTION, 0);
            }
        }

        pub fn close(&self) {
            unsafe {
                PostMessageW(self.hwnd, WM_CLOSE, 0, 0);
            }
        }

        pub fn get_clipboard(&self) -> Option<String> {
            unsafe {
                if OpenClipboard(self.hwnd) == 0 {
                    return FALLBACK_CLIP.lock().ok().map(|s| s.clone());
                }
                let h = GetClipboardData(13); // CF_UNICODETEXT
                let out = if h.is_null() {
                    None
                } else {
                    let p = GlobalLock(h) as *const u16;
                    if p.is_null() {
                        None
                    } else {
                        let bytes = GlobalSize(h);
                        let max_units = bytes / 2;
                        let mut len = 0usize;
                        while len < max_units && *p.add(len) != 0 {
                            len += 1;
                        }
                        let slice = std::slice::from_raw_parts(p, len);
                        GlobalUnlock(h);
                        String::from_utf16(slice).ok()
                    }
                };
                CloseClipboard();
                match out {
                    Some(s) => {
                        if let Ok(mut fb) = FALLBACK_CLIP.lock() {
                            *fb = s.clone();
                        }
                        Some(s)
                    }
                    None => FALLBACK_CLIP.lock().ok().map(|s| s.clone()),
                }
            }
        }

        pub fn set_clipboard(&self, text: &str) {
            if let Ok(mut fb) = FALLBACK_CLIP.lock() {
                *fb = text.to_owned();
            }
            unsafe {
                if OpenClipboard(self.hwnd) == 0 {
                    return;
                }
                EmptyClipboard();
                let wide: Vec<u16> = text
                    .encode_utf16()
                    .chain(std::iter::once(0))
                    .collect();
                let bytes = wide.len() * 2;
                let h = GlobalAlloc(0x0042, bytes); // GMEM_MOVEABLE | GMEM_ZEROINIT
                if !h.is_null() {
                    let dst = GlobalLock(h) as *mut u16;
                    if !dst.is_null() {
                        ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
                        GlobalUnlock(h);
                        if SetClipboardData(13, h).is_null() {
                            GlobalFree(h);
                        }
                    } else {
                        GlobalFree(h);
                    }
                }
                CloseClipboard();
            }
        }

        pub fn poll(&mut self) -> Vec<Event> {
            unsafe {
                let mut msg: Msg = std::mem::zeroed();
                while PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            std::mem::take(&mut self.state.events)
        }

        pub fn wait(&mut self, timeout_ms: u64) {
            unsafe {
                // QS_ALLINPUT = 0x04FF, MWMO_INPUTAVAILABLE = 0x0004
                MsgWaitForMultipleObjectsEx(
                    0,
                    ptr::null(),
                    timeout_ms.min(50) as u32,
                    0x04FF,
                    0x0004,
                );
            }
        }
    }

    impl Drop for Window {
        fn drop(&mut self) {
            unsafe {
                if !self.hwnd.is_null() {
                    DestroyWindow(self.hwnd);
                }
            }
        }
    }
}

// ============================================================================
// Linux / FreeBSD / other Unix (except macOS): X11 via libX11
// ============================================================================
#[cfg(any(target_os = "android", feature = "embed"))]
use crate::phone as imp;

#[cfg(all(unix, not(target_os = "macos"), not(any(target_os = "android", feature = "embed"))))]
mod imp {
    use super::{CursorShape, Event, Key, FALLBACK_CLIP};
    use std::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void, CString};
    use std::ptr;

    #[link(name = "X11")]
    extern "C" {
        fn XOpenDisplay(name: *const c_char) -> *mut c_void;
        fn XCloseDisplay(dpy: *mut c_void) -> c_int;
        fn XDefaultScreen(dpy: *mut c_void) -> c_int;
        fn XDefaultRootWindow(dpy: *mut c_void) -> c_ulong;
        fn XDefaultVisual(dpy: *mut c_void, screen: c_int) -> *mut c_void;
        fn XDefaultDepth(dpy: *mut c_void, screen: c_int) -> c_int;
        fn XWhitePixel(dpy: *mut c_void, screen: c_int) -> c_ulong;
        fn XBlackPixel(dpy: *mut c_void, screen: c_int) -> c_ulong;
        fn XCreateSimpleWindow(
            dpy: *mut c_void,
            parent: c_ulong,
            x: c_int,
            y: c_int,
            w: c_uint,
            h: c_uint,
            border_w: c_uint,
            border: c_ulong,
            bg: c_ulong,
        ) -> c_ulong;
        fn XDestroyWindow(dpy: *mut c_void, win: c_ulong) -> c_int;
        fn XSelectInput(dpy: *mut c_void, win: c_ulong, mask: c_long) -> c_int;
        fn XMapWindow(dpy: *mut c_void, win: c_ulong) -> c_int;
        fn XStoreName(dpy: *mut c_void, win: c_ulong, name: *const c_char) -> c_int;
        fn XChangeProperty(
            dpy: *mut c_void,
            win: c_ulong,
            property: c_ulong,
            type_: c_ulong,
            format: c_int,
            mode: c_int,
            data: *const u8,
            nelements: c_int,
        ) -> c_int;
        fn XInternAtom(dpy: *mut c_void, name: *const c_char, only_if_exists: c_int) -> c_ulong;
        fn XSetWMProtocols(
            dpy: *mut c_void,
            win: c_ulong,
            protocols: *mut c_ulong,
            count: c_int,
        ) -> c_int;
        fn XConnectionNumber(dpy: *mut c_void) -> c_int;
        fn XPending(dpy: *mut c_void) -> c_int;
        fn XNextEvent(dpy: *mut c_void, event: *mut XEvent) -> c_int;
        fn XFlush(dpy: *mut c_void) -> c_int;
        fn XCreateGC(dpy: *mut c_void, drawable: c_ulong, mask: c_ulong, values: *mut c_void) -> *mut c_void;
        fn XFreeGC(dpy: *mut c_void, gc: *mut c_void) -> c_int;
        fn XCreateImage(
            dpy: *mut c_void,
            visual: *mut c_void,
            depth: c_uint,
            format: c_int,
            offset: c_int,
            data: *mut c_char,
            width: c_uint,
            height: c_uint,
            bitmap_pad: c_int,
            bytes_per_line: c_int,
        ) -> *mut c_void;
        fn XDestroyImage(image: *mut c_void) -> c_int;
        fn XPutImage(
            dpy: *mut c_void,
            drawable: c_ulong,
            gc: *mut c_void,
            image: *mut c_void,
            x_src: c_int,
            y_src: c_int,
            x_dst: c_int,
            y_dst: c_int,
            width: c_uint,
            height: c_uint,
        ) -> c_int;
        fn XCreateFontCursor(dpy: *mut c_void, shape: c_uint) -> c_ulong;
        fn XFreeCursor(dpy: *mut c_void, cursor: c_ulong) -> c_int;
        fn XDefineCursor(dpy: *mut c_void, win: c_ulong, cursor: c_ulong) -> c_int;
        fn XSendEvent(
            dpy: *mut c_void,
            win: c_ulong,
            propagate: c_int,
            event_mask: c_long,
            event: *mut XEvent,
        ) -> c_int;
        fn XQueryPointer(
            dpy: *mut c_void,
            win: c_ulong,
            root_return: *mut c_ulong,
            child_return: *mut c_ulong,
            root_x: *mut c_int,
            root_y: *mut c_int,
            win_x: *mut c_int,
            win_y: *mut c_int,
            mask_return: *mut c_uint,
        ) -> c_int;
        fn XGetWindowProperty(
            dpy: *mut c_void,
            win: c_ulong,
            property: c_ulong,
            long_offset: c_long,
            long_length: c_long,
            delete: c_int,
            req_type: c_ulong,
            actual_type: *mut c_ulong,
            actual_format: *mut c_int,
            nitems: *mut c_ulong,
            bytes_after: *mut c_ulong,
            prop_return: *mut *mut u8,
        ) -> c_int;
        fn XFree(data: *mut c_void) -> c_int;
        fn XSetSelectionOwner(dpy: *mut c_void, selection: c_ulong, owner: c_ulong, time: c_ulong) -> c_int;
        fn XGetSelectionOwner(dpy: *mut c_void, selection: c_ulong) -> c_ulong;
        fn XConvertSelection(dpy: *mut c_void, selection: c_ulong, target: c_ulong, property: c_ulong, requestor: c_ulong, time: c_ulong) -> c_int;
        fn XDeleteProperty(dpy: *mut c_void, win: c_ulong, property: c_ulong) -> c_int;
        fn XCheckTypedWindowEvent(dpy: *mut c_void, win: c_ulong, kind: c_int, event: *mut XEvent) -> c_int;
        fn XSetErrorHandler(f: Option<extern "C" fn(*mut c_void, *mut c_void) -> c_int>) -> *mut c_void;
        fn XLookupString(
            event: *mut XKeyEvent,
            buffer: *mut c_char,
            bytes: c_int,
            keysym: *mut c_ulong,
            compose: *mut c_void,
        ) -> c_int;
    }

    #[repr(C)]
    struct PollFd {
        fd: c_int,
        events: i16,
        got: i16,
    }

    extern "C" {
        fn poll(fds: *mut PollFd, n: std::ffi::c_ulong, ms: c_int) -> c_int;
        fn malloc(size: usize) -> *mut c_void;
        #[link_name = "free"]
        fn libc_free(p: *mut c_void);
    }

    #[repr(C)]
    union XEvent {
        type_: c_int,
        pad: [c_long; 24],
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct XKeyEvent {
        type_: c_int,
        serial: c_ulong,
        send_event: c_int,
        display: *mut c_void,
        window: c_ulong,
        root: c_ulong,
        subwindow: c_ulong,
        time: c_ulong,
        x: c_int,
        y: c_int,
        x_root: c_int,
        y_root: c_int,
        state: c_uint,
        keycode: c_uint,
        same_screen: c_int,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct XConfigureEvent {
        type_: c_int,
        serial: c_ulong,
        send_event: c_int,
        display: *mut c_void,
        event: c_ulong,
        window: c_ulong,
        x: c_int,
        y: c_int,
        width: c_int,
        height: c_int,
        border_width: c_int,
        above: c_ulong,
        override_redirect: c_int,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct XClientMessageEvent {
        type_: c_int,
        serial: c_ulong,
        send_event: c_int,
        display: *mut c_void,
        window: c_ulong,
        message_type: c_ulong,
        format: c_int,
        data: [c_long; 5],
    }

    #[repr(C)]
    struct XSelectionRequestEvent {
        type_: c_int, serial: c_ulong, send_event: c_int, display: *mut c_void, owner: c_ulong,
        requestor: c_ulong, selection: c_ulong, target: c_ulong, property: c_ulong, time: c_ulong,
    }
    #[repr(C)]
    struct XSelectionEvent {
        type_: c_int, serial: c_ulong, send_event: c_int, display: *mut c_void,
        requestor: c_ulong, selection: c_ulong, target: c_ulong, property: c_ulong, time: c_ulong,
    }
    #[repr(C)]
    struct XPropertyEvent {
        type_: c_int, serial: c_ulong, send_event: c_int, display: *mut c_void, window: c_ulong,
        atom: c_ulong, time: c_ulong, state: c_int,
    }
    /// Quien pide lo copiado puede cerrarse antes de recibirlo: no es motivo para
    /// que se cierre el navegador, que es lo que Xlib hace si no se le dice nada.
    extern "C" fn shrug(_: *mut c_void, _: *mut c_void) -> c_int { 0 }

    /// Las pruebas usan otro: no se toca lo que la persona tenga copiado.
    const BOARD: &std::ffi::CStr = if cfg!(test) { c"TOBY_PRUEBA" } else { c"CLIPBOARD" };
    const PROPERTY_NOTIFY: c_int = 28;
    const SELECTION_CLEAR: c_int = 29;
    const SELECTION_REQUEST: c_int = 30;
    const SELECTION_NOTIFY: c_int = 31;
    const PROPERTY_CHANGE_MASK: c_long = 1 << 22;
    const ZPIXMAP: c_int = 2;
    const KEY_PRESS: c_int = 2;
    const BUTTON_PRESS: c_int = 4;
    const BUTTON_RELEASE: c_int = 5;
    const MOTION_NOTIFY: c_int = 6;
    const EXPOSE: c_int = 12;
    const CONFIGURE_NOTIFY: c_int = 22;
    const CLIENT_MESSAGE: c_int = 33;
    const KEY_PRESS_MASK: c_long = 1 << 0;
    const BUTTON_PRESS_MASK: c_long = 1 << 2;
    const BUTTON_RELEASE_MASK: c_long = 1 << 3;
    const POINTER_MOTION_MASK: c_long = 1 << 6;
    const EXPOSURE_MASK: c_long = 1 << 15;
    const STRUCTURE_NOTIFY_MASK: c_long = 1 << 17;
    const PROP_MODE_REPLACE: c_int = 0;

    struct XImageBuf {
        image: *mut c_void,
        data: *mut c_void,
        w: u32,
        h: u32,
    }

    pub struct Window {
        dpy: *mut c_void,
        win: c_ulong,
        gc: *mut c_void,
        ximg: XImageBuf,
        frame: Vec<u32>,
        w: u32,
        h: u32,
        events: Vec<Event>,
        wm_protocols: c_ulong,
        wm_delete: c_ulong,
        arrow: c_ulong,
        hand: c_ulong,
        ibeam: c_ulong,
        sides: c_ulong,
        cursor: CursorShape,
        /// Hora de la última tecla o clic, con la que se pide el portapapeles.
        stamp: c_ulong,
    }

    impl Window {
        pub fn new(title: &str, width: u32, height: u32) -> Result<Self, String> {
            unsafe {
                let dpy = XOpenDisplay(ptr::null());
                if dpy.is_null() {
                    return Err("No se pudo abrir el display X11 (variable DISPLAY)".into());
                }
                let screen = XDefaultScreen(dpy);
                let root = XDefaultRootWindow(dpy);
                let white = XWhitePixel(dpy, screen);
                let black = XBlackPixel(dpy, screen);
                let win = XCreateSimpleWindow(
                    dpy,
                    root,
                    0,
                    0,
                    width,
                    height,
                    0,
                    black,
                    white,
                );
                if win == 0 {
                    XCloseDisplay(dpy);
                    return Err("No se pudo crear la ventana X11".into());
                }
                let mask = KEY_PRESS_MASK
                    | BUTTON_PRESS_MASK
                    | BUTTON_RELEASE_MASK
                    | POINTER_MOTION_MASK
                    | EXPOSURE_MASK
                    | STRUCTURE_NOTIFY_MASK
                    | PROPERTY_CHANGE_MASK;
                XSetErrorHandler(Some(shrug));
                XSelectInput(dpy, win, mask);
                let wm_protocols = XInternAtom(dpy, c"WM_PROTOCOLS".as_ptr(), 0);
                let wm_delete = XInternAtom(dpy, c"WM_DELETE_WINDOW".as_ptr(), 0);
                let mut proto = wm_delete;
                XSetWMProtocols(dpy, win, &mut proto, 1);
                // Borderless window: Motif hints (decorations = 0), honored by
                // KWin, Mutter, Openbox, Xfwm, i3, etc.
                let motif = XInternAtom(dpy, c"_MOTIF_WM_HINTS".as_ptr(), 0);
                let hints: [c_ulong; 5] = [2, 0, 0, 0, 0]; // MWM_HINTS_DECORATIONS, no decorations
                XChangeProperty(
                    dpy,
                    win,
                    motif,
                    motif,
                    32,
                    PROP_MODE_REPLACE,
                    hints.as_ptr() as *const u8,
                    5,
                );
                XMapWindow(dpy, win);
                let gc = XCreateGC(dpy, win, 0, ptr::null_mut());
                let arrow = XCreateFontCursor(dpy, 68); // XC_left_ptr
                let hand = XCreateFontCursor(dpy, 60); // XC_hand2
                let ibeam = XCreateFontCursor(dpy, 152); // XC_xterm
                let sides = XCreateFontCursor(dpy, 108); // XC_sb_h_double_arrow

                let w = Self {
                    dpy,
                    win,
                    gc,
                    ximg: XImageBuf {
                        image: ptr::null_mut(),
                        data: ptr::null_mut(),
                        w: 0,
                        h: 0,
                    },
                    frame: Vec::new(),
                    w: width,
                    h: height,
                    events: Vec::new(),
                    wm_protocols,
                    wm_delete,
                    arrow,
                    hand,
                    ibeam,
                    sides,
                    cursor: CursorShape::Arrow,
                    stamp: 0,
                };
                w.set_title(title);
                XFlush(dpy);
                Ok(w)
            }
        }

        fn ensure_image(&mut self, w: u32, h: u32) {
            if self.ximg.image.is_null() || self.ximg.w != w || self.ximg.h != h {
                unsafe {
                    if !self.ximg.image.is_null() {
                        XDestroyImage(self.ximg.image);
                    }
                    let bytes = (w as usize) * (h as usize) * 4;
                    let data = malloc(bytes);
                    if data.is_null() {
                        self.ximg.image = ptr::null_mut();
                        self.ximg.data = ptr::null_mut();
                        self.ximg.w = 0;
                        self.ximg.h = 0;
                        return;
                    }
                    let dpy = self.dpy;
                    let visual = XDefaultVisual(dpy, XDefaultScreen(dpy));
                    let depth = XDefaultDepth(dpy, XDefaultScreen(dpy)) as c_uint;
                    let image = XCreateImage(
                        dpy,
                        visual,
                        depth,
                        ZPIXMAP,
                        0,
                        data as *mut c_char,
                        w,
                        h,
                        32,
                        (w * 4) as c_int,
                    );
                    if image.is_null() {
                        libc_free(data);
                        self.ximg = XImageBuf {
                            image: ptr::null_mut(),
                            data: ptr::null_mut(),
                            w: 0,
                            h: 0,
                        };
                        return;
                    }
                    self.ximg = XImageBuf {
                        image,
                        data,
                        w,
                        h,
                    };
                }
            }
        }

        fn present(&self) {
            unsafe {
                if !self.ximg.image.is_null()
                    && !self.ximg.data.is_null()
                    && self.frame.len() >= (self.ximg.w * self.ximg.h) as usize
                {
                    ptr::copy_nonoverlapping(
                        self.frame.as_ptr() as *const u8,
                        self.ximg.data as *mut u8,
                        (self.ximg.w * self.ximg.h * 4) as usize,
                    );
                    XPutImage(
                        self.dpy,
                        self.win,
                        self.gc,
                        self.ximg.image,
                        0,
                        0,
                        0,
                        0,
                        self.ximg.w,
                        self.ximg.h,
                    );
                    XFlush(self.dpy);
                }
            }
        }

        pub fn size(&self) -> (u32, u32) {
            (self.w.max(1), self.h.max(1))
        }

        pub fn update(&mut self, pixels: &[u32], width: u32, height: u32) {
            if width == 0 || height == 0 || pixels.len() < (width * height) as usize {
                return;
            }
            self.ensure_image(width, height);
            self.frame.clear();
            self.frame.extend_from_slice(&pixels[..(width * height) as usize]);
            self.present();
        }

        pub fn set_title(&self, title: &str) {
            unsafe {
                let clean: String = title.chars().filter(|c| !c.is_control()).collect();
                if let Ok(cs) = CString::new(clean.clone()) {
                    XStoreName(self.dpy, self.win, cs.as_ptr());
                }
                let utf8 = XInternAtom(self.dpy, c"UTF8_STRING".as_ptr(), 0);
                let net_name = XInternAtom(self.dpy, c"_NET_WM_NAME".as_ptr(), 0);
                XChangeProperty(
                    self.dpy,
                    self.win,
                    net_name,
                    utf8,
                    8,
                    PROP_MODE_REPLACE,
                    clean.as_ptr(),
                    clean.len() as c_int,
                );
                XFlush(self.dpy);
            }
        }

        pub fn set_cursor(&mut self, shape: CursorShape) {
            if self.cursor == shape {
                return;
            }
            self.cursor = shape;
            unsafe {
                let cur = match shape {
                    CursorShape::Arrow => self.arrow,
                    CursorShape::Hand => self.hand,
                    CursorShape::IBeam => self.ibeam,
                    CursorShape::Sides => self.sides,
                };
                XDefineCursor(self.dpy, self.win, cur);
                XFlush(self.dpy);
            }
        }

        fn atom(&self, name: &std::ffi::CStr) -> c_ulong { unsafe { XInternAtom(self.dpy, name.as_ptr(), 0) } }

        /// Lo copiado, aquí o en otro programa: se le pide a quien lo tenga.
        pub fn get_clipboard(&self) -> Option<String> {
            let mine = || FALLBACK_CLIP.lock().ok().map(|s| s.clone()).filter(|s| !s.is_empty());
            unsafe {
                let clip = self.atom(BOARD);
                let owner = XGetSelectionOwner(self.dpy, clip);
                if owner == self.win { return mine() }
                if owner == 0 { return None }
                for kind in [self.atom(c"UTF8_STRING"), self.atom(c"STRING")] {
                    if let Some(b) = self.ask_clipboard(clip, kind) {
                        let text = if kind == self.atom(c"STRING") { String::from_utf8(b).unwrap_or_else(|e| e.into_bytes().iter().map(|c| *c as char).collect()) } else { String::from_utf8_lossy(&b).into_owned() };
                        return Some(text).filter(|t| !t.is_empty());
                    }
                }
                None
            }
        }

        unsafe fn ask_clipboard(&self, clip: c_ulong, kind: c_ulong) -> Option<Vec<u8>> {
            let spot = self.atom(c"TOBY_PEGAR");
            XDeleteProperty(self.dpy, self.win, spot);
            XConvertSelection(self.dpy, clip, kind, spot, self.win, 0);
            XFlush(self.dpy);
            let ev = self.await_event(SELECTION_NOTIFY)?;
            let n = &*(&ev as *const XEvent as *const XSelectionEvent);
            if n.property == 0 { return None }
            let (first, sort) = self.take_property(spot)?;
            if sort != self.atom(c"INCR") { return Some(first) }
            // Un texto muy largo llega por partes; la última, vacía.
            let mut all = Vec::new();
            loop {
                loop {
                    let ev = self.await_event(PROPERTY_NOTIFY)?;
                    let p = &*(&ev as *const XEvent as *const XPropertyEvent);
                    if p.atom == spot && p.state == 0 { break }
                }
                let (part, _) = self.take_property(spot)?;
                if part.is_empty() || all.len() > 64 << 20 { return Some(all) }
                all.extend(part);
            }
        }

        /// Espera un suceso concreto sin tocar los demás: como mucho, un segundo.
        unsafe fn await_event(&self, kind: c_int) -> Option<XEvent> {
            let start = std::time::Instant::now();
            loop {
                let mut ev: XEvent = std::mem::zeroed();
                if XCheckTypedWindowEvent(self.dpy, self.win, kind, &mut ev) != 0 { return Some(ev) }
                if start.elapsed().as_millis() > 1000 { return None }
                let mut fd = PollFd { fd: XConnectionNumber(self.dpy), events: 1, got: 0 };
                poll(&mut fd, 1, 10);
            }
        }

        unsafe fn take_property(&self, spot: c_ulong) -> Option<(Vec<u8>, c_ulong)> {
            let mut out = Vec::new();
            loop {
                let (mut sort, mut format, mut count, mut left, mut data) = (0, 0, 0, 0, ptr::null_mut());
                let ok = XGetWindowProperty(self.dpy, self.win, spot, (out.len() / 4) as c_long, 1 << 20, 0, 0, &mut sort, &mut format, &mut count, &mut left, &mut data);
                if ok != 0 || sort == 0 { return None }
                if format == 8 && !data.is_null() { out.extend_from_slice(std::slice::from_raw_parts(data, count as usize)) }
                if !data.is_null() { XFree(data.cast()); }
                if left == 0 || format != 8 || count == 0 { XDeleteProperty(self.dpy, self.win, spot); XFlush(self.dpy); return Some((out, sort)) }
            }
        }

        /// Copiar: esta ventana lo guarda y se lo da a quien lo pida.
        pub fn set_clipboard(&self, text: &str) {
            if let Ok(mut fb) = FALLBACK_CLIP.lock() { *fb = text.to_owned() }
            unsafe {
                XSetSelectionOwner(self.dpy, self.atom(BOARD), self.win, self.stamp);
                XFlush(self.dpy);
            }
        }

        /// Otro programa quiere pegar lo que se copió aquí.
        unsafe fn give_clipboard(&self, r: &XSelectionRequestEvent) {
            let (all, utf8) = (self.atom(c"TARGETS"), self.atom(c"UTF8_STRING"));
            let kinds = [utf8, self.atom(c"text/plain;charset=utf-8"), self.atom(c"text/plain"), self.atom(c"STRING")];
            let spot = if r.property == 0 { r.target } else { r.property };
            let mut done = spot;
            if r.target == all {
                let list = [all, kinds[0], kinds[1], kinds[2], kinds[3]];
                XChangeProperty(self.dpy, r.requestor, spot, 4, 32, PROP_MODE_REPLACE, list.as_ptr().cast(), list.len() as c_int);
            } else if kinds.contains(&r.target) {
                let text = FALLBACK_CLIP.lock().map(|s| s.clone()).unwrap_or_default();
                XChangeProperty(self.dpy, r.requestor, spot, r.target, 8, PROP_MODE_REPLACE, text.as_ptr(), text.len() as c_int);
            } else { done = 0 }
            let reply = XSelectionEvent { type_: SELECTION_NOTIFY, serial: 0, send_event: 1, display: self.dpy, requestor: r.requestor, selection: r.selection, target: r.target, property: done, time: r.time };
            let mut ev: XEvent = std::mem::zeroed();
            ptr::copy_nonoverlapping((&reply as *const XSelectionEvent).cast::<u8>(), (&mut ev as *mut XEvent).cast::<u8>(), std::mem::size_of::<XSelectionEvent>());
            XSendEvent(self.dpy, r.requestor, 0, 0, &mut ev);
            XFlush(self.dpy);
        }

        /// Sends an EWMH client message to the root window.
        fn send_root_message(&self, atom: &str, data: [c_long; 5]) {
            unsafe {
                let root = XDefaultRootWindow(self.dpy);
                let cm = XClientMessageEvent {
                    type_: CLIENT_MESSAGE,
                    serial: 0,
                    send_event: 1,
                    display: self.dpy,
                    window: self.win,
                    message_type: XInternAtom(self.dpy, CString::new(atom).unwrap().as_ptr(), 0),
                    format: 32,
                    data,
                };
                let mut ev: XEvent = std::mem::zeroed();
                ptr::copy_nonoverlapping(
                    (&cm as *const XClientMessageEvent).cast::<u8>(),
                    (&mut ev as *mut XEvent).cast::<u8>(),
                    std::mem::size_of::<XClientMessageEvent>(),
                );
                XSendEvent(self.dpy, root, 0, (1 << 20) | (1 << 19), &mut ev);
                XFlush(self.dpy);
            }
        }

        pub fn minimize(&self) {
            // WM_CHANGE_STATE with IconicState (3) per ICCCM.
            self.send_root_message("WM_CHANGE_STATE", [3, 0, 0, 0, 0]);
        }

        pub fn toggle_maximize(&self) {
            // _NET_WM_STATE action 2 = _NET_WM_STATE_TOGGLE.
            unsafe {
                let vert = XInternAtom(
                    self.dpy,
                    c"_NET_WM_STATE_MAXIMIZED_VERT".as_ptr(),
                    0,
                );
                let horz = XInternAtom(
                    self.dpy,
                    c"_NET_WM_STATE_MAXIMIZED_HORZ".as_ptr(),
                    0,
                );
                self.send_root_message("_NET_WM_STATE", [2, vert as c_long, horz as c_long, 1, 0]);
            }
        }

        pub fn is_maximized(&self) -> bool {
            unsafe {
                let prop = XInternAtom(self.dpy, c"_NET_WM_STATE".as_ptr(), 0);
                let xatom = XInternAtom(self.dpy, c"ATOM".as_ptr(), 0);
                let mut actual_type: c_ulong = 0;
                let mut actual_format: c_int = 0;
                let mut nitems: c_ulong = 0;
                let mut bytes_after: c_ulong = 0;
                let mut data: *mut u8 = ptr::null_mut();
                let status = XGetWindowProperty(
                    self.dpy,
                    self.win,
                    prop,
                    0,
                    64,
                    0,
                    xatom,
                    &mut actual_type,
                    &mut actual_format,
                    &mut nitems,
                    &mut bytes_after,
                    &mut data,
                );
                if status != 0 || data.is_null() {
                    if !data.is_null() {
                        XFree(data as *mut c_void);
                    }
                    return false;
                }
                let atoms = std::slice::from_raw_parts(data as *const c_ulong, nitems as usize);
                let vert = XInternAtom(self.dpy, c"_NET_WM_STATE_MAXIMIZED_VERT".as_ptr(), 0);
                let horz = XInternAtom(self.dpy, c"_NET_WM_STATE_MAXIMIZED_HORZ".as_ptr(), 0);
                let found = atoms.contains(&vert) || atoms.contains(&horz);
                XFree(data as *mut c_void);
                found
            }
        }

        pub fn start_drag(&self) {
            // _NET_WM_MOVERESIZE: direction 8 = _NET_WM_MOVERESIZE_MOVE.
            unsafe {
                let root = XDefaultRootWindow(self.dpy);
                let mut r_ret = 0;
                let mut c_ret = 0;
                let (mut rx, mut ry, mut wx, mut wy, mut mask) = (0, 0, 0, 0, 0);
                XQueryPointer(
                    self.dpy,
                    self.win,
                    &mut r_ret,
                    &mut c_ret,
                    &mut rx,
                    &mut ry,
                    &mut wx,
                    &mut wy,
                    &mut mask,
                );
                self.send_root_message("_NET_WM_MOVERESIZE", [rx as c_long, ry as c_long, 8, 1, 1]);
                let _ = root;
            }
        }

        pub fn close(&self) {
            unsafe {
                let cm = XClientMessageEvent {
                    type_: CLIENT_MESSAGE,
                    serial: 0,
                    send_event: 1,
                    display: self.dpy,
                    window: self.win,
                    message_type: self.wm_protocols,
                    format: 32,
                    data: [self.wm_delete as c_long, 0, 0, 0, 0],
                };
                let mut ev: XEvent = std::mem::zeroed();
                ptr::copy_nonoverlapping(
                    (&cm as *const XClientMessageEvent).cast::<u8>(),
                    (&mut ev as *mut XEvent).cast::<u8>(),
                    std::mem::size_of::<XClientMessageEvent>(),
                );
                XSendEvent(self.dpy, self.win, 0, 0, &mut ev);
                XFlush(self.dpy);
            }
        }

        pub fn poll(&mut self) -> Vec<Event> {
            unsafe {
                while XPending(self.dpy) > 0 {
                    let mut xev: XEvent = std::mem::zeroed();
                    XNextEvent(self.dpy, &mut xev);
                    let ty = xev.type_;
                    match ty {
                        KEY_PRESS => {
                            let ke = &mut xev as *mut XEvent as *mut XKeyEvent;
                            self.stamp = (*ke).time;
                            let mut keysym: c_ulong = 0;
                            let mut buf = [0i8; 16];
                            let n = XLookupString(
                                ke,
                                buf.as_mut_ptr(),
                                16,
                                &mut keysym,
                                ptr::null_mut(),
                            );
                            let shift = (*ke).state & 1 != 0;
                            let ctrl = (*ke).state & 4 != 0;
                            let alt = (*ke).state & 8 != 0;
                            let key = match keysym {
                                0xff52 => Some(Key::Up),
                                0xff54 => Some(Key::Down),
                                0xff51 => Some(Key::Left),
                                0xff53 => Some(Key::Right),
                                0xff55 => Some(Key::PageUp),
                                0xff56 => Some(Key::PageDown),
                                0xff50 => Some(Key::Home),
                                0xff57 => Some(Key::End),
                                0xff1b => Some(Key::Escape),
                                0x0020 => Some(Key::Space),
                                0xff08 => Some(Key::Backspace),
                                0xffff => Some(Key::Delete),
                                0xff09 | 0xff0b => Some(Key::Tab),
                                0xff0d => Some(Key::Return),
                                0xffc2 => Some(Key::F5),
                                _ => {
                                    let _ = n;
                                    // XLookupString already applies Shift for ASCII/Latin-1
                                    // keysyms (0x21..=0x7e and 0xa0..=0xff). Keysym space
                                    // (0x20) is handled above as Key::Space.
                                    if (0x21..=0x7e).contains(&keysym)
                                        || (0xa0..=0xff).contains(&keysym)
                                    {
                                        char::from_u32(keysym as u32).map(Key::Char)
                                    } else {
                                        None
                                    }
                                }
                            };
                            if let Some(key) = key {
                                self.events.push(Event::Key {
                                    key,
                                    ctrl,
                                    alt,
                                    shift,
                                });
                            }
                        }
                        BUTTON_PRESS => {
                            let be = &xev as *const XEvent as *const XKeyEvent;
                            self.stamp = (*be).time;
                            match (*be).keycode {
                                1 => self.events.push(Event::MouseDown(
                                    (*be).x as f32,
                                    (*be).y as f32,
                                )),
                                4 => self.events.push(Event::MouseWheel(0.0, 1.0)),
                                5 => self.events.push(Event::MouseWheel(0.0, -1.0)),
                                _ => {}
                            }
                        }
                        BUTTON_RELEASE => {
                            let be = &xev as *const XEvent as *const XKeyEvent;
                            if (*be).keycode == 1 {
                                self.events.push(Event::MouseUp(
                                    (*be).x as f32,
                                    (*be).y as f32,
                                ));
                            }
                        }
                        MOTION_NOTIFY => {
                            let me = &xev as *const XEvent as *const XKeyEvent;
                            self.events
                                .push(Event::MouseMove((*me).x as f32, (*me).y as f32));
                        }
                        EXPOSE => self.present(),
                        SELECTION_REQUEST => self.give_clipboard(&*(&xev as *const XEvent as *const XSelectionRequestEvent)),
                        SELECTION_CLEAR => if XGetSelectionOwner(self.dpy, self.atom(BOARD)) != self.win { if let Ok(mut s) = FALLBACK_CLIP.lock() { s.clear() } },
                        CONFIGURE_NOTIFY => {
                            let ce = &xev as *const XEvent as *const XConfigureEvent;
                            let nw = (*ce).width.max(1) as u32;
                            let nh = (*ce).height.max(1) as u32;
                            if (nw, nh) != (self.w, self.h) {
                                self.w = nw;
                                self.h = nh;
                                self.events.push(Event::Resize(nw, nh));
                            }
                        }
                        CLIENT_MESSAGE => {
                            let cm = &xev as *const XEvent as *const XClientMessageEvent;
                            if (*cm).message_type == self.wm_protocols
                                && (*cm).data[0] as c_ulong == self.wm_delete
                            {
                                self.events.push(Event::Close);
                            }
                        }
                        _ => {}
                    }
                }
            }
            std::mem::take(&mut self.events)
        }

        pub fn wait(&mut self, timeout_ms: u64) {
            // Duerme hasta que llegue algo del ratón o del teclado.
            unsafe {
                if XPending(self.dpy) > 0 { return }
                let mut fd = PollFd { fd: XConnectionNumber(self.dpy), events: 1, got: 0 };
                poll(&mut fd, 1, timeout_ms.clamp(1, 50) as c_int);
            }
        }
    }

    impl Drop for Window {
        fn drop(&mut self) {
            unsafe {
                if !self.ximg.image.is_null() {
                    XDestroyImage(self.ximg.image);
                }
                if !self.dpy.is_null() {
                    if self.arrow != 0 {
                        XFreeCursor(self.dpy, self.arrow);
                    }
                    if self.hand != 0 {
                        XFreeCursor(self.dpy, self.hand);
                    }
                    if self.sides != 0 {
                        XFreeCursor(self.dpy, self.sides);
                    }
                    if self.ibeam != 0 {
                        XFreeCursor(self.dpy, self.ibeam);
                    }
                    if !self.gc.is_null() {
                        XFreeGC(self.dpy, self.gc);
                    }
                    XDestroyWindow(self.dpy, self.win);
                    XCloseDisplay(self.dpy);
                }
            }
        }
    }
}

// ============================================================================
// macOS: Cocoa + CoreGraphics via Objective-C runtime FFI
// ============================================================================
#[cfg(all(target_os = "macos", not(feature = "embed")))]
mod imp {
    use super::{CursorShape, Event, Key, FALLBACK_CLIP};
    use std::collections::VecDeque;
    use std::ffi::{c_char, c_long, c_void};
    use std::ptr;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Mutex, Once, OnceLock};

    type Id = *mut c_void;
    type Sel = *mut c_void;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct NSPoint {
        x: f64,
        y: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct NSSize {
        width: f64,
        height: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct NSRect {
        origin: NSPoint,
        size: NSSize,
    }

    #[allow(non_snake_case)]
    fn NSMakeRect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
        NSRect {
            origin: NSPoint { x, y },
            size: NSSize { width: w, height: h },
        }
    }
    #[allow(non_snake_case)]
    fn NSMakeSize(w: f64, h: f64) -> NSSize {
        NSSize { width: w, height: h }
    }

    #[link(name = "objc")]
    extern "C" {
        fn objc_getClass(name: *const c_char) -> Id;
        fn sel_registerName(name: *const c_char) -> Sel;
        fn objc_allocateClassPair(
            superclass: Id,
            name: *const c_char,
            extra_bytes: usize,
        ) -> Id;
        fn objc_registerClassPair(cls: Id);
        fn class_addMethod(cls: Id, name: Sel, imp: *const c_void, types: *const c_char) -> u8;
        fn objc_msgSend();
        fn objc_msgSendSuper();
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGColorSpaceCreateDeviceRGB() -> *mut c_void;
        fn CGColorSpaceRelease(space: *mut c_void);
        fn CGDataProviderCreateWithData(
            info: *mut c_void,
            data: *const c_void,
            size: usize,
            release: Option<extern "C" fn(*mut c_void, *const c_void, usize)>,
        ) -> *mut c_void;
        fn CGDataProviderRelease(provider: *mut c_void);
        fn CGImageCreate(
            width: usize,
            height: usize,
            bits_per_component: usize,
            bits_per_pixel: usize,
            bytes_per_row: usize,
            space: *mut c_void,
            bitmap_info: u32,
            provider: *mut c_void,
            decode: *const f64,
            should_interpolate: u8,
            intent: u32,
        ) -> *mut c_void;
        fn CGImageRelease(image: *mut c_void);
    }

    fn cls(name: &str) -> Id {
        unsafe {
            let c = std::ffi::CString::new(name).unwrap();
            objc_getClass(c.as_ptr())
        }
    }

    fn sel(name: &str) -> Sel {
        unsafe {
            let c = std::ffi::CString::new(name).unwrap();
            sel_registerName(c.as_ptr())
        }
    }

    fn nsstr(s: &str) -> Id {
        let c = std::ffi::CString::new(s.replace('\0', "")).unwrap_or_default();
        let obj = msg_id(cls("NSString"), "alloc");
        msg_id_cstr(obj, "initWithUTF8String", c.as_ptr())
    }

    unsafe fn cast<T: Copy>(f: extern "C" fn()) -> T {
        std::mem::transmute_copy(&f)
    }

    unsafe fn raw_msg() -> extern "C" fn() {
        std::mem::transmute(objc_msgSend as *const ())
    }

    fn msg_id(obj: Id, name: &str) -> Id {
        unsafe {
            let f: unsafe extern "C" fn(Id, Sel) -> Id = cast(raw_msg());
            f(obj, sel(name))
        }
    }
    fn msg_void(obj: Id, name: &str) {
        unsafe {
            let f: unsafe extern "C" fn(Id, Sel) = cast(raw_msg());
            f(obj, sel(name))
        }
    }
    fn msg_void_id(obj: Id, name: &str, a: Id) {
        unsafe {
            let f: unsafe extern "C" fn(Id, Sel, Id) = cast(raw_msg());
            f(obj, sel(name), a)
        }
    }
    fn msg_void_u8(obj: Id, name: &str, a: u8) {
        unsafe {
            let f: unsafe extern "C" fn(Id, Sel, u8) = cast(raw_msg());
            f(obj, sel(name), a)
        }
    }
    fn msg_void_usize(obj: Id, name: &str, a: usize) {
        unsafe {
            let f: unsafe extern "C" fn(Id, Sel, usize) = cast(raw_msg());
            f(obj, sel(name), a)
        }
    }
    fn msg_void_nssize(obj: Id, name: &str, s: NSSize) {
        unsafe {
            let f: unsafe extern "C" fn(Id, Sel, NSSize) = cast(raw_msg());
            f(obj, sel(name), s)
        }
    }
    fn msg_usize(obj: Id, name: &str) -> usize {
        unsafe {
            let f: unsafe extern "C" fn(Id, Sel) -> usize = cast(raw_msg());
            f(obj, sel(name))
        }
    }
    fn msg_u16(obj: Id, name: &str) -> u16 {
        unsafe {
            let f: unsafe extern "C" fn(Id, Sel) -> u16 = cast(raw_msg());
            f(obj, sel(name))
        }
    }
    fn msg_f64(obj: Id, name: &str) -> f64 {
        unsafe {
            let f: unsafe extern "C" fn(Id, Sel) -> f64 = cast(raw_msg());
            f(obj, sel(name))
        }
    }
    fn msg_u8(obj: Id, name: &str) -> u8 {
        unsafe {
            let f: unsafe extern "C" fn(Id, Sel) -> u8 = cast(raw_msg());
            f(obj, sel(name))
        }
    }
    fn msg_point(obj: Id, name: &str) -> NSPoint {
        unsafe {
            let f: unsafe extern "C" fn(Id, Sel) -> NSPoint = cast(raw_msg());
            f(obj, sel(name))
        }
    }
    fn msg_id_cstr(obj: Id, name: &str, s: *const c_char) -> Id {
        unsafe {
            let f: unsafe extern "C" fn(Id, Sel, *const c_char) -> Id = cast(raw_msg());
            f(obj, sel(name), s)
        }
    }
    fn msg_init_window(obj: Id, r: NSRect) -> Id {
        unsafe {
            let f: unsafe extern "C" fn(Id, Sel, NSRect, usize, usize, u8) -> Id = cast(raw_msg());
            // NSWindowStyleMaskMiniaturizable (4) | NSWindowStyleMaskResizable (8):
            // borderless (no Titled bit -> no title bar), still key/main capable
            // and resizable from window edges.
            f(obj, sel("initWithContentRect:styleMask:backing:defer:"), r, 12, 2, 0)
        }
    }
    fn msg_next_event(
        app: Id,
        mask: usize,
        date: Id,
        mode: Id,
        dequeue: u8,
    ) -> Id {
        unsafe {
            let f: unsafe extern "C" fn(Id, Sel, usize, Id, Id, u8) -> Id = cast(raw_msg());
            f(
                app,
                sel("nextEventMatchingMask:untilDate:inMode:dequeue:"),
                mask,
                date,
                mode,
                dequeue,
            )
        }
    }

    struct FrameBuf {
        pixels: Vec<u32>,
        w: u32,
        h: u32,
    }

    static FRAME: OnceLock<Mutex<FrameBuf>> = OnceLock::new();
    static HEIGHT_PTS: AtomicU64 = AtomicU64::new(760.0f64.to_bits());
    static WIDTH_PTS: AtomicU64 = AtomicU64::new(1120.0f64.to_bits());
    static CLOSED: AtomicBool = AtomicBool::new(false);

    thread_local! {
        static EVENTS: std::cell::RefCell<VecDeque<Event>> =
            const { std::cell::RefCell::new(VecDeque::new()) };
    }

    fn push_event(ev: Event) {
        EVENTS.with(|q| q.borrow_mut().push_back(ev));
    }

    fn pool_new() -> Id {
        msg_id(msg_id(cls("NSAutoreleasePool"), "alloc"), "init")
    }

    fn mouse_xy(event: Id) -> (f32, f32) {
        let p = msg_point(event, "locationInWindow");
        let h = f64::from_bits(HEIGHT_PTS.load(Ordering::Relaxed));
        (p.x as f32, (h - p.y) as f32)
    }

    unsafe extern "C" fn view_is_flipped(_: Id, _: Sel) -> u8 {
        1
    }
    unsafe extern "C" fn view_accepts_first(_: Id, _: Sel) -> u8 {
        1
    }
    #[repr(C)]
    struct Super {
        receiver: Id,
        superclass: Id,
    }

    unsafe extern "C" fn view_set_frame_size(this: Id, _: Sel, size: NSSize) {
        HEIGHT_PTS.store(size.height.to_bits(), Ordering::Relaxed);
        WIDTH_PTS.store(size.width.to_bits(), Ordering::Relaxed);
        push_event(Event::Resize(
            size.width.max(1.0) as u32,
            size.height.max(1.0) as u32,
        ));
        let mut sup = Super {
            receiver: this,
            superclass: cls("NSView"),
        };
        let f: unsafe extern "C" fn(*mut Super, Sel, NSSize) =
            std::mem::transmute(objc_msgSendSuper as *const ());
        f(&mut sup, sel("setFrameSize:"), size);
    }

    unsafe extern "C" fn view_draw_rect(_this: Id, _sel: Sel, _rect: NSRect) {
        if CLOSED.load(Ordering::Relaxed) {
            return;
        }
        let Some(frame) = FRAME.get() else { return };
        let fb = frame.lock().unwrap();
        if fb.w == 0 || fb.h == 0 || fb.pixels.is_empty() {
            return;
        }
        let space = CGColorSpaceCreateDeviceRGB();
        let provider = CGDataProviderCreateWithData(
            ptr::null_mut(),
            fb.pixels.as_ptr() as *const c_void,
            fb.pixels.len() * 4,
            None,
        );
        // 32-bit little-endian word 0xFFRRGGBB has bytes B,G,R,FF in memory:
        // kCGImageAlphaPremultipliedFirst (2) | kCGBitmapByteOrder32Little (2 << 12).
        let info = 2 | (2 << 12);
        let img = CGImageCreate(
            fb.w as usize,
            fb.h as usize,
            8,
            32,
            (fb.w * 4) as usize,
            space,
            info,
            provider,
            ptr::null(),
            1,
            0,
        );
        if !img.is_null() {
            let nsimg = {
                let f: unsafe extern "C" fn(Id, Sel, *mut c_void, NSSize) -> Id = cast(raw_msg());
                f(
                    msg_id(cls("NSImage"), "alloc"),
                    sel("initWithCGImage:size:"),
                    img,
                    NSMakeSize(fb.w as f64, fb.h as f64),
                )
            };
            if !nsimg.is_null() {
                let draw: unsafe extern "C" fn(Id, Sel, NSRect) = cast(raw_msg());
                draw(nsimg, sel("drawInRect:"), NSMakeRect(0.0, 0.0, fb.w as f64, fb.h as f64));
                msg_void(nsimg, "release");
            }
            CGImageRelease(img);
        }
        CGDataProviderRelease(provider);
        CGColorSpaceRelease(space);
    }

    static LAST_DRAG_EVENT: AtomicU64 = AtomicU64::new(0);

    unsafe extern "C" fn view_mouse_down(_this: Id, _: Sel, ev: Id) {
        msg_void(ev, "retain");
        let prev = LAST_DRAG_EVENT.swap(ev as usize as u64, Ordering::Relaxed);
        if prev != 0 {
            msg_void(prev as usize as Id, "release");
        }
        let (x, y) = mouse_xy(ev);
        push_event(Event::MouseDown(x, y));
    }
    unsafe extern "C" fn view_mouse_up(_this: Id, _: Sel, ev: Id) {
        let (x, y) = mouse_xy(ev);
        push_event(Event::MouseUp(x, y));
    }
    unsafe extern "C" fn view_mouse_moved(_this: Id, _: Sel, ev: Id) {
        let (x, y) = mouse_xy(ev);
        push_event(Event::MouseMove(x, y));
    }
    unsafe extern "C" fn view_scroll_wheel(_this: Id, _: Sel, ev: Id) {
        let dy = msg_f64(ev, "scrollingDeltaY");
        let precise = msg_u8(ev, "hasPreciseScrollingDeltas") != 0;
        let amount = if precise { dy / 24.0 } else { dy / 3.0 };
        push_event(Event::MouseWheel(0.0, amount as f32));
    }

    fn nsstring_first_char(s: Id) -> Option<char> {
        if s.is_null() {
            return None;
        }
        let len = msg_usize(s, "length");
        if len == 0 {
            return None;
        }
        unsafe {
            let f: unsafe extern "C" fn(Id, Sel, usize) -> u16 = cast(raw_msg());
            let u0 = f(s, sel("characterAtIndex:"), 0);
            if (0xD800..=0xDBFF).contains(&u0) && len > 1 {
                let u1 = f(s, sel("characterAtIndex:"), 1);
                String::from_utf16(&[u0, u1]).ok().and_then(|t| t.chars().next())
            } else {
                char::from_u32(u0 as u32)
            }
        }
    }

    unsafe extern "C" fn view_key_down(_this: Id, _: Sel, ev: Id) {
        let code = msg_u16(ev, "keyCode");
        let flags = msg_usize(ev, "modifierFlags");
        let shift = flags & (1 << 17) != 0;
        let ctrl = flags & (1 << 18) != 0 || flags & (1 << 20) != 0; // Ctrl or Cmd
        let alt = flags & (1 << 19) != 0;
        let key = match code {
            126 => Some(Key::Up),
            125 => Some(Key::Down),
            123 => Some(Key::Left),
            124 => Some(Key::Right),
            116 => Some(Key::PageUp),
            121 => Some(Key::PageDown),
            115 => Some(Key::Home),
            119 => Some(Key::End),
            53 => Some(Key::Escape),
            49 => Some(Key::Space),
            51 => Some(Key::Backspace),
            48 => Some(Key::Tab),
            117 => Some(Key::Delete),
            36 | 76 => Some(Key::Return),
            96 => Some(Key::F5),
            _ => {
                if ctrl {
                    // Shortcuts (Cmd+R, Cmd+Q, Cmd+V, etc.) via physical key letter.
                    let s = msg_id(ev, "charactersIgnoringModifiers");
                    nsstring_first_char(s).map(|c| Key::Char(c.to_ascii_lowercase()))
                } else {
                    let s = msg_id(ev, "characters");
                    nsstring_first_char(s)
                        .filter(|c| !c.is_control() && *c != ' ')
                        .map(Key::Char)
                }
            }
        };
        if let Some(key) = key {
            push_event(Event::Key { key, ctrl, alt, shift });
        }
    }

    unsafe extern "C" fn window_should_close(_this: Id, _: Sel, _win: Id) -> u8 {
        push_event(Event::Close);
        0
    }
    unsafe extern "C" fn app_should_terminate(_this: Id, _: Sel, _app: Id) -> usize {
        push_event(Event::Close);
        0 // NSTerminateCancel
    }

    fn add_method(cls: Id, name: &str, f: *const c_void, types: *const c_char) {
        unsafe {
            class_addMethod(cls, sel(name), f, types);
        }
    }

    pub struct Window {
        app: Id,
        window: Id,
        view: Id,
        mode: Id,
        arrow: Id,
        hand: Id,
        ibeam: Id,
        sides: Id,
        cursor_state: CursorShape,
    }

    impl Window {
        pub fn new(title: &str, width: u32, height: u32) -> Result<Self, String> {
            unsafe {
                static INIT: Once = Once::new();
                INIT.call_once(|| {
                    #[allow(non_snake_case)]
                    let NSObject = cls("NSObject");
                    let delegate_cls = objc_allocateClassPair(
                        NSObject,
                        c"AsteroidDelegate".as_ptr(),
                        0,
                    );
                    add_method(
                        delegate_cls,
                        "windowShouldClose:",
                        window_should_close as unsafe extern "C" fn(Id, Sel, Id) -> u8
                            as *const c_void,
                        c"c@:@".as_ptr(),
                    );
                    add_method(
                        delegate_cls,
                        "applicationShouldTerminate:",
                        app_should_terminate as unsafe extern "C" fn(Id, Sel, Id) -> usize
                            as *const c_void,
                        c"Q@:@".as_ptr(),
                    );
                    objc_registerClassPair(delegate_cls);

                    let view_cls =
                        objc_allocateClassPair(cls("NSView"), c"AsteroidView".as_ptr(), 0);
                    add_method(
                        view_cls,
                        "isFlipped",
                        view_is_flipped as unsafe extern "C" fn(Id, Sel) -> u8 as *const c_void,
                        c"c@:".as_ptr(),
                    );
                    add_method(
                        view_cls,
                        "acceptsFirstResponder",
                        view_accepts_first as unsafe extern "C" fn(Id, Sel) -> u8
                            as *const c_void,
                        c"c@:".as_ptr(),
                    );
                    add_method(
                        view_cls,
                        "setFrameSize:",
                        view_set_frame_size as unsafe extern "C" fn(Id, Sel, NSSize)
                            as *const c_void,
                        c"v@:{NSSize=dd}".as_ptr(),
                    );
                    add_method(
                        view_cls,
                        "drawRect:",
                        view_draw_rect as unsafe extern "C" fn(Id, Sel, NSRect)
                            as *const c_void,
                        c"v@:{NSRect}".as_ptr(),
                    );
                    add_method(
                        view_cls,
                        "mouseDown:",
                        view_mouse_down as unsafe extern "C" fn(Id, Sel, Id) as *const c_void,
                        c"v@:@".as_ptr(),
                    );
                    add_method(
                        view_cls,
                        "mouseUp:",
                        view_mouse_up as unsafe extern "C" fn(Id, Sel, Id) as *const c_void,
                        c"v@:@".as_ptr(),
                    );
                    add_method(
                        view_cls,
                        "mouseMoved:",
                        view_mouse_moved as unsafe extern "C" fn(Id, Sel, Id) as *const c_void,
                        c"v@:@".as_ptr(),
                    );
                    add_method(
                        view_cls,
                        "scrollWheel:",
                        view_scroll_wheel as unsafe extern "C" fn(Id, Sel, Id)
                            as *const c_void,
                        c"v@:@".as_ptr(),
                    );
                    add_method(
                        view_cls,
                        "keyDown:",
                        view_key_down as unsafe extern "C" fn(Id, Sel, Id) as *const c_void,
                        c"v@:@".as_ptr(),
                    );
                    objc_registerClassPair(view_cls);
                });

                let pool = pool_new();
                let app = msg_id(cls("NSApplication"), "sharedApplication");
                msg_void_usize(app, "setActivationPolicy:", 0); // Regular
                msg_void(app, "finishLaunching");
                msg_void_u8(app, "activateIgnoringOtherApps:", 1);

                let rect = NSMakeRect(0.0, 0.0, width as f64, height as f64);
                let win_alloc = msg_id(cls("NSWindow"), "alloc");
                let window = msg_init_window(win_alloc, rect);
                if window.is_null() {
                    msg_void(pool, "drain");
                    return Err("No se pudo crear la ventana NSWindow".into());
                }
                let view_cls = cls("AsteroidView");
                let view = msg_id(view_cls, "alloc");
                let view = {
                    let f: unsafe extern "C" fn(Id, Sel, NSRect) -> Id = cast(raw_msg());
                    f(view, sel("initWithFrame:"), rect)
                };
                msg_void_id(window, "setContentView:", view);
                msg_void_u8(window, "setHasShadow:", 1);
                msg_void_u8(window, "setAcceptsMouseMovedEvents:", 1);
                msg_void_nssize(
                    window,
                    "setContentMinSize:",
                    NSMakeSize(620.0, 400.0),
                );

                let delegate_cls = cls("AsteroidDelegate");
                let delegate = msg_id(msg_id(delegate_cls, "alloc"), "init");
                msg_void_id(window, "setDelegate:", delegate);
                msg_void_id(app, "setDelegate:", delegate);

                msg_void_id(window, "setTitle:", nsstr(title));
                msg_void_id(window, "makeKeyAndOrderFront:", ptr::null_mut());
                msg_void_u8(view, "setNeedsDisplay:", 1);

                HEIGHT_PTS.store((height as f64).to_bits(), Ordering::Relaxed);
                WIDTH_PTS.store((width as f64).to_bits(), Ordering::Relaxed);
                let _ = FRAME.set(Mutex::new(FrameBuf {
                    pixels: Vec::new(),
                    w: width,
                    h: height,
                }));

                let mode = nsstr("NSDefaultRunLoopMode");
                // Keep mode and cursor handles alive for the lifetime of the process.
                msg_void(mode, "retain");
                let arrow = msg_id(cls("NSCursor"), "arrowCursor");
                let hand = msg_id(cls("NSCursor"), "pointingHandCursor");
                let ibeam = msg_id(cls("NSCursor"), "IBeamCursor");
                let sides = msg_id(cls("NSCursor"), "resizeLeftRightCursor");
                msg_void(arrow, "retain");
                msg_void(hand, "retain");
                msg_void(ibeam, "retain");
                msg_void(sides, "retain");

                msg_void(pool, "drain");
                let _ = c_long::MAX;
                Ok(Self {
                    app,
                    window,
                    view,
                    mode,
                    arrow,
                    hand,
                    ibeam,
                    sides,
                    cursor_state: CursorShape::Arrow,
                })
            }
        }

        pub fn size(&self) -> (u32, u32) {
            let h = f64::from_bits(HEIGHT_PTS.load(Ordering::Relaxed)).max(1.0) as u32;
            let w = f64::from_bits(WIDTH_PTS.load(Ordering::Relaxed)).max(1.0) as u32;
            (w.max(1), h.max(1))
        }

        pub fn update(&mut self, pixels: &[u32], width: u32, height: u32) {
            if width == 0 || height == 0 || pixels.len() < (width * height) as usize {
                return;
            }
            let pool = pool_new();
            if let Some(frame) = FRAME.get() {
                let mut fb = frame.lock().unwrap();
                fb.w = width;
                fb.h = height;
                fb.pixels.clear();
                fb.pixels.extend_from_slice(&pixels[..(width * height) as usize]);
            }
            msg_void_u8(self.view, "setNeedsDisplay:", 1);
            msg_void(self.view, "display");
            msg_void(self.window, "flushWindow");
            msg_void(pool, "drain");
        }

        pub fn set_title(&self, title: &str) {
            let pool = pool_new();
            msg_void_id(self.window, "setTitle:", nsstr(title));
            msg_void(pool, "drain");
        }

        pub fn set_cursor(&mut self, shape: CursorShape) {
            if self.cursor_state != shape {
                self.cursor_state = shape;
                let pool = pool_new();
                let cur = match shape {
                    CursorShape::Arrow => self.arrow,
                    CursorShape::Hand => self.hand,
                    CursorShape::IBeam => self.ibeam,
                    CursorShape::Sides => self.sides,
                };
                msg_void(cur, "set");
                msg_void(pool, "drain");
            }
        }

        pub fn get_clipboard(&self) -> Option<String> {
            let pool = pool_new();
            let pb = msg_id(cls("NSPasteboard"), "generalPasteboard");
            let utf8_type = nsstr("public.utf8-plain-text");
            let text = unsafe {
                let f: unsafe extern "C" fn(Id, Sel, Id) -> Id = cast(raw_msg());
                let val = f(pb, sel("stringForType:"), utf8_type);
                if val.is_null() {
                    None
                } else {
                    let g: unsafe extern "C" fn(Id, Sel) -> *const c_char = cast(raw_msg());
                    let c = g(val, sel("UTF8String"));
                    if c.is_null() {
                        None
                    } else {
                        std::ffi::CStr::from_ptr(c).to_str().ok().map(|s| s.to_owned())
                    }
                }
            };
            msg_void(utf8_type, "release");
            msg_void(pool, "drain");
            text.or_else(|| FALLBACK_CLIP.lock().ok().map(|s| s.clone()))
        }

        pub fn set_clipboard(&self, text: &str) {
            if let Ok(mut fb) = FALLBACK_CLIP.lock() {
                *fb = text.to_owned();
            }
            let pool = pool_new();
            let pb = msg_id(cls("NSPasteboard"), "generalPasteboard");
            msg_usize(pb, "clearContents");
            let utf8_type = nsstr("public.utf8-plain-text");
            let val = nsstr(text);
            unsafe {
                let f: unsafe extern "C" fn(Id, Sel, Id, Id) -> u8 = cast(raw_msg());
                f(pb, sel("setString:forType:"), val, utf8_type);
            }
            msg_void(utf8_type, "release");
            msg_void(val, "release");
            msg_void(pool, "drain");
        }

        pub fn minimize(&self) {
            let pool = pool_new();
            msg_void_id(self.window, "miniaturize:", ptr::null_mut());
            msg_void(pool, "drain");
        }

        pub fn toggle_maximize(&self) {
            let pool = pool_new();
            msg_void_id(self.window, "zoom:", ptr::null_mut());
            msg_void(pool, "drain");
        }

        pub fn is_maximized(&self) -> bool {
            msg_u8(self.window, "isZoomed") != 0
        }

        pub fn start_drag(&self) {
            let ev = LAST_DRAG_EVENT.load(Ordering::Relaxed) as usize as Id;
            if !ev.is_null() {
                let pool = pool_new();
                unsafe {
                    let f: unsafe extern "C" fn(Id, Sel, Id) = cast(raw_msg());
                    f(self.window, sel("performWindowDragWithEvent:"), ev);
                }
                msg_void(pool, "drain");
            }
        }

        pub fn close(&self) {
            let pool = pool_new();
            msg_void_id(self.window, "performClose:", ptr::null_mut());
            msg_void(pool, "drain");
        }

        fn pump(&mut self, until_date: Id) {
            let pool = pool_new();
            loop {
                let ev = msg_next_event(self.app, usize::MAX, until_date, self.mode, 1);
                if ev.is_null() {
                    break;
                }
                unsafe {
                    let f: unsafe extern "C" fn(Id, Sel, Id) = cast(raw_msg());
                    f(self.app, sel("sendEvent:"), ev);
                }
            }
            msg_void(pool, "drain");
        }

        pub fn poll(&mut self) -> Vec<Event> {
            let past = msg_id(cls("NSDate"), "distantPast");
            self.pump(past);
            EVENTS.with(|q| q.borrow_mut().drain(..).collect())
        }

        pub fn wait(&mut self, timeout_ms: u64) {
            let pool = pool_new();
            unsafe {
                let secs = (timeout_ms.min(50) as f64) / 1000.0;
                let f: unsafe extern "C" fn(Id, Sel, f64) -> Id = cast(raw_msg());
                let date = f(
                    cls("NSDate"),
                    sel("dateWithTimeIntervalSinceNow:"),
                    secs.max(0.001),
                );
                let ev = msg_next_event(self.app, usize::MAX, date, self.mode, 1);
                if !ev.is_null() {
                    let g: unsafe extern "C" fn(Id, Sel, Id) = cast(raw_msg());
                    g(self.app, sel("sendEvent:"), ev);
                }
            }
            msg_void(pool, "drain");
        }
    }

    impl Drop for Window {
        fn drop(&mut self) {
            CLOSED.store(true, Ordering::Relaxed);
            let pool = pool_new();
            msg_void_u8(self.view, "setNeedsDisplay:", 0);
            msg_void(pool, "drain");
        }
    }
}

/// Necesita pantalla, así que se pasa a mano: `cargo test -- --ignored copied`.
#[cfg(all(test, target_os = "linux"))]
#[test]
#[ignore]
fn what_is_copied_reaches_another_window() {
    let long = "ñandú 🙂 ".repeat(100_000);
    let mut a = Window::new("a", 100, 100).unwrap();
    for text in ["Hola, ¿qué tal?\nDos líneas", long.as_str()] {
        a.set_clipboard(text);
        let other = std::thread::spawn(|| Window::new("b", 100, 100).unwrap().get_clipboard());
        while !other.is_finished() { a.poll(); a.wait(5); }
        assert!(other.join().unwrap().as_deref() == Some(text));
    }
}
