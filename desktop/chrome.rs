//! Software chrome: pill tab bar (top) + borderless window controls +
//! circular menu button + address pill + slide-out drawer.
//!
//! - Top tab bar (`y = 0..38`): pill-shaped tabs (`TAB_BAR_H`), `+` pill and,
//!   at the far right, software-drawn minimize / maximize-restore / close
//!   buttons (window actions executed through native OS APIs by `main`).
//! - Menu button and address pill mirror `WebActivity.java` shifted down
//!   below the tab bar (`BTN_Y = ADDR_Y = 44`, `TOP_PAD = 80`):
//! - `control` button: `30x30` at `(10, 6)`, white OVAL, `1px` stroke
//!   `0x18000000`, elevation `6dp`, `ic_menu` (`16x16` centered, stroke `2.3`
//!   round caps, ink `#202833`).
//! - Clicking toggles the left drawer (`menuColor` white, width `menuOffset`,
//!   padding `(12, 22, 12, 0)`, rows `Inicio` and `Ajustes` of `58px` height and
//!   `17px` text, footer `Nueva pestaña` blue pill `#1762df` + `ic_tabs` circle).
//! - Content (`page`) slides right by `menuOffset`, gains rounded corners
//!   `24 * fraction` (below the tab bar) and is covered by a `0x16000000` scrim (click to close).

use crate::fonts::{FontBook, FontKey};
use crate::paint::Canvas;
use std::time::{Duration, Instant};
use tiny_skia::{Path, PathBuilder};

pub const HOME_URL: &str = "about:inicio";
pub const SETTINGS_URL: &str = "about:ajustes";
pub const ADDRESS_HINT: &str = "Buscar o escribir una dirección";

/// Height of the top pill tab bar (also the window drag strip).
pub const TAB_BAR_H: f32 = 38.0;
/// `document` top padding: 6 + 30 + 6 + `TAB_BAR_H` so page content
/// starts below both the tab bar and the floating button/address pill.
pub const TOP_PAD: f32 = 42.0 + TAB_BAR_H;
/// `document` bottom padding in Android (`dp(86)`).
pub const BOTTOM_PAD: f32 = 86.0;

const BTN_X: f32 = 10.0;
const BTN_Y: f32 = 6.0 + TAB_BAR_H;
const BTN_SIZE: f32 = 30.0;
const BTN_ICON: f32 = 16.0;
/// Back, forward, star and reload, between the menu button and the address.
const TOOL_X: f32 = 44.0;
const TOOL_STEP: f32 = 34.0;
const TOOLS: [MenuAction; 4] = [MenuAction::Back, MenuAction::Forward, MenuAction::Star, MenuAction::Reload];
/// Bookmark rows of the drawer.
const MARK_H: f32 = 40.0;
const MARKS_TOP: f32 = MENU_TOP + 2.0 * ROW_H + 34.0;

const MENU_TOP: f32 = 22.0 + TAB_BAR_H;
const MENU_SIDE: f32 = 12.0;
const ROW_H: f32 = 58.0;

const TAB_ROW_H: f32 = 56.0;
const TABS_LIST_TOP: f32 = 76.0 + TAB_BAR_H;

// Top pill tab bar + window control geometry.
const TAB_PILL_H: f32 = 28.0;
const TAB_PILL_Y: f32 = (TAB_BAR_H - TAB_PILL_H) * 0.5;
const TAB_PILL_R: f32 = TAB_PILL_H * 0.5;
const TAB_PILL_MAX_W: f32 = 210.0;
const TAB_PILL_MIN_W: f32 = 28.0;
const TAB_GAP: f32 = 6.0;
const PLUS_PILL_W: f32 = 34.0;
const WIN_BTN_W: f32 = 46.0;

const INK: u32 = 0xff20_2833;
const BLUE: u32 = 0xff17_62df;
const BORDER: u32 = 0x1800_0000;
const SCRIM: u32 = 0x1600_0000;
const HINT_INK: u32 = 0xff61_6975;
pub const SELECTION_BG: u32 = 0x3317_62df;

// Address pill: same behavior as in `WebActivity.java`, but much smaller
// (30 px high next to a 30 px button) to leave the room to the page.
const ADDR_X: f32 = TOOL_X + 4.0 * TOOL_STEP + 2.0;
const ADDR_Y: f32 = 6.0 + TAB_BAR_H;
const ADDR_H: f32 = 30.0;
const ADDR_RIGHT: f32 = 10.0;
const ADDR_PAD: f32 = 14.0;
const ADDR_RADIUS: f32 = 15.0;
const MAX_ADDR_LEN: usize = 8192;

const ANIM_MS: f32 = 260.0;

const INICIO_HTML: &str = include_str!("../asteroid-apps/navegador/inicio.html");
const AJUSTES_HTML: &str = concat!(
    "<!doctype html><html lang=\"es\"><head><meta charset=\"utf-8\"><title>Ajustes</title>",
    "<style>",
    "body{font-family:sans-serif;background:#f5f8fc;color:#233750;margin:0;padding:24px}",
    "h1{color:#173d79;font-size:24px;margin:0 0 12px 0}",
    "h2{color:#173d79;font-size:18px;margin:20px 0 8px 0}",
    "p,li{font-size:15px}ul{padding-left:22px}li{margin:4px 0}",
    "code{font-family:monospace;background:#e4ecf8;color:#173d79;padding:2px 5px;border-radius:4px}",
    "</style></head><body>",
    "<h1>Ajustes de escritorio</h1>",
    "<p>Motor propio <b>ASTEROID</b> · «No copiamos, interpretamos». Interfaz 100% Rust por software, sin widgets nativos.</p>",
    "<h2>Ventana sin bordes y barra de pestañas</h2>",
    "<ul>",
    "<li>La ventana no tiene barra de título nativa: las pestañas son píldoras en la fila superior.</li>",
    "<li>Haz clic en una píldora para cambiar de pestaña, en su <code>×</code> para cerrarla o en la píldora <code>+</code> para abrir una nueva.</li>",
    "<li>Arrastra desde la zona vacía de la barra de pestañas para mover la ventana; doble clic en esa zona maximiza o restaura.</li>",
    "<li>Arrastra cualquier borde o esquina de la ventana para redimensionarla.</li>",
    "<li>A la derecha del todo están minimizar, maximizar/restaurar y cerrar, dibujados por software y ejecutados con la API del sistema.</li>",
    "</ul>",
    "<h2>Menú lateral</h2>",
    "<ul>",
    "<li>Botón circular bajo la barra de pestañas: abre o cierra este menú (igual que en Toby nav para Android).</li>",
    "<li>Arrastra su borde derecho para hacerlo más ancho o más estrecho.</li>",
    "<li><b>Inicio</b> abre la página local <code>about:inicio</code>.</li>",
    "<li><b>Nueva pestaña</b> abre otra pestaña en memoria; también puedes usar <code>+</code> arriba, <code>Ctrl+T</code> o el botón circular de puntos para la lista «Pestañas».</li>",
    "</ul>",
    "<h2>Píldora de dirección</h2>",
    "<ul>",
    "<li>Haz clic en la píldora blanca de arriba o pulsa <code>Ctrl+L</code> para enfocarla (se selecciona todo el texto).</li>",
    "<li>Escribe una URL (<code>https://…</code>), un dominio (<code>wikipedia.org</code>, se añade <code>https://</code>) o palabras para buscar en DuckDuckGo, y pulsa <code>Enter</code>.</li>",
    "<li><code>Ctrl+A</code>, <code>Ctrl+C</code>, <code>Ctrl+X</code>, <code>Ctrl+V</code>, flechas, Inicio / Fin y <code>Esc</code> funcionan como en un campo de texto.</li>",
    "</ul>",
    "<h2>Atajos</h2>",
    "<ul>",
    "<li>Rueda del ratón, flechas arriba/abajo, Re Pág / Av Pág, Espacio / Mayús+Espacio, Inicio / Fin: desplazamiento.</li>",
    "<li>Clic sobre un enlace: abrirlo (el cursor cambia a mano).</li>",
    "<li><code>Ctrl+L</code> o clic en la píldora: escribir dirección o búsqueda.</li>",
    "<li><code>Ctrl+T</code>: nueva pestaña. <code>Ctrl+W</code>: cerrar pestaña actual. <code>Ctrl+Tab</code> / <code>Ctrl+Mayús+Tab</code>: cambiar de pestaña.</li>",
    "<li><code>Alt+Izquierda</code> o <code>Retroceso</code>: volver atrás.</li>",
    "<li><code>F5</code> o <code>Ctrl+R</code>: recargar la página.</li>",
    "<li><code>Esc</code>: cerrar la lista de pestañas o cerrar el menú.</li>",
    "<li><code>Ctrl+Q</code>: salir.</li>",
    "</ul>",
    "</body></html>"
);

pub fn is_local_about(url: &str) -> bool {
    url == HOME_URL || url == SETTINGS_URL
}

pub fn local_about_html(url: &str) -> Option<&'static str> {
    match url {
        HOME_URL => Some(INICIO_HTML),
        SETTINGS_URL => Some(AJUSTES_HTML),
        _ => None,
    }
}

const DRAWER_W: f32 = 240.0;
const DRAWER_MIN_W: f32 = 200.0;
/// Page strip that always stays visible beside the open drawer.
const DRAWER_REST: f32 = 90.0;
/// Half width of the strip that grabs the drawer edge.
const DRAWER_GRIP: f32 = 5.0;

thread_local! {
    /// Width chosen by dragging the edge (the whole UI runs in one thread).
    static DRAWER: std::cell::Cell<f32> = const { std::cell::Cell::new(DRAWER_W) };
}

/// The drawer edge follows the mouse, within the limits of `menu_offset`.
pub fn resize_drawer(x: f32, win_w: f32) {
    DRAWER.set(x.max(DRAWER_MIN_W).min((win_w - DRAWER_REST).max(DRAWER_MIN_W)));
}

pub fn menu_offset(win_w: f32) -> f32 {
    DRAWER.get().min(win_w - DRAWER_REST).max(0.0)
}

pub fn content_x_offset(progress: f32, win_w: f32) -> f32 {
    menu_offset(win_w) * progress.clamp(0.0, 1.0)
}

fn decelerate(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t) * (1.0 - t)
}

pub struct MenuUi {
    pub open: bool,
    pub progress: f32,
    pub tabs_view: bool,
    pub dirty: bool,
    /// The drawer edge is being dragged.
    pub resizing: bool,
    anim_from: f32,
    anim_start: Option<Instant>,
}

impl MenuUi {
    pub fn new() -> Self {
        Self {
            open: false,
            progress: 0.0,
            tabs_view: false,
            dirty: true,
            resizing: false,
            anim_from: 0.0,
            anim_start: None,
        }
    }

    fn start_animation(&mut self) {
        self.anim_from = self.progress;
        self.anim_start = Some(Instant::now());
        self.dirty = true;
    }

    pub fn toggle(&mut self) {
        self.open = !self.open;
        self.tabs_view = false;
        self.start_animation();
    }

    pub fn close(&mut self) {
        self.tabs_view = false;
        if self.open || self.progress > 0.0 {
            self.open = false;
            self.start_animation();
        }
    }

    pub fn toggle_tabs_view(&mut self) {
        self.tabs_view = !self.tabs_view;
        self.dirty = true;
    }

    pub fn hide_tabs_view(&mut self) {
        if self.tabs_view {
            self.tabs_view = false;
            self.dirty = true;
        }
    }

    pub fn is_active(&self) -> bool {
        self.open || self.progress > 0.0
    }

    pub fn animating(&self) -> bool {
        self.anim_start.is_some()
    }

    pub fn tick(&mut self) {
        let Some(start) = self.anim_start else {
            return;
        };
        let target = if self.open { 1.0 } else { 0.0 };
        let elapsed = start.elapsed().as_secs_f32() * 1000.0;
        if elapsed >= ANIM_MS {
            self.progress = target;
            self.anim_start = None;
        } else {
            let k = decelerate(elapsed / ANIM_MS);
            self.progress = self.anim_from + (target - self.anim_from) * k;
        }
        self.dirty = true;
    }
}

type Rect4 = (f32, f32, f32, f32);

#[inline]
fn inside(r: Rect4, x: f32, y: f32) -> bool {
    r.2 > 0.0 && r.3 > 0.0 && x >= r.0 && x <= r.0 + r.2 && y >= r.1 && y <= r.1 + r.3
}

fn row_rect(win_w: f32, index: usize) -> Rect4 {
    let drawer_w = menu_offset(win_w);
    (
        MENU_SIDE,
        MENU_TOP + index as f32 * ROW_H,
        (drawer_w - 2.0 * MENU_SIDE).max(0.0),
        ROW_H,
    )
}

fn footer_rects(win_w: f32, win_h: f32) -> (Rect4, Rect4) {
    let drawer_w = menu_offset(win_w);
    let left = 16.0;
    let right = (drawer_w - 16.0).max(left);
    let y = (win_h - 64.0).max(0.0);
    let tb_x = (right - 52.0).max(left);
    let pill_w = (tb_x - 10.0 - left).max(0.0);
    ((left, y, pill_w, 52.0), (tb_x, y, 52.0, 52.0))
}

fn tabs_close_rect(win_w: f32) -> Rect4 {
    let drawer_w = menu_offset(win_w);
    (drawer_w - 12.0 - 72.0, MENU_TOP + 6.0, 72.0, 36.0)
}

fn tabs_list_bottom(win_h: f32) -> f32 {
    ((win_h - 64.0) - 8.0).max(TABS_LIST_TOP)
}

pub fn in_button(x: f32, y: f32, progress: f32, win_w: f32) -> bool {
    let dx = content_x_offset(progress, win_w);
    let cx = dx + BTN_X + BTN_SIZE * 0.5;
    let cy = BTN_Y + BTN_SIZE * 0.5;
    let r = BTN_SIZE * 0.5 + 2.0;
    (x - cx) * (x - cx) + (y - cy) * (y - cy) <= r * r
}

pub fn address_rect(win_w: f32, progress: f32) -> Rect4 {
    let dx = content_x_offset(progress, win_w);
    (
        dx + ADDR_X,
        ADDR_Y,
        (win_w - dx - ADDR_X - ADDR_RIGHT).max(0.0),
        ADDR_H,
    )
}

#[inline]
fn in_round_rect(r: Rect4, x: f32, y: f32, rad: f32) -> bool {
    if !inside(r, x, y) {
        return false;
    }
    let rad = rad.min(r.2 * 0.5).min(r.3 * 0.5);
    let cx = x.clamp(r.0 + rad, r.0 + r.2 - rad);
    let cy = y.clamp(r.1 + rad, r.1 + r.3 - rad);
    (x - cx) * (x - cx) + (y - cy) * (y - cy) <= rad * rad
}

pub fn in_address(x: f32, y: f32, progress: f32, win_w: f32) -> bool {
    in_round_rect(address_rect(win_w, progress), x, y, ADDR_RADIUS)
}

pub fn address_font_key() -> FontKey {
    FontKey::new(13.0, false, false, false)
}

/// Android `Uri.encode`: leaves `[a-zA-Z0-9_-!.~'()]` intact and percent-encodes
/// everything else as UTF-8 `%XX` (spaces become `%20`).
pub fn uri_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.as_bytes() {
        let ok = b.is_ascii_alphanumeric() || matches!(*b, b'_' | b'-' | b'!' | b'.' | b'~' | b'\'' | b'(' | b')');
        if ok {
            out.push(*b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

/// Mirrors the `OnEditorActionListener` (`IME_ACTION_GO`) of `address` in
/// `WebActivity.java`: returns the URL to visit on Enter, or `None` if empty.
/// Also accepts the local `about:` pages of this shell and `data:` URLs.
pub fn address_submit_target(raw: &str) -> Option<String> {
    let mut text = raw.trim().to_owned();
    if text.is_empty() {
        return None;
    }
    let direct = text.starts_with("https://")
        || text.starts_with("http://")
        || is_local_about(&text)
        || text.starts_with("data:");
    if !direct {
        text = if text.contains('.') && !text.contains(' ') && !text.contains("://") {
            format!("https://{text}")
        } else {
            format!("https://html.duckduckgo.com/html/?q={}", uri_encode(&text))
        };
    }
    if text.len() > MAX_ADDR_LEN {
        return None;
    }
    Some(text)
}

fn prev_char_boundary(text: &str, pos: usize) -> usize {
    let mut p = pos.saturating_sub(1).min(text.len());
    while p > 0 && !text.is_char_boundary(p) {
        p -= 1;
    }
    p
}

fn next_char_boundary(text: &str, pos: usize) -> usize {
    let mut p = (pos + 1).min(text.len());
    while p < text.len() && !text.is_char_boundary(p) {
        p += 1;
    }
    p
}

fn prev_word_boundary(text: &str, pos: usize) -> usize {
    let mut p = pos.min(text.len());
    while p > 0 {
        let q = prev_char_boundary(text, p);
        let ch = text[q..p].chars().next().unwrap_or(' ');
        if ch.is_alphanumeric() {
            break;
        }
        p = q;
    }
    while p > 0 {
        let q = prev_char_boundary(text, p);
        let ch = text[q..p].chars().next().unwrap_or(' ');
        if !ch.is_alphanumeric() {
            break;
        }
        p = q;
    }
    p
}

fn next_word_boundary(text: &str, pos: usize) -> usize {
    let mut p = pos.min(text.len());
    while p < text.len() {
        let q = next_char_boundary(text, p);
        let ch = text[p..q].chars().next().unwrap_or(' ');
        p = q;
        if ch.is_alphanumeric() {
            break;
        }
    }
    while p < text.len() {
        let q = next_char_boundary(text, p);
        let ch = text[p..q].chars().next().unwrap_or(' ');
        if !ch.is_alphanumeric() {
            break;
        }
        p = q;
    }
    p
}

#[derive(Clone)]
/// Software-rendered single-line address field state (mirrors `EditText address`
/// behavior: select-all on focus, UTF-8 safe editing, caret/selection).
pub struct AddressUi {
    pub text: String,
    pub caret: usize,
    pub anchor: usize,
    pub focused: bool,
    pub dragging: bool,
    pub scroll_x: f32,
    /// Máximo de bytes, y si admite saltos de línea.
    pub limit: usize,
    pub multiline: bool,
    blink_at: Instant,
    blink_on: bool,
}

impl AddressUi {
    pub fn new() -> Self {
        Self {
            text: String::new(),
            caret: 0,
            anchor: 0,
            focused: false,
            dragging: false,
            scroll_x: 0.0,
            limit: MAX_ADDR_LEN,
            multiline: false,
            blink_at: Instant::now(),
            blink_on: true,
        }
    }

    /// Android `load()` / line 610: `HOME.equals(url) ? "" : url`.
    pub fn display_for_url(url: &str) -> String {
        if url.is_empty() || url == HOME_URL {
            String::new()
        } else {
            url.to_owned()
        }
    }

    pub fn set_url_display(&mut self, url: &str) {
        self.text = Self::display_for_url(url);
        self.caret = self.text.len();
        self.anchor = self.caret;
        self.scroll_x = 0.0;
        self.dragging = false;
    }

    pub fn unfocus(&mut self) {
        self.focused = false;
        self.dragging = false;
        self.anchor = self.caret;
        self.scroll_x = 0.0;
        self.blink_on = true;
    }

    pub fn focus_select_all(&mut self) {
        self.focused = true;
        self.dragging = false;
        self.anchor = 0;
        self.caret = self.text.len();
        self.scroll_x = 0.0;
        self.reset_blink();
    }

    pub fn reset_blink(&mut self) {
        self.blink_on = true;
        self.blink_at = Instant::now();
    }

    pub fn caret_shown(&self) -> bool {
        self.focused && self.blink_on
    }

    pub fn needs_caret_tick(&self) -> bool {
        self.focused && self.blink_at.elapsed() >= Duration::from_millis(530)
    }

    pub fn tick_caret(&mut self) -> bool {
        if self.needs_caret_tick() {
            self.blink_on = !self.blink_on;
            self.blink_at = Instant::now();
            return true;
        }
        false
    }

    pub fn selection(&self) -> Option<(usize, usize)> {
        if self.focused && self.anchor != self.caret {
            Some((self.anchor.min(self.caret), self.anchor.max(self.caret)))
        } else {
            None
        }
    }

    pub fn selected_text(&self) -> Option<String> {
        self.selection().map(|(a, b)| self.text[a..b].to_owned())
    }

    pub fn delete_selection(&mut self) -> bool {
        if let Some((a, b)) = self.selection() {
            self.text.replace_range(a..b, "");
            self.caret = a;
            self.anchor = a;
            true
        } else {
            false
        }
    }

    pub fn insert_char(&mut self, c: char) -> bool {
        if c.is_control() && !(self.multiline && c == '\n') || (self.text.len() + c.len_utf8()) > self.limit {
            return false;
        }
        self.delete_selection();
        self.text.insert(self.caret, c);
        self.caret += c.len_utf8();
        self.anchor = self.caret;
        self.reset_blink();
        true
    }

    pub fn insert_str(&mut self, s: &str) -> bool {
        let clean: String = s.chars().filter(|c| !c.is_control() || self.multiline && *c == '\n').collect();
        if clean.is_empty() {
            return false;
        }
        self.delete_selection();
        let mut added = 0usize;
        for ch in clean.chars() {
            if self.text.len() + ch.len_utf8() > self.limit {
                break;
            }
            self.text.insert(self.caret, ch);
            self.caret += ch.len_utf8();
            added += 1;
        }
        self.anchor = self.caret;
        self.reset_blink();
        added > 0
    }

    pub fn backspace(&mut self, ctrl: bool) -> bool {
        if self.selection().is_some() {
            self.delete_selection();
            self.reset_blink();
            return true;
        }
        if self.caret == 0 {
            return false;
        }
        let target = if ctrl {
            prev_word_boundary(&self.text, self.caret)
        } else {
            prev_char_boundary(&self.text, self.caret)
        };
        self.text.drain(target..self.caret);
        self.caret = target;
        self.anchor = target;
        self.reset_blink();
        true
    }

    pub fn delete_forward(&mut self, ctrl: bool) -> bool {
        if self.selection().is_some() {
            self.delete_selection();
            self.reset_blink();
            return true;
        }
        if self.caret >= self.text.len() {
            return false;
        }
        let target = if ctrl {
            next_word_boundary(&self.text, self.caret)
        } else {
            next_char_boundary(&self.text, self.caret)
        };
        self.text.drain(self.caret..target);
        self.anchor = self.caret;
        self.reset_blink();
        true
    }

    pub fn move_left(&mut self, shift: bool) {
        if !shift {
            if let Some((a, _)) = self.selection() {
                self.caret = a;
            } else {
                self.caret = prev_char_boundary(&self.text, self.caret);
            }
            self.anchor = self.caret;
        } else {
            self.caret = prev_char_boundary(&self.text, self.caret);
        }
        self.reset_blink();
    }

    pub fn move_right(&mut self, shift: bool) {
        if !shift {
            if let Some((_, b)) = self.selection() {
                self.caret = b;
            } else {
                self.caret = next_char_boundary(&self.text, self.caret);
            }
            self.anchor = self.caret;
        } else {
            self.caret = next_char_boundary(&self.text, self.caret);
        }
        self.reset_blink();
    }

    pub fn move_home(&mut self, shift: bool) {
        self.caret = 0;
        if !shift {
            self.anchor = 0;
        }
        self.reset_blink();
    }

    pub fn move_end(&mut self, shift: bool) {
        self.caret = self.text.len();
        if !shift {
            self.anchor = self.caret;
        }
        self.reset_blink();
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.text.len();
        self.reset_blink();
    }

    /// Maps a click x position (window coords) to a UTF-8 byte index in `text`.
    pub fn byte_index_at(&self, fonts: &FontBook, x: f32, win_w: f32, progress: f32) -> usize {
        let r = address_rect(win_w, progress);
        let tx = r.0 + ADDR_PAD;
        let target = x - tx + self.scroll_x;
        if target <= 0.0 {
            return 0;
        }
        let key = address_font_key();
        let mut acc = 0.0;
        for (i, ch) in self.text.char_indices() {
            let mut buf = [0u8; 4];
            let w = fonts.measure(key, ch.encode_utf8(&mut buf));
            if target < acc + w * 0.5 {
                return i;
            }
            acc += w;
        }
        self.text.len()
    }

    pub fn click_to_caret(
        &mut self,
        fonts: &FontBook,
        x: f32,
        win_w: f32,
        progress: f32,
        shift: bool,
    ) {
        let idx = self.byte_index_at(fonts, x, win_w, progress);
        self.caret = idx;
        if !shift {
            self.anchor = idx;
        }
        self.dragging = true;
        self.reset_blink();
    }

    pub fn ensure_caret_visible(&mut self, fonts: &FontBook, visible_w: f32) {
        if self.text.is_empty() || !self.focused {
            self.scroll_x = 0.0;
            return;
        }
        let key = address_font_key();
        let caret_x = fonts.measure(key, &self.text[..self.caret]);
        if caret_x - self.scroll_x < 0.0 {
            self.scroll_x = (caret_x - 4.0).max(0.0);
        } else if caret_x - self.scroll_x > visible_w - 4.0 {
            self.scroll_x = caret_x - (visible_w - 6.0).max(1.0);
        }
        let text_w = fonts.measure(key, &self.text);
        self.scroll_x = self.scroll_x.clamp(0.0, (text_w - visible_w + 8.0).max(0.0));
    }
}

fn byte_offset_for_x(fonts: &FontBook, key: FontKey, text: &str, target_x: f32) -> usize {
    if target_x <= 0.0 {
        return 0;
    }
    let mut acc = 0.0;
    let mut last = 0usize;
    for (i, ch) in text.char_indices() {
        if acc > target_x {
            break;
        }
        let mut buf = [0u8; 4];
        acc += fonts.measure(key, ch.encode_utf8(&mut buf));
        last = i;
    }
    last
}

/// Draws `EditText address` inside `content` (moves with `dx` like `control`):
/// white pill radius `15`, `1px` `0x18000000` stroke, elevation `6` shadow,
/// `14px` horizontal padding, `13px` ink `#202833`, hint `#616975`.
pub fn draw_address_pill(
    canvas: &mut Canvas,
    fonts: &FontBook,
    addr: &AddressUi,
    progress: f32,
    win_w: f32,
) {
    let r = address_rect(win_w, progress);
    if r.2 < 4.0 {
        return;
    }
    canvas.draw_shadow(
        r.0,
        r.1,
        r.2,
        r.3,
        ADDR_RADIUS,
        (0.0, 3.0, 6.0, 0x2e << 24),
    );
    canvas.draw_box_frame(
        r.0,
        r.1,
        r.2,
        r.3,
        ADDR_RADIUS,
        0xffff_ffff,
        [1.0; 4],
        BORDER,
        false,
    );

    let key = address_font_key();
    let lh = fonts.linespace(key);
    let line_top = r.1 + (r.3 - lh) * 0.5;
    let tx = r.0 + ADDR_PAD;
    let tw = (r.2 - 2.0 * ADDR_PAD).max(1.0);

    canvas.push_clip(r.0 + 1.0, r.1, (r.2 - 2.0).max(0.0), r.3, ADDR_RADIUS - 1.0);
    canvas.push_clip(tx, r.1, tw, r.3, 0.0);

    if addr.text.is_empty() {
        canvas.draw_text(fonts, key, HINT_INK, ADDRESS_HINT, tx, line_top, lh);
        if addr.focused && addr.blink_on {
            canvas.fill_round_rect(tx - 0.75, line_top + 0.5, 1.6, lh - 1.0, 0.8, BLUE);
        }
    } else {
        let text_x = tx - addr.scroll_x;
        if let Some((s0, s1)) = addr.selection() {
            let x0 = text_x + fonts.measure(key, &addr.text[..s0]);
            let x1 = text_x + fonts.measure(key, &addr.text[..s1]);
            canvas.fill_rect(x0, line_top, (x1 - x0).max(1.0), lh, SELECTION_BG);
        }
        let start = byte_offset_for_x(fonts, key, &addr.text, addr.scroll_x);
        let skip_x = fonts.measure(key, &addr.text[..start]);
        canvas.draw_text(
            fonts,
            key,
            INK,
            &addr.text[start..],
            text_x + skip_x,
            line_top,
            lh,
        );
        if addr.focused && addr.blink_on {
            let cx = text_x + fonts.measure(key, &addr.text[..addr.caret]);
            canvas.fill_round_rect(cx - 0.75, line_top + 0.5, 1.6, lh - 1.0, 0.8, BLUE);
        }
    }

    canvas.pop_clip();
    canvas.pop_clip();
}

#[derive(Debug, Clone, PartialEq)]
pub enum MenuAction {
    PassToPage,
    Swallow,
    ToggleButton,
    Address,
    Dismiss,
    Back,
    Forward,
    Star,
    Reload,
    OpenMark(usize),
    RemoveMark(usize),
    ResizeDrawer,
    Home,
    Settings,
    NewTab,
    ShowTabs,
    CloseTabsView,
    SelectTab(usize),
    CloseTab(usize),
    // Top pill tab bar + borderless window buttons.
    TabBarSelect(usize),
    TabBarClose(usize),
    TabBarNewTab,
    WinMinimize,
    WinMaximizeRestore,
    WinClose,
    DragWindow,
}

pub fn is_pointer_action(a: &MenuAction) -> bool {
    !matches!(
        a,
        MenuAction::PassToPage
            | MenuAction::Swallow
            | MenuAction::Dismiss
            | MenuAction::Address
            | MenuAction::ResizeDrawer
            | MenuAction::DragWindow
    )
}

#[derive(Debug, Clone, PartialEq)]
pub struct TabPillRects {
    pub pill: Rect4,
    pub close: Option<Rect4>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TabBarLayout {
    pub tabs: Vec<TabPillRects>,
    pub plus: Rect4,
    pub min_btn: Rect4,
    pub max_btn: Rect4,
    pub close_btn: Rect4,
}

/// Single source of truth for top-bar geometry (both painting and hit-test).
/// Right-most 3*46px belong to minimize, maximize/restore and close; pills
/// shrink down to `TAB_PILL_MIN_W` and never overlap `+` or window buttons.
pub fn tab_bar_layout(win_w: f32, tab_count: usize) -> TabBarLayout {
    let close_btn = (win_w - WIN_BTN_W, 0.0, WIN_BTN_W, TAB_BAR_H);
    let max_btn = (win_w - 2.0 * WIN_BTN_W, 0.0, WIN_BTN_W, TAB_BAR_H);
    let min_btn = (win_w - 3.0 * WIN_BTN_W, 0.0, WIN_BTN_W, TAB_BAR_H);
    let right_limit = (win_w - 3.0 * WIN_BTN_W - 10.0).max(0.0);
    let left = 10.0;
    let max_tabs_right = (right_limit - PLUS_PILL_W - 8.0).max(left);

    let tabs_avail = (max_tabs_right - left).max(0.0);
    let n = tab_count;
    let mut placed: Vec<TabPillRects> = Vec::new();
    if n > 0 && tabs_avail >= TAB_PILL_MIN_W {
        let pw = ((tabs_avail - n.saturating_sub(1) as f32 * TAB_GAP) / n as f32)
            .min(TAB_PILL_MAX_W)
            .max(TAB_PILL_MIN_W);
        let mut x = left;
        for _ in 0..n {
            if x + pw > max_tabs_right + 0.01 {
                break;
            }
            let pill = (x, TAB_PILL_Y, pw, TAB_PILL_H);
            let close = if pw >= 64.0 {
                Some((x + pw - 25.0, TAB_PILL_Y + 4.0, 20.0, 20.0))
            } else {
                None
            };
            placed.push(TabPillRects { pill, close });
            x += pw + TAB_GAP;
        }
    }

    let last_end = if placed.is_empty() {
        left
    } else {
        let p = placed.last().unwrap().pill;
        p.0 + p.2
    };
    let plus_x = (last_end + if placed.is_empty() { 0.0 } else { 8.0 })
        .min((right_limit - PLUS_PILL_W).max(left));
    let plus = (plus_x, TAB_PILL_Y, PLUS_PILL_W, TAB_PILL_H);

    TabBarLayout {
        tabs: placed,
        plus,
        min_btn,
        max_btn,
        close_btn,
    }
}

pub fn tab_bar_action_at(x: f32, y: f32, win_w: f32, tab_count: usize) -> Option<MenuAction> {
    if y < 0.0 || y >= TAB_BAR_H || x < 0.0 || x > win_w {
        return None;
    }
    let l = tab_bar_layout(win_w, tab_count);
    if inside(l.close_btn, x, y) {
        return Some(MenuAction::WinClose);
    }
    if inside(l.max_btn, x, y) {
        return Some(MenuAction::WinMaximizeRestore);
    }
    if inside(l.min_btn, x, y) {
        return Some(MenuAction::WinMinimize);
    }
    for (i, t) in l.tabs.iter().enumerate() {
        if let Some(cr) = t.close {
            if inside(cr, x, y) {
                return Some(MenuAction::TabBarClose(i));
            }
        }
    }
    for (i, t) in l.tabs.iter().enumerate() {
        if in_round_rect(t.pill, x, y, TAB_PILL_R) {
            return Some(MenuAction::TabBarSelect(i));
        }
    }
    if in_round_rect(l.plus, x, y, TAB_PILL_R) {
        return Some(MenuAction::TabBarNewTab);
    }
    Some(MenuAction::DragWindow)
}

/// State the top bar and the drawer show about the current page.
#[derive(Default)]
pub struct Bar {
    pub back: bool,
    pub forward: bool,
    /// `None` when the page cannot be saved, else whether it already is.
    pub star: Option<bool>,
    /// Seconds spinning, while the page of the active tab loads.
    pub spin: Option<f32>,
    /// Bookmark names, in the order of the drawer.
    pub marks: Vec<String>,
}

fn tool_rect(i: usize, progress: f32, win_w: f32) -> Rect4 {
    (content_x_offset(progress, win_w) + TOOL_X + i as f32 * TOOL_STEP, BTN_Y, BTN_SIZE, BTN_SIZE)
}

fn mark_rect(i: usize, win_w: f32) -> Rect4 {
    (MENU_SIDE, MARKS_TOP + i as f32 * MARK_H, (menu_offset(win_w) - 2.0 * MENU_SIDE).max(0.0), MARK_H)
}
/// How many bookmarks fit above the drawer footer.
fn marks_shown(count: usize, win_h: f32) -> usize {
    count.min(((win_h - 72.0 - MARKS_TOP) / MARK_H).max(0.0) as usize)
}

/// Bookmark of the open drawer under the mouse, or the `×` that removes it.
pub fn mark_at(x: f32, y: f32, win: (f32, f32), count: usize) -> Option<MenuAction> {
    (0..marks_shown(count, win.1)).find(|&i| inside(mark_rect(i, win.0), x, y)).map(|i| {
        let r = mark_rect(i, win.0);
        if x > r.0 + r.2 - 34.0 { MenuAction::RemoveMark(i) } else { MenuAction::OpenMark(i) }
    })
}

fn draw_marks(canvas: &mut Canvas, fonts: &FontBook, win: (f32, f32), marks: &[String], mouse: (f32, f32)) {
    if marks.is_empty() { return }
    let title = FontKey::new(13.0, true, false, false);
    draw_label(canvas, fonts, title, HINT_INK, "Marcadores", MENU_SIDE + 16.0, (MARKS_TOP - 30.0, 26.0), 160.0);
    let key = FontKey::new(15.0, false, false, false);
    for (i, name) in marks.iter().enumerate().take(marks_shown(marks.len(), win.1)) {
        let r = mark_rect(i, win.0);
        if inside(r, mouse.0, mouse.1) {
            canvas.fill_round_rect(r.0 + 8.0, r.1 + 2.0, (r.2 - 16.0).max(1.0), r.3 - 4.0, 10.0, 0x0d00_0000);
            draw_cross(canvas, r.0 + r.2 - 22.0, r.1 + r.3 * 0.5, 4.0, INK, 1.5);
        }
        draw_label(canvas, fonts, key, INK, name, r.0 + 16.0, (r.1, r.3), (r.2 - 54.0).max(20.0));
    }
}

/// Same strokes as `ic_back`, `ic_forward`, `ic_star` and `ic_saved`.
fn draw_tools(canvas: &mut Canvas, bar: &Bar, progress: f32, win_w: f32, mouse: (f32, f32)) {
    const STAR: [(f32, f32); 10] = [(12.0, 2.0), (15.0, 8.5), (22.0, 9.3), (16.8, 14.2), (18.2, 21.5), (12.0, 18.0), (5.8, 21.5), (7.2, 14.2), (2.0, 9.3), (9.0, 8.5)];
    for i in 0..TOOLS.len() {
        let r = tool_rect(i, progress, win_w);
        let on = [bar.back, bar.forward, bar.star.is_some(), true][i];
        draw_circle_shell(canvas, r, on && inside(r, mouse.0, mouse.1), 0x2e);
        let ink = if on { INK } else { 0x4d00_0000 | INK & 0xff_ffff };
        let k = BTN_ICON / 24.0;
        let (ox, oy) = (r.0 + (BTN_SIZE - BTN_ICON) * 0.5, r.1 + (BTN_SIZE - BTN_ICON) * 0.5);
        let mut pb = PathBuilder::new();
        let mut line = |points: &[(f32, f32)], close: bool| {
            for (n, p) in points.iter().enumerate() {
                let (x, y) = (ox + p.0 * k, oy + p.1 * k);
                if n == 0 { pb.move_to(x, y) } else { pb.line_to(x, y) }
            }
            if close { pb.close() }
        };
        match i {
            0 => { line(&[(20.0, 12.0), (4.0, 12.0)], false); line(&[(11.0, 5.0), (4.0, 12.0), (11.0, 19.0)], false) }
            1 => { line(&[(4.0, 12.0), (20.0, 12.0)], false); line(&[(13.0, 5.0), (20.0, 12.0), (13.0, 19.0)], false) }
            2 => {
                line(&STAR, true);
                if bar.star == Some(true) { canvas.fill_svg_group(&[STAR.to_vec()], k, ox, oy, BLUE) }
            }
            _ => {
                // Almost a full turn, and the head of the arrow at its end.
                let turn: Vec<(f32, f32)> = (0..=40).map(|n| { let a = (-50.0 - 290.0 * n as f32 / 40.0).to_radians(); (12.0 + 8.5 * a.cos(), 12.0 + 8.5 * a.sin()) }).collect();
                let start = turn[0];
                line(&turn, false);
                line(&[(start.0 + 1.2, start.1 - 5.6), (start.0 + 0.4, start.1 + 0.2), (start.0 - 5.4, start.1 + 0.6)], false);
            }
        }
        if let Some(p) = pb.finish() {
            canvas.stroke_path(&p, if i == 2 && bar.star == Some(true) { BLUE } else { ink }, 1.6);
        }
    }
}

pub fn action_at(
    x: f32,
    y: f32,
    win_w: f32,
    win_h: f32,
    progress: f32,
    open_target: bool,
    tabs_view: bool,
    tab_count: usize,
) -> MenuAction {
    if let Some(a) = tab_bar_action_at(x, y, win_w, tab_count) {
        return a;
    }
    if in_button(x, y, progress, win_w) {
        return MenuAction::ToggleButton;
    }
    if progress <= 0.0 && !open_target {
        if in_address(x, y, progress, win_w) {
            return MenuAction::Address;
        }
        for (i, tool) in TOOLS.iter().enumerate() {
            if inside(tool_rect(i, 0.0, win_w), x, y) {
                return tool.clone();
            }
        }
        return MenuAction::PassToPage;
    }
    let dx = content_x_offset(progress, win_w);
    if progress >= 1.0 && (x - dx).abs() <= DRAWER_GRIP {
        return MenuAction::ResizeDrawer;
    }
    if x >= dx {
        return MenuAction::Dismiss;
    }

    if tabs_view {
        if inside(tabs_close_rect(win_w), x, y) {
            return MenuAction::CloseTabsView;
        }
        let bottom = tabs_list_bottom(win_h);
        if y >= TABS_LIST_TOP && y < bottom {
            let i = ((y - TABS_LIST_TOP) / TAB_ROW_H) as usize;
            let row_top = TABS_LIST_TOP + i as f32 * TAB_ROW_H;
            if i < tab_count && row_top < bottom {
                let drawer_w = menu_offset(win_w);
                let close_x = drawer_w - 12.0 - 52.0;
                if x >= close_x && x <= close_x + 52.0 {
                    return MenuAction::CloseTab(i);
                }
                return MenuAction::SelectTab(i);
            }
        }
    } else if inside(row_rect(win_w, 0), x, y) {
        return MenuAction::Home;
    } else if inside(row_rect(win_w, 1), x, y) {
        return MenuAction::Settings;
    }

    let (pill, tb) = footer_rects(win_w, win_h);
    if inside(pill, x, y) {
        return MenuAction::NewTab;
    }
    if inside(tb, x, y) {
        return MenuAction::ShowTabs;
    }
    MenuAction::Swallow
}

fn ellipsize(fonts: &FontBook, key: FontKey, text: &str, max_w: f32) -> String {
    if max_w <= 4.0 {
        return String::new();
    }
    if fonts.measure(key, text) <= max_w {
        return text.to_owned();
    }
    let ellipsis = "…";
    let ell_w = fonts.measure(key, ellipsis);
    let mut out = String::new();
    for ch in text.chars() {
        let mut cand = out.clone();
        cand.push(ch);
        if fonts.measure(key, &cand) + ell_w > max_w {
            break;
        }
        out = cand;
    }
    out.push('…');
    out
}

fn draw_label(
    canvas: &mut Canvas,
    fonts: &FontBook,
    key: FontKey,
    color: u32,
    text: &str,
    x: f32,
    y_center_box: (f32, f32),
    max_w: f32,
) {
    let lh = fonts.linespace(key);
    let (top, h) = y_center_box;
    let shown = ellipsize(fonts, key, text, max_w);
    canvas.push_clip(x, top, max_w.max(1.0), h.max(1.0), 0.0);
    canvas.draw_text(fonts, key, color, &shown, x, top + (h - lh) * 0.5, lh);
    canvas.pop_clip();
}

fn scaled_pt(ox: f32, oy: f32, s: f32, x: f32, y: f32) -> (f32, f32) {
    (ox + x * s, oy + y * s)
}

fn home_icon_path(ox: f32, oy: f32, size: f32) -> Option<Path> {
    let s = size / 24.0;
    let mut pb = PathBuilder::new();
    let p = |x, y| scaled_pt(ox, oy, s, x, y);
    let (x0, y0) = p(3.0, 10.0);
    pb.move_to(x0, y0);
    for &(x, y) in &[(12.0, 2.8), (21.0, 10.0), (21.0, 20.0)] {
        let (px, py) = p(x, y);
        pb.line_to(px, py);
    }
    let (cx1, cy1) = p(21.0, 21.0);
    let (px1, py1) = p(20.0, 21.0);
    pb.quad_to(cx1, cy1, px1, py1);
    for &(x, y) in &[(15.0, 21.0), (15.0, 14.0), (9.0, 14.0), (9.0, 21.0), (4.0, 21.0)] {
        let (px, py) = p(x, y);
        pb.line_to(px, py);
    }
    let (cx2, cy2) = p(3.0, 21.0);
    let (px2, py2) = p(3.0, 20.0);
    pb.quad_to(cx2, cy2, px2, py2);
    pb.close();
    pb.finish()
}

fn settings_icon_path(ox: f32, oy: f32, size: f32) -> Option<Path> {
    let s = size / 24.0;
    let mut pb = PathBuilder::new();
    let pts = [
        (10.0, 2.0),
        (14.0, 2.0),
        (14.6, 4.6),
        (17.0, 6.0),
        (19.6, 5.3),
        (21.6, 8.7),
        (19.7, 10.6),
        (19.7, 13.4),
        (21.6, 15.3),
        (19.6, 18.7),
        (17.0, 18.0),
        (14.6, 19.4),
        (14.0, 22.0),
        (10.0, 22.0),
        (9.4, 19.4),
        (7.0, 18.0),
        (4.4, 18.7),
        (2.4, 15.3),
        (4.3, 13.4),
        (4.3, 10.6),
        (2.4, 8.7),
        (4.4, 5.3),
        (7.0, 6.0),
        (9.4, 4.6),
    ];
    for (i, &(x, y)) in pts.iter().enumerate() {
        let (px, py) = scaled_pt(ox, oy, s, x, y);
        if i == 0 {
            pb.move_to(px, py);
        } else {
            pb.line_to(px, py);
        }
    }
    pb.close();
    pb.push_circle(ox + 12.0 * s, oy + 12.0 * s, 3.4 * s);
    pb.finish()
}

fn draw_circle_shell(canvas: &mut Canvas, r: Rect4, hover: bool, shadow_alpha: u8) {
    canvas.draw_shadow(
        r.0,
        r.1,
        r.2,
        r.3,
        r.2 * 0.5,
        (0.0, 3.0, 6.0, (shadow_alpha as u32) << 24),
    );
    let bg = if hover { 0xfff4_f7fb } else { 0xffff_ffff };
    canvas.draw_box_frame(r.0, r.1, r.2, r.3, r.2 * 0.5, bg, [1.0; 4], BORDER, false);
}

pub fn draw_menu_button(
    canvas: &mut Canvas,
    progress: f32,
    win_w: f32,
    mouse: (f32, f32),
) {
    let dx = content_x_offset(progress, win_w);
    let bx = dx + BTN_X;
    let by = BTN_Y;
    let r = (bx, by, BTN_SIZE, BTN_SIZE);
    let hover = inside(r, mouse.0, mouse.1);
    draw_circle_shell(canvas, r, hover, 0x2e);

    // ic_menu: two round-capped lines, the second one shorter and centered.
    let ix = bx + (BTN_SIZE - BTN_ICON) * 0.5;
    let iy = by + (BTN_SIZE - BTN_ICON) * 0.5;
    canvas.fill_round_rect(ix + 1.0, iy + 4.5, 14.0, 1.8, 0.9, INK);
    canvas.fill_round_rect(ix + 3.5, iy + 9.5, 9.0, 1.8, 0.9, INK);
}

fn draw_menu_rows(
    canvas: &mut Canvas,
    fonts: &FontBook,
    win_w: f32,
    mouse: (f32, f32),
) {
    let key = FontKey::new(17.0, false, false, false);
    for i in 0..2 {
        let r = row_rect(win_w, i);
        let pad_r = (r.0 + 8.0, r.1 + 4.0, (r.2 - 16.0).max(1.0), r.3 - 8.0);
        if inside(pad_r, mouse.0, mouse.1) {
            canvas.fill_round_rect(pad_r.0, pad_r.1, pad_r.2, pad_r.3, 12.0, 0x0d00_0000);
        }
        let icon_x = r.0 + 16.0;
        let icon_y = r.1 + (r.3 - 24.0) * 0.5;
        match i {
            0 => {
                if let Some(p) = home_icon_path(icon_x, icon_y, 24.0) {
                    canvas.stroke_path(&p, INK, 1.8);
                }
                draw_label(
                    canvas,
                    fonts,
                    key,
                    INK,
                    "Inicio",
                    icon_x + 24.0 + 18.0,
                    (r.1, r.3),
                    (r.2 - 16.0 - 24.0 - 18.0 - 16.0).max(1.0),
                );
            }
            _ => {
                if let Some(p) = settings_icon_path(icon_x, icon_y, 24.0) {
                    canvas.stroke_path(&p, INK, 1.8);
                }
                draw_label(
                    canvas,
                    fonts,
                    key,
                    INK,
                    "Ajustes",
                    icon_x + 24.0 + 18.0,
                    (r.1, r.3),
                    (r.2 - 16.0 - 24.0 - 18.0 - 16.0).max(1.0),
                );
            }
        }
    }
}

fn draw_footer(
    canvas: &mut Canvas,
    fonts: &FontBook,
    win_w: f32,
    win_h: f32,
    tabs_view: bool,
    mouse: (f32, f32),
) {
    let (pill, tb) = footer_rects(win_w, win_h);
    if pill.2 >= 2.0 {
        let bg = if inside(pill, mouse.0, mouse.1) {
            0xff12_56c8
        } else {
            BLUE
        };
        canvas.fill_round_rect(pill.0, pill.1, pill.2, pill.3, 26.0, bg);
        let key = FontKey::new(15.0, true, false, false);
        let label = "Nueva pestaña";
        let tw = fonts.measure(key, label).min((pill.2 - 16.0).max(0.0));
        let lh = fonts.linespace(key);
        canvas.push_clip(pill.0, pill.1, pill.2, pill.3, 26.0);
        canvas.draw_text(
            fonts,
            key,
            0xffff_ffff,
            label,
            pill.0 + (pill.2 - tw) * 0.5,
            pill.1 + (pill.3 - lh) * 0.5,
            lh,
        );
        canvas.pop_clip();
    }

    let hover_tb = inside(tb, mouse.0, mouse.1);
    draw_circle_shell(canvas, tb, hover_tb, 0x28);
    // ic_tabs: 3x3 dots of radius 1.9 in 24x24 viewport, centered in 52x52.
    let ix = tb.0 + (tb.2 - 24.0) * 0.5;
    let iy = tb.1 + (tb.3 - 24.0) * 0.5;
    let dot_ink = if tabs_view { BLUE } else { INK };
    for gx in [5.0f32, 12.0, 19.0] {
        for gy in [5.0f32, 12.0, 19.0] {
            canvas.fill_round_rect(ix + gx - 1.9, iy + gy - 1.9, 3.8, 3.8, 1.9, dot_ink);
        }
    }
}

fn draw_tabs_view(
    canvas: &mut Canvas,
    fonts: &FontBook,
    win_w: f32,
    win_h: f32,
    tabs: &[(String, bool)],
    mouse: (f32, f32),
) {
    let title = format!("Pestañas ({})", tabs.len());
    let hkey = FontKey::new(16.0, true, false, false);
    draw_label(
        canvas,
        fonts,
        hkey,
        INK,
        &title,
        24.0,
        (MENU_TOP, 48.0),
        (tabs_close_rect(win_w).0 - 36.0).max(40.0),
    );

    let cr = tabs_close_rect(win_w);
    let cr_bg = if inside(cr, mouse.0, mouse.1) {
        0xffe3_ecff
    } else {
        0xfff0_f5ff
    };
    canvas.fill_round_rect(cr.0, cr.1, cr.2, cr.3, 18.0, cr_bg);
    let ckey = FontKey::new(14.0, true, false, false);
    let cl = "Cerrar";
    let clw = fonts.measure(ckey, cl);
    let clh = fonts.linespace(ckey);
    canvas.draw_text(
        fonts,
        ckey,
        BLUE,
        cl,
        cr.0 + (cr.2 - clw) * 0.5,
        cr.1 + (cr.3 - clh) * 0.5,
        clh,
    );

    let bottom = tabs_list_bottom(win_h);
    let drawer_w = menu_offset(win_w);
    let list_h = (bottom - TABS_LIST_TOP).max(0.0);
    canvas.push_clip(0.0, TABS_LIST_TOP, drawer_w, list_h, 0.0);
    let rkey = FontKey::new(16.0, false, false, false);
    let bkey = FontKey::new(16.0, true, false, false);
    let xkey = FontKey::new(24.0, false, false, false);
    for (i, (label, active)) in tabs.iter().enumerate() {
        let row_top = TABS_LIST_TOP + i as f32 * TAB_ROW_H;
        if row_top >= bottom {
            break;
        }
        if inside((12.0, row_top, drawer_w - 24.0, TAB_ROW_H), mouse.0, mouse.1) {
            canvas.fill_round_rect(12.0, row_top + 2.0, drawer_w - 24.0, TAB_ROW_H - 4.0, 10.0, 0x0c00_0000);
        }
        if *active {
            canvas.fill_round_rect(12.0, row_top + 6.0, 4.0, TAB_ROW_H - 12.0, 2.0, BLUE);
        }
        let text_color = if *active { BLUE } else { INK };
        let text_key = if *active { bkey } else { rkey };
        draw_label(
            canvas,
            fonts,
            text_key,
            text_color,
            label,
            28.0,
            (row_top, TAB_ROW_H),
            (drawer_w - 28.0 - 12.0 - 56.0 - 8.0).max(20.0),
        );
        let close_cx = drawer_w - 12.0 - 26.0;
        let cross = "×";
        let cw = fonts.measure(xkey, cross);
        let clh = fonts.linespace(xkey);
        canvas.draw_text(
            fonts,
            xkey,
            INK,
            cross,
            close_cx - cw * 0.5,
            row_top + (TAB_ROW_H - clh) * 0.5,
            clh,
        );
        canvas.fill_rect(24.0, row_top + TAB_ROW_H - 1.0, (drawer_w - 48.0).max(0.0), 1.0, 0x0d00_0000);
    }
    canvas.pop_clip();
}

pub fn draw_drawer(
    canvas: &mut Canvas,
    fonts: &FontBook,
    win_w: f32,
    win_h: f32,
    tabs_view: bool,
    tabs: &[(String, bool)],
    mouse: (f32, f32),
) {
    canvas.fill_rect(0.0, 0.0, win_w, win_h, 0xffff_ffff);
    if tabs_view {
        draw_tabs_view(canvas, fonts, win_w, win_h, tabs, mouse);
    } else {
        draw_menu_rows(canvas, fonts, win_w, mouse);
    }
    draw_footer(canvas, fonts, win_w, win_h, tabs_view, mouse);
}

fn draw_cross(canvas: &mut Canvas, cx: f32, cy: f32, half: f32, color: u32, width: f32) {
    let mut pb = PathBuilder::new();
    pb.move_to(cx - half, cy - half);
    pb.line_to(cx + half, cy + half);
    pb.move_to(cx - half, cy + half);
    pb.line_to(cx + half, cy - half);
    if let Some(p) = pb.finish() {
        canvas.stroke_path(&p, color, width);
    }
}

fn draw_square_outline(canvas: &mut Canvas, r: Rect4, color: u32, width: f32) {
    let mut pb = PathBuilder::new();
    pb.move_to(r.0, r.1);
    pb.line_to(r.0 + r.2, r.1);
    pb.line_to(r.0 + r.2, r.1 + r.3);
    pb.line_to(r.0, r.1 + r.3);
    pb.close();
    if let Some(p) = pb.finish() {
        canvas.stroke_path(&p, color, width);
    }
}

/// Loading circle: a faint ring with a blue arc that goes round.
fn draw_spinner(canvas: &mut Canvas, cx: f32, cy: f32, seconds: f32) {
    const R: f32 = 5.6;
    let turn = seconds / 0.9 * std::f32::consts::TAU;
    // The arc also grows and shrinks a little as it turns.
    let sweep = 3.4 + 1.2 * (seconds * 3.1).sin();
    let mut arc = |from: f32, len: f32, color: u32| {
        let mut pb = PathBuilder::new();
        for n in 0..=36 {
            let a = from + len * n as f32 / 36.0;
            let (x, y) = (cx + R * a.cos(), cy + R * a.sin());
            if n == 0 { pb.move_to(x, y) } else { pb.line_to(x, y) }
        }
        if let Some(p) = pb.finish() { canvas.stroke_path(&p, color, 2.0) }
    };
    arc(0.0, std::f32::consts::TAU, 0xffd5_e2f8);
    arc(turn, sweep, BLUE);
}

/// Top bar (`y = 0..TAB_BAR_H`): capsule tab pills, `+` capsule and software
/// window buttons (minimize, maximize/restore, close). Drawn last so it sits
/// above the page, the floating button, the address pill and the drawer veil.
pub fn draw_tab_bar(
    canvas: &mut Canvas,
    fonts: &FontBook,
    win_w: f32,
    tabs: &[(String, bool)],
    maximized: bool,
    mouse: (f32, f32),
    spin: Option<f32>,
) {
    canvas.fill_rect(0.0, 0.0, win_w, TAB_BAR_H, 0xfff3_f6fb);
    canvas.fill_rect(0.0, TAB_BAR_H - 1.0, win_w, 1.0, 0x1400_0000);

    let l = tab_bar_layout(win_w, tabs.len());

    // Window buttons (right-most).
    for (r, is_close) in [(l.min_btn, false), (l.max_btn, false), (l.close_btn, true)] {
        let hover = inside(r, mouse.0, mouse.1);
        if hover {
            let bg = if is_close { 0xffe8_1123 } else { 0xffe2_e9f3 };
            canvas.fill_rect(r.0, r.1, r.2, r.3, bg);
        }
    }
    // Minimize: single bar.
    let mc = (l.min_btn.0 + l.min_btn.2 * 0.5, l.min_btn.1 + l.min_btn.3 * 0.5);
    canvas.fill_round_rect(mc.0 - 5.0, mc.1 - 0.7, 10.0, 1.4, 0.7, INK);
    // Maximize / restore: square outline (or two overlapping squares).
    let xc = (l.max_btn.0 + l.max_btn.2 * 0.5, l.max_btn.1 + l.max_btn.3 * 0.5);
    if maximized {
        draw_square_outline(canvas, (xc.0 - 3.5, xc.1 - 5.5, 8.5, 8.5), INK, 1.2);
        let max_bg = if inside(l.max_btn, mouse.0, mouse.1) {
            0xffe2_e9f3
        } else {
            0xfff3_f6fb
        };
        canvas.fill_round_rect(xc.0 - 5.5, xc.1 - 4.5, 9.5, 9.5, 0.0, max_bg);
        draw_square_outline(canvas, (xc.0 - 5.0, xc.1 - 4.0, 8.5, 8.5), INK, 1.2);
    } else {
        draw_square_outline(canvas, (xc.0 - 4.75, xc.1 - 4.75, 9.5, 9.5), INK, 1.2);
    }
    // Close: cross, turns white over the red hover.
    let cc = (l.close_btn.0 + l.close_btn.2 * 0.5, l.close_btn.1 + l.close_btn.3 * 0.5);
    let close_hover = inside(l.close_btn, mouse.0, mouse.1);
    draw_cross(
        canvas,
        cc.0,
        cc.1,
        4.6,
        if close_hover { 0xffff_ffff } else { INK },
        1.35,
    );

    // Tab pills.
    let key_active = FontKey::new(13.0, true, false, false);
    let key_idle = FontKey::new(13.0, false, false, false);
    for (i, (label, active)) in tabs.iter().enumerate() {
        let Some(t) = l.tabs.get(i) else { break };
        let r = t.pill;
        let hover = in_round_rect(r, mouse.0, mouse.1, TAB_PILL_R);
        let bg = if *active {
            0xffff_ffff
        } else if hover {
            0xffe3_ebf8
        } else {
            0xffe9_eff8
        };
        if *active {
            canvas.draw_shadow(r.0, r.1, r.2, r.3, TAB_PILL_R, (0.0, 1.0, 3.0, 0x14 << 24));
        }
        canvas.draw_box_frame(
            r.0,
            r.1,
            r.2,
            r.3,
            TAB_PILL_R,
            bg,
            [1.0; 4],
            if *active { 0x2200_0000 } else { 0x0c00_0000 },
            false,
        );

        let close_hover = t.close.map(|cr| inside(cr, mouse.0, mouse.1)).unwrap_or(false);
        if let Some(cr) = t.close {
            if close_hover {
                canvas.fill_round_rect(cr.0 + 2.0, cr.1 + 2.0, cr.2 - 4.0, cr.3 - 4.0, 8.0, 0x1a00_0000);
            }
            draw_cross(
                canvas,
                cr.0 + cr.2 * 0.5,
                cr.1 + cr.3 * 0.5,
                3.8,
                if close_hover { BLUE } else { 0xff55_5f6c },
                1.3,
            );
        }

        let mut text_x = r.0 + 13.0;
        let text_right = t
            .close
            .map(|cr| cr.0 - 4.0)
            .unwrap_or(r.0 + r.2 - 11.0);
        if let Some(seconds) = spin.filter(|_| *active) {
            // In a tab with no room for the name, the circle takes its place.
            let narrow = text_right - text_x < 30.0;
            draw_spinner(canvas, if narrow { (text_x + text_right) * 0.5 } else { text_x + 5.0 }, r.1 + r.3 * 0.5, seconds);
            if narrow { continue }
            text_x += 18.0;
        }
        let max_tw = (text_right - text_x).max(4.0);
        let key = if *active { key_active } else { key_idle };
        draw_label(
            canvas,
            fonts,
            key,
            if *active { INK } else { 0xff3c_4756 },
            label,
            text_x,
            (r.1, r.3),
            max_tw,
        );
    }

    // `+` capsule for a new tab.
    let plus_hover = in_round_rect(l.plus, mouse.0, mouse.1, TAB_PILL_R);
    if plus_hover {
        canvas.fill_round_rect(l.plus.0, l.plus.1, l.plus.2, l.plus.3, TAB_PILL_R, 0xffe2_eaf6);
    } else {
        canvas.draw_box_frame(
            l.plus.0,
            l.plus.1,
            l.plus.2,
            l.plus.3,
            TAB_PILL_R,
            0x0000_0000,
            [1.0; 4],
            0x1400_0000,
            false,
        );
    }
    let pcx = l.plus.0 + l.plus.2 * 0.5;
    let pcy = l.plus.1 + l.plus.3 * 0.5;
    canvas.fill_round_rect(pcx - 5.2, pcy - 0.85, 10.4, 1.7, 0.85, BLUE);
    canvas.fill_round_rect(pcx - 0.85, pcy - 5.2, 1.7, 10.4, 0.85, BLUE);
}

/// Composes drawer + shifted page (rounded `48 * progress`, `0x16000000` scrim)
/// + address pill + floating circular button + top pill tab bar.
#[allow(clippy::too_many_arguments)]
pub fn compose_frame(
    win: (u32, u32),
    page: &Canvas,
    fonts: &FontBook,
    addr: &AddressUi,
    bar: &Bar,
    progress: f32,
    open: bool,
    tabs_view: bool,
    tabs: &[(String, bool)],
    maximized: bool,
    mouse: (f32, f32),
) -> Canvas {
    let (w, h) = (win.0.clamp(1, 8192), win.1.clamp(1, 8192));
    let mut out = Canvas::new(w, h, 0xffff_ffff);
    let offset = content_x_offset(progress, w as f32);

    if progress <= 0.0001 && !open {
        if (page.width(), page.height()) == (w, h) { out.take_from(page) } else { out.blit(page, 0, 0) }
        draw_menu_button(&mut out, 0.0, w as f32, mouse);
        draw_tools(&mut out, bar, 0.0, w as f32, mouse);
        draw_address_pill(&mut out, fonts, addr, 0.0, w as f32);
        draw_tab_bar(&mut out, fonts, w as f32, tabs, maximized, mouse, bar.spin);
        return out;
    }

    draw_drawer(&mut out, fonts, w as f32, h as f32, tabs_view, tabs, mouse);
    if !tabs_view {
        draw_marks(&mut out, fonts, (w as f32, h as f32), &bar.marks, mouse);
    }

    // Layer order inside `content`: page (0), address (elevation 6),
    // dismiss veil (elevation 8). Menu button and top tab bar stay above the veil.
    // The rounded corners start below the tab bar, which would cover them.
    let radius = 24.0 * progress;
    out.push_clip(offset, TAB_BAR_H, w as f32, (h as f32 - TAB_BAR_H).max(1.0), radius);
    // While it opens, the page already has its final width: its own color
    // covers what is left at the right.
    let end = offset + page.width() as f32;
    out.fill_rect(end, 0.0, (w as f32 - end).max(0.0), h as f32, page.corner());
    out.blit(page, offset.round() as i32, 0);
    draw_tools(&mut out, bar, progress, w as f32, (-1.0, -1.0));
    draw_address_pill(&mut out, fonts, addr, progress, w as f32);
    if progress > 0.0 {
        out.fill_rect(offset, 0.0, w as f32, h as f32, SCRIM);
    }
    out.pop_clip();
    if progress >= 1.0 {
        // Grip that shows the edge can be dragged.
        let hover = action_at(mouse.0, mouse.1, w as f32, h as f32, progress, open, tabs_view, tabs.len()) == MenuAction::ResizeDrawer;
        let mid = (h as f32 + TAB_BAR_H) * 0.5;
        out.fill_round_rect(offset - 7.0, mid - 20.0, 4.0, 40.0, 2.0, if hover { BLUE } else { 0x3020_2833 });
    }

    draw_menu_button(&mut out, progress, w as f32, mouse);
    draw_tab_bar(&mut out, fonts, w as f32, tabs, maximized, mouse, bar.spin);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn button_hit_and_drawer_actions_match_android_geometry() {
        let w = 1120.0;
        let h = 760.0;
        let offset = menu_offset(w);
        assert_eq!(offset, DRAWER_W);

        // Closed: click inside circle toggles; outside passes to page.
        assert_eq!(
            action_at(25.0, 59.0, w, h, 0.0, false, false, 1),
            MenuAction::ToggleButton
        );
        assert_eq!(
            action_at(200.0, 140.0, w, h, 0.0, false, false, 1),
            MenuAction::PassToPage
        );
        assert_eq!(
            action_at(179.0, 59.0, w, h, 0.0, false, false, 1),
            MenuAction::PassToPage
        );

        // Open: button has moved right by menuOffset with the content.
        let bx = offset + 25.0;
        assert_eq!(
            action_at(bx, 59.0, w, h, 1.0, true, false, 1),
            MenuAction::ToggleButton
        );
        // Inicio and Ajustes rows (below TAB_BAR_H).
        assert_eq!(
            action_at(70.0, MENU_TOP + 29.0, w, h, 1.0, true, false, 1),
            MenuAction::Home
        );
        assert_eq!(
            action_at(70.0, MENU_TOP + ROW_H + 29.0, w, h, 1.0, true, false, 1),
            MenuAction::Settings
        );
        // Footer blue pill and tabs circle.
        let (pill, tb) = footer_rects(w, h);
        assert_eq!(
            action_at(pill.0 + pill.2 * 0.5, pill.1 + 26.0, w, h, 1.0, true, false, 1),
            MenuAction::NewTab
        );
        assert_eq!(
            action_at(tb.0 + 26.0, tb.1 + 26.0, w, h, 1.0, true, false, 1),
            MenuAction::ShowTabs
        );
        // Scrim on the shifted page dismisses; drawer background swallows.
        assert_eq!(
            action_at(offset + 50.0, 400.0, w, h, 1.0, true, false, 1),
            MenuAction::Dismiss
        );
        assert_eq!(
            action_at(150.0, 400.0, w, h, 1.0, true, false, 1),
            MenuAction::Swallow
        );
        // The edge can be dragged, within limits, only when fully open.
        assert_eq!(action_at(offset + 2.0, 400.0, w, h, 1.0, true, false, 1), MenuAction::ResizeDrawer);
        assert_ne!(action_at(offset * 0.5, 400.0, w, h, 0.5, true, false, 1), MenuAction::ResizeDrawer);
        resize_drawer(500.0, w);
        assert_eq!(menu_offset(w), 500.0);
        assert_eq!(menu_offset(412.0), 412.0 - DRAWER_REST, "a narrow window keeps part of the page");
        resize_drawer(10.0, w);
        assert_eq!(menu_offset(w), DRAWER_MIN_W);
        resize_drawer(5000.0, w);
        assert_eq!(menu_offset(w), w - DRAWER_REST);
    }

    #[test]
    fn tabs_view_rows_select_and_close() {
        let (w, h) = (1100.0, 800.0);
        assert_eq!(
            action_at(60.0, TABS_LIST_TOP + 10.0, w, h, 1.0, true, true, 3),
            MenuAction::SelectTab(0)
        );
        assert_eq!(
            action_at(60.0, TABS_LIST_TOP + TAB_ROW_H + 10.0, w, h, 1.0, true, true, 3),
            MenuAction::SelectTab(1)
        );
        let x_close = menu_offset(w) - 12.0 - 26.0;
        assert_eq!(
            action_at(x_close, TABS_LIST_TOP + 10.0, w, h, 1.0, true, true, 3),
            MenuAction::CloseTab(0)
        );
        assert_eq!(
            action_at(tabs_close_rect(w).0 + 20.0, MENU_TOP + 20.0, w, h, 1.0, true, true, 3),
            MenuAction::CloseTabsView
        );
        // Rows past tab_count fall through to Swallow (not SelectTab out of bounds).
        assert_ne!(
            action_at(60.0, TABS_LIST_TOP + TAB_ROW_H * 2.0 + 10.0, w, h, 1.0, true, true, 2),
            MenuAction::SelectTab(2)
        );
    }

    #[test]
    fn menu_ui_animation_settles_and_renders() {
        let fonts = FontBook::new();
        let mut page = Canvas::new(640, 480, 0xffff_ffff);
        page.fill_rect(0.0, 0.0, 640.0, 480.0, 0xff12_ab34);

        let sample_tabs = vec![("Toby nav".to_owned(), true)];
        let closed = compose_frame(
            (640, 480),
            &page,
            &fonts,
            &AddressUi::new(),
            &Bar::default(),
            0.0,
            false,
            false,
            &sample_tabs,
            false,
            (0.0, 0.0),
        );
        let fb_closed = closed.to_framebuffer();
        // Button center is white, above the two bars.
        let idx_center = (47 * 640 + 25) as usize;
        assert_eq!(fb_closed[idx_center], 0xffff_ffff);
        let is_ink = |c: u32| (c >> 16) & 0xff < 140 && (c >> 8) & 0xff < 140 && c & 0xff < 140;
        let bounds = |y0: usize, y1: usize| {
            let mut xs = (12..38).filter(|&x| (y0..y1).any(|y| is_ink(fb_closed[y * 640 + x])));
            let first = xs.next().unwrap_or(0);
            let last = xs.last().unwrap_or(0);
            (first, last)
        };
        // Icon origin (17, 51): bar 1 at y 55.5..57.3, bar 2 at y 60.5..62.3.
        let (b1_min, b1_max) = bounds(54, 58);
        assert!((18..=19).contains(&b1_min), "bar1 min {b1_min}");
        assert!((30..=32).contains(&b1_max), "bar1 max {b1_max}");
        let (b2_min, b2_max) = bounds(60, 64);
        assert!((20..=21).contains(&b2_min), "bar2 min {b2_min}");
        assert!((28..=29).contains(&b2_max), "bar2 max {b2_max}");
        // Gap between bars (y=58) is white.
        assert!((18..32).all(|x| fb_closed[58 * 640 + x] == 0xffff_ffff));

        let mut ui = MenuUi::new();
        ui.toggle();
        assert!(ui.open && ui.animating());
        ui.anim_start = Some(Instant::now() - std::time::Duration::from_millis(100));
        ui.tick(); // 100ms of 260ms decelerate -> ~61% open
        assert!(ui.progress > 0.5 && ui.progress < 0.7, "mid progress {}", ui.progress);
        ui.anim_start = Some(Instant::now() - std::time::Duration::from_millis(300));
        ui.tick();
        assert!(!ui.animating());
        assert!((ui.progress - 1.0).abs() < 1e-6);

        ui.close();
        assert!(ui.animating() && !ui.open);
        ui.anim_start = Some(Instant::now() - std::time::Duration::from_millis(300));
        ui.tick();
        assert!(!ui.animating());
        assert_eq!(ui.progress, 0.0);
        assert!(!ui.is_active());

        let open_img = compose_frame(
            (640, 480),
            &page,
            &fonts,
            &AddressUi::new(),
            &Bar::default(),
            1.0,
            true,
            false,
            &sample_tabs,
            false,
            (0.0, 0.0),
        );
        let fb_open = open_img.to_framebuffer();
        // Drawer background at (100, 400) is white, scrimmed page at (offset+300, 400) is dimmed green.
        assert_eq!(fb_open[(400 * 640 + 100) as usize], 0xffff_ffff);
        let off = content_x_offset(1.0, 640.0).round() as usize;
        assert_eq!(off, 240);
        assert!(off + 60 < 640);
        let dim = fb_open[(400 * 640 + off + 60) as usize];
        assert_ne!(dim, 0xff12_ab34, "page should be under dismiss scrim");
        assert_eq!(dim >> 24, 0xff, "framebuffer must stay opaque");
        let (r, g, b) = ((dim >> 16) & 0xff, (dim >> 8) & 0xff, dim & 0xff);
        assert!((14..=18).contains(&r), "scrim red out of range: {r}");
        assert!((152..=160).contains(&g), "scrim green out of range: {g}");
        assert!((44..=50).contains(&b), "scrim blue out of range: {b}");
        // Floating button rides with content at dx + 10 (still white outside icon strokes).
        assert_eq!(fb_open[(47 * 640 + off + 25) as usize], 0xffff_ffff);
        assert!(is_ink(fb_open[(56 * 640 + off + 20) as usize]));
        // The page corner is cut right below the tab bar.
        let corner = (TAB_BAR_H as usize + 1) * 640 + off + 1;
        assert_eq!(fb_open[corner], 0xffff_ffff);
        assert_ne!(fb_open[corner + 40], 0xffff_ffff);
        // Top tab bar is above both drawer and veil (not scrimmed).
        assert_eq!(fb_open[(1 * 640 + 320) as usize], 0xfff3_f6fb);
    }

    #[test]
    fn address_pill_geometry_and_hit_test() {
        let (w, h) = (1120.0, 760.0);
        let r = address_rect(w, 0.0);
        assert_eq!(r, (182.0, 44.0, 928.0, 30.0));
        // Right margin 10, 6px gap from the last button (146..176 -> 182..).
        assert_eq!(r.0 + r.2, w - 10.0);
        assert_eq!(action_at(184.0, 59.0, w, h, 0.0, false, false, 1), MenuAction::Address);
        assert_eq!(action_at(1095.0, 59.0, w, h, 0.0, false, false, 1), MenuAction::Address);
        assert_eq!(action_at(179.0, 59.0, w, h, 0.0, false, false, 1), MenuAction::PassToPage);
        assert_eq!(action_at(300.0, 42.0, w, h, 0.0, false, false, 1), MenuAction::PassToPage);
        // Above ADDR_Y but inside tab bar: handled by tab bar, never page.
        assert_ne!(action_at(300.0, 37.0, w, h, 0.0, false, false, 1), MenuAction::PassToPage);
        // Corner outside capsule rounding passes through to page.
        assert_eq!(action_at(182.5, 44.5, w, h, 0.0, false, false, 1), MenuAction::PassToPage);
        assert!(!is_pointer_action(&MenuAction::Address));

        // When drawer opens, address moves with content and clicks hit scrim/drawer, not the field.
        let dx = content_x_offset(1.0, w);
        assert_eq!(address_rect(w, 1.0).0, 182.0 + dx);
        assert_eq!(
            action_at(dx + 120.0, 59.0, w, h, 1.0, true, false, 1),
            MenuAction::Dismiss
        );
        let mid_pill = address_rect(w, 0.5);
        assert_eq!(
            action_at(mid_pill.0 + 30.0, 59.0, w, h, 0.5, true, false, 1),
            MenuAction::Dismiss
        );
    }

    #[test]
    fn tools_and_bookmarks_answer_where_they_are_drawn() {
        let (w, h) = (1000.0, 700.0);
        for (i, tool) in TOOLS.iter().enumerate() {
            let r = tool_rect(i, 0.0, w);
            assert_eq!(&action_at(r.0 + 15.0, r.1 + 15.0, w, h, 0.0, false, false, 1), tool);
            assert_eq!(action_at(content_x_offset(1.0, w) + r.0 + 15.0, r.1 + 15.0, w, h, 1.0, true, false, 1), MenuAction::Dismiss);
        }
        let r = mark_rect(1, w);
        assert_eq!(mark_at(r.0 + 30.0, r.1 + 10.0, (w, h), 2), Some(MenuAction::OpenMark(1)));
        assert_eq!(mark_at(r.0 + r.2 - 20.0, r.1 + 10.0, (w, h), 2), Some(MenuAction::RemoveMark(1)));
        assert_eq!(mark_at(r.0 + 30.0, r.1 + 10.0, (w, h), 1), None);
        assert!(mark_rect(marks_shown(99, h), w).1 + MARK_H > h - 72.0 && mark_rect(marks_shown(99, h) - 1, w).1 + MARK_H <= h - 72.0);
    }

    #[test]
    fn address_submit_matches_android_ime_go() {
        assert_eq!(address_submit_target("   "), None);
        assert_eq!(
            address_submit_target("https://example.com/a?b=1"),
            Some("https://example.com/a?b=1".to_owned())
        );
        assert_eq!(
            address_submit_target("http://example.com"),
            Some("http://example.com".to_owned())
        );
        assert_eq!(
            address_submit_target(" about:inicio "),
            Some("about:inicio".to_owned())
        );
        assert_eq!(
            address_submit_target("about:ajustes"),
            Some("about:ajustes".to_owned())
        );
        assert_eq!(
            address_submit_target("wikipedia.org"),
            Some("https://wikipedia.org".to_owned())
        );
        assert_eq!(
            address_submit_target("es.wikipedia.org/wiki/Rust"),
            Some("https://es.wikipedia.org/wiki/Rust".to_owned())
        );
        // Words without a dot or queries with spaces go to DuckDuckGo HTML endpoint.
        assert_eq!(
            address_submit_target("hola"),
            Some("https://html.duckduckgo.com/html/?q=hola".to_owned())
        );
        assert_eq!(
            address_submit_target("óxido y café"),
            Some(
                "https://html.duckduckgo.com/html/?q=%C3%B3xido%20y%20caf%C3%A9".to_owned()
            )
        );
    }

    #[test]
    fn address_editing_selection_caret_and_render() {
        let fonts = FontBook::new();
        let mut a = AddressUi::new();
        assert_eq!(AddressUi::display_for_url(HOME_URL), "");
        assert_eq!(AddressUi::display_for_url("https://x.dev/"), "https://x.dev/");

        a.set_url_display(HOME_URL);
        assert!(a.text.is_empty());
        a.focus_select_all();
        assert!(a.focused);
        for ch in "ñandú.com".chars() {
            assert!(a.insert_char(ch));
        }
        assert_eq!(a.text, "ñandú.com");
        // Caret at end; select last char with Shift+Left, backspace removes it cleanly at UTF-8 boundary.
        a.move_left(true);
        assert_eq!(a.selected_text().as_deref(), Some("m"));
        a.backspace(false);
        assert_eq!(a.text, "ñandú.co");

        // Paste single-line (strips newlines/tabs) replacing selection.
        a.select_all();
        a.insert_str("https://rust-lang.org/\n/es\t");
        assert_eq!(a.text, "https://rust-lang.org//es");

        // Move home, shift+right selects 'h', copy keeps it.
        a.move_home(false);
        a.move_right(true);
        assert_eq!(a.selected_text().as_deref(), Some("h"));

        // Caret visibility on narrow pill.
        a.move_end(false);
        a.ensure_caret_visible(&fonts, 120.0);
        assert!(a.scroll_x > 0.0);

        // Rendering: hint ink when empty & unfocused, white pill interior, no overflow outside radius.
        let mut pill = AddressUi::new();
        let mut c = Canvas::new(400, 130, 0xffff_ffff);
        c.fill_rect(0.0, 0.0, 400.0, 130.0, 0xff12_ab34);
        draw_address_pill(&mut c, &fonts, &pill, 0.0, 400.0);
        let fb = c.to_framebuffer();
        // Outside pill corner remains green; interior is white; hint draws gray pixels (#616975).
        assert_eq!(fb[(45 * 400 + 182) as usize], 0xff12_ab34);
        assert_eq!(fb[(47 * 400 + 250) as usize], 0xffff_ffff);
        let hint_ink = (46..72)
            .flat_map(|y| (194..380).map(move |x| (y * 400 + x) as usize))
            .filter(|&i| (fb[i] >> 16) & 0xff < 0x80 && (fb[i] >> 8) & 0xff < 0x90)
            .count();
        assert!(hint_ink > 40, "hint text not rendered ({hint_ink})");

        pill.focus_select_all();
        let c2 = {
            let mut c = Canvas::new(400, 130, 0xffffffff);
            draw_address_pill(&mut c, &fonts, &pill, 0.0, 400.0);
            c
        };
        assert_ne!(c.to_framebuffer(), c2.to_framebuffer()); // caret adds blue pixels
    }

    #[test]
    fn address_cap_height_distinguishes_uppercase() {
        let fonts = FontBook::new();
        let top_row = |s: &str| {
            let mut a = AddressUi::new();
            a.set_url_display(s);
            let mut c = Canvas::new(400, 130, 0xffffffff);
            draw_address_pill(&mut c, &fonts, &a, 0.0, 400.0);
            let fb = c.to_framebuffer();
            (46..74)
                .find(|&y| {
                    (196..208).any(|x| (fb[y * 400 + x] >> 16) & 0xff < 100)
                })
                .unwrap()
        };
        assert!(top_row("X") < top_row("x"), "uppercase X rises above lowercase x");
    }

    #[test]
    fn tab_bar_pills_window_buttons_and_drag_strip() {
        let (w, h) = (1120.0, 760.0);
        let l = tab_bar_layout(w, 3);
        assert_eq!(l.tabs.len(), 3);
        assert_eq!(l.min_btn, (w - 138.0, 0.0, 46.0, TAB_BAR_H));
        assert_eq!(l.max_btn, (w - 92.0, 0.0, 46.0, TAB_BAR_H));
        assert_eq!(l.close_btn, (w - 46.0, 0.0, 46.0, TAB_BAR_H));

        // Right-most buttons.
        assert_eq!(
            action_at(w - 10.0, 19.0, w, h, 0.0, false, false, 3),
            MenuAction::WinClose
        );
        assert_eq!(
            action_at(w - 70.0, 19.0, w, h, 0.0, false, false, 3),
            MenuAction::WinMaximizeRestore
        );
        assert_eq!(
            action_at(w - 120.0, 19.0, w, h, 0.0, false, false, 3),
            MenuAction::WinMinimize
        );

        // Tab pill bodies vs their own `×` vs `+` pill.
        for i in 0..3 {
            let r = l.tabs[i].pill;
            let cx = r.0 + 24.0;
            assert_eq!(
                tab_bar_action_at(cx, r.1 + r.3 * 0.5, w, 3),
                Some(MenuAction::TabBarSelect(i))
            );
            let cr = l.tabs[i].close.unwrap();
            assert_eq!(
                tab_bar_action_at(cr.0 + 10.0, cr.1 + 10.0, w, 3),
                Some(MenuAction::TabBarClose(i))
            );
        }
        assert_eq!(
            tab_bar_action_at(l.plus.0 + 17.0, l.plus.1 + 14.0, w, 3),
            Some(MenuAction::TabBarNewTab)
        );

        // Empty strip between `+` and window buttons drags the window (arrow cursor).
        let drag_x = (l.plus.0 + l.plus.2 + l.min_btn.0) * 0.5;
        assert_eq!(
            action_at(drag_x, 19.0, w, h, 0.0, false, false, 3),
            MenuAction::DragWindow
        );
        assert!(!is_pointer_action(&MenuAction::DragWindow));
        assert_eq!(tab_bar_action_at(drag_x, TAB_BAR_H, w, 3), None);
        assert_eq!(tab_bar_action_at(drag_x, -1.0, w, 3), None);

        // Bar stays interactive above drawer and scrim.
        assert_eq!(
            action_at(w - 10.0, 19.0, w, h, 1.0, true, false, 3),
            MenuAction::WinClose
        );
        assert_eq!(
            action_at(l.tabs[1].pill.0 + 20.0, 19.0, w, h, 1.0, true, true, 3),
            MenuAction::TabBarSelect(1)
        );

        // Narrow window: pills never overlap `+` or window buttons.
        let narrow = tab_bar_layout(360.0, 30);
        for t in &narrow.tabs {
            assert!(t.pill.0 + t.pill.2 <= narrow.plus.0 + 0.01);
            assert!(t.pill.2 >= TAB_PILL_MIN_W - 0.01);
        }
        assert!(narrow.plus.0 + narrow.plus.2 <= narrow.min_btn.0);
        assert!(narrow.min_btn.0 >= 0.0);

        // Rendering: pills drawn, close hover turns red with white cross, max icon changes with state.
        let tabs = vec![
            ("Inicio".to_owned(), true),
            ("Rust".to_owned(), false),
            ("Docs".to_owned(), false),
        ];
        let mut c1 = Canvas::new(w as u32, 60, 0xffffffff);
        draw_tab_bar(&mut c1, &FontBook::new(), w, &tabs, false, (0.0, 0.0), None);
        let mut c2 = Canvas::new(w as u32, 60, 0xffffffff);
        draw_tab_bar(&mut c2, &FontBook::new(), w, &tabs, true, (0.0, 0.0), None);
        assert_ne!(c1.to_framebuffer(), c2.to_framebuffer());

        let mut c3 = Canvas::new(w as u32, 60, 0xffffffff);
        draw_tab_bar(
            &mut c3,
            &FontBook::new(),
            w,
            &tabs,
            false,
            (l.close_btn.0 + 8.0, 8.0),
            None,
        );
        let fb3 = c3.to_framebuffer();
        let bg_hover = fb3[(6 * w as u32 + (l.close_btn.0 as u32 + 6)) as usize];
        assert_eq!(bg_hover, 0xffe8_1123, "close hover background is Windows red");
        let active_bg = fb3[(8 * w as u32 + (l.tabs[0].pill.0 as u32 + 40)) as usize];
        let idle_bg = fb3[(8 * w as u32 + (l.tabs[1].pill.0 as u32 + 40)) as usize];
        assert_eq!(active_bg, 0xffff_ffff, "active tab pill is white");
        assert_ne!(idle_bg, 0xffff_ffff, "inactive tab pill is tinted");
    }

    #[test]
    fn ellipsize_truncates_to_width() {
        let fonts = FontBook::new();
        let key = FontKey::new(16.0, false, false, false);
        let s = ellipsize(&fonts, key, "Una pestaña con un título extremadamente largo", 120.0);
        assert!(s.ends_with('…'));
        assert!(fonts.measure(key, &s) <= 120.0);
        assert_eq!(ellipsize(&fonts, key, "Corta", 200.0), "Corta");
    }
}
