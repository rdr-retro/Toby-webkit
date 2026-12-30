//! Toby nav desktop shell: 100 % Rust GUI in the same process as the engine.
//!
//! No Tk, no native widgets, no toolbars or native address bar: the top chrome
//! (circular menu button, drawer and Android's `address` pill) is drawn in
//! software by `chrome.rs`. The native window only presents `0xFFRRGGBB` pixels
//! produced by `paint::Canvas`.
//!
//! Controls:
//!   Mouse wheel / Up / Down / PageUp / PageDown / Home / End / Space : scroll
//!   Click on a link / hand cursor over links                         : navigate
//!   Top-left circular button (Android ic_menu)                       : menu
//!   Address pill / Ctrl+L                                            : focus URL / search field
//!   Enter (in address pill)                                          : go to URL, https:// domain or DuckDuckGo
//!   Ctrl+A / Ctrl+C / Ctrl+X / Ctrl+V (in address pill)              : select/copy/cut/paste
//!   Esc (in address pill)                                            : stop editing (or close menu)
//!   Inside menu: Inicio, Ajustes, Nueva pestaña, Pestañas            : actions
//!   Esc / click outside drawer                                       : close menu
//!   Alt+Left / Backspace                                             : back
//!   F5 / Ctrl+R                                                      : reload
//!   Ctrl+Q                                                           : quit
//!
//! CLI:
//!   asteroid-desktop [URL]
//!   asteroid-desktop --screenshot out.png [--size WxH] [--wait MS] [URL]
//!   asteroid-desktop --self-test

#![allow(dead_code)]

#[path = "../vm/web.rs"]
mod web;

mod gui {
    #[derive(Debug, Clone, Default)]
    pub struct TextRun {
        pub start: usize,
        pub end: usize,
        pub color: Option<u32>,
        pub size: Option<f32>,
        pub bold: bool,
        pub underline: bool,
        pub strike: bool,
    }
}

#[path = "net.rs"]
mod android;

mod chrome;
mod marks;
mod fields;
mod fonts;
mod flow;
mod layout;
mod paint;
mod window;
mod woff;

use chrome::MenuAction;
use fields::{field_at, FieldRect, Fields, Outcome};
use fonts::FontBook;
use layout::{compute_layout, paint_page, Fragment, LinkRect, Tree};
use paint::Canvas;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use tiny_skia::Pixmap;
use window::{CursorShape, Event, Key, Window};

const DEFAULT_URL: &str = "https://www.google.com/";
const MAX_HISTORY: usize = 15;
const WHEEL_STEP: f32 = 60.0;

/// Lo que hace el navegador tras un suceso si la página no lo impide.
#[derive(Debug, Clone)]
enum After {
    Nothing,
    Follow(String),
    Press(usize, Option<(f32, f32, f32, f32)>),
    Send(web::forms::Request),
}

type Load = (u64, android::Ask, (f32, f32));

enum WorkerMsg {
    Stage {
        page_id: u64,
        page: web::Page,
        url: String,
    },
    Done {
        page_id: u64,
        result: Result<android::Loaded, String>,
    },
}

struct PageView {
    page_title: String,
    tree: Tree,
}

#[derive(Clone)]
struct TabState {
    url: String,
    history: Vec<String>,
    hist_index: usize,
    title: String,
    scroll_y: f32,
}

impl TabState {
    fn fresh() -> Self {
        Self {
            url: chrome::HOME_URL.to_owned(),
            history: vec![chrome::HOME_URL.to_owned()],
            hist_index: 0,
            title: String::new(),
            scroll_y: 0.0,
        }
    }
}

type NewFace = (u64, web::FontFace, Option<Vec<u8>>);

struct Browser {
    jar: PathBuf,
    fonts: FontBook,
    /// Fuentes de la página: las pedidas, y por dónde llegan.
    faces: Vec<web::FontFace>,
    asked_faces: Vec<web::FontFace>,
    face_line: (mpsc::Sender<NewFace>, mpsc::Receiver<NewFace>),
    history: Vec<String>,
    /// Qué página puso cada paso: varios pueden ser de la misma.
    docs: Vec<u64>,
    hist_index: usize,
    current_url: String,
    page_bg: Option<u32>,
    page_id: u64,
    latest_id: Arc<AtomicU64>,
    view: Option<PageView>,
    images: HashMap<String, image::RgbaImage>,
    image_dims: HashMap<String, (u32, u32)>,
    pending_images: HashSet<String>,
    pixmap_cache: HashMap<String, Pixmap>,
    frags: Vec<Fragment>,
    root: usize,
    links: Vec<LinkRect>,
    fields: Fields,
    /// Página a la que pertenece lo escrito.
    fields_page: u64,
    seen: Vec<FieldRect>,
    /// Qué elemento hay en cada sitio y qué zonas se desplazan por dentro.
    hits: Vec<((f32, f32, f32, f32), usize)>,
    scrollers: Vec<layout::Scroller>,
    /// Scripts de la página abierta, que siguen atendiendo.
    open: Option<web::OpenPage>,
    /// Lo que se hará cuando la página conteste a un suceso.
    waiting: Option<(u64, Instant, After)>,
    sent: u64,
    told: Option<usize>,
    /// Medida que conoce la página, y desde cuándo la ventana tiene la suya.
    told_size: (u32, u32),
    size_since: (Instant, (u32, u32)),
    /// Lo último que sabe la página de sus medidas, el desplazamiento y el ratón.
    told_boxes: Vec<(String, [f32; 4])>,
    told_scroll: f32,
    told_mouse: (f32, f32),
    /// Elemento donde se ha apretado el botón, si la página ya lo sabe.
    held: Option<String>,
    held_at: (f32, f32),
    new_images: Vec<(String, u32, u32)>,
    /// Elemento que la página quiere que se vea, en cuanto esté colocado.
    reveal: Option<String>,
    /// Última vez que la persona ha tocado la página.
    touched: Option<Instant>,
    content_height: f32,
    scroll_y: f32,
    loading: bool,
    loading_since: Instant,
    error: Option<String>,
    layout_dirty: bool,
    /// Hay que volver a pintar la página.
    paint_dirty: bool,
    /// Solo ha cambiado la barra o el menú: la página ya pintada vale.
    chrome_dirty: bool,
    page_layer: Option<Canvas>,
    win_size: (u32, u32),
    req_tx: mpsc::Sender<Load>,
    img_tx: mpsc::Sender<android::ImageLoaded>,
    menu: chrome::MenuUi,
    mouse: (f32, f32),
    tabs: Vec<TabState>,
    current_tab: usize,
    restore_scroll: Option<f32>,
    addr: chrome::AddressUi,
    marks: marks::Marks,
    mouse_down: bool,
    maximized: bool,
    quit_requested: bool,
}

fn link_at(links: &[LinkRect], x: f32, y: f32) -> Option<String> {
    for (lx, ly, rx, by, url) in links.iter().rev() {
        if x >= *lx && x <= *rx && y >= *ly && y <= *by {
            return Some(url.clone());
        }
    }
    None
}

fn prepare_jar() -> PathBuf {
    let path = android::private_dir().join("cookies.txt");
    if !path.exists() {
        let _ = fs::write(&path, "# Netscape HTTP Cookie File\n");
    }
    path
}

fn spawn_worker(
    jar: PathBuf,
    latest_id: Arc<AtomicU64>,
    stage_tx: mpsc::Sender<WorkerMsg>,
) -> mpsc::Sender<Load> {
    let (req_tx, req_rx) = mpsc::channel::<Load>();
    std::thread::Builder::new()
        .name("asteroid-loader".into())
        .spawn(move || {
            while let Ok((req_id, ask, vp)) = req_rx.recv() {
                if latest_id.load(Ordering::Relaxed) != req_id {
                    continue;
                }
                let latest_c = Arc::clone(&latest_id);
                let tx_c = stage_tx.clone();
                let res = android::load_with(&ask, &jar, vp, true, |page, final_url| {
                    if latest_c.load(Ordering::Relaxed) == req_id {
                        let _ = tx_c.send(WorkerMsg::Stage {
                            page_id: req_id,
                            page: page.clone(),
                            url: final_url.to_owned(),
                        });
                    }
                });
                if latest_id.load(Ordering::Relaxed) != req_id {
                    continue;
                }
                if stage_tx
                    .send(WorkerMsg::Done {
                        page_id: req_id,
                        result: res,
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .expect("spawn loader thread");
    req_tx
}

impl Browser {
    fn new(
        jar: PathBuf,
        fonts: FontBook,
        latest_id: Arc<AtomicU64>,
        req_tx: mpsc::Sender<Load>,
        img_tx: mpsc::Sender<android::ImageLoaded>,
        size: (u32, u32),
    ) -> Self {
        Self {
            jar,
            fonts,
            faces: Vec::new(),
            asked_faces: Vec::new(),
            face_line: mpsc::channel(),
            history: Vec::new(),
            docs: Vec::new(),
            hist_index: 0,
            current_url: String::new(),
            page_bg: None,
            page_id: 0,
            latest_id,
            view: None,
            images: HashMap::new(),
            image_dims: HashMap::new(),
            pending_images: HashSet::new(),
            pixmap_cache: HashMap::new(),
            frags: Vec::new(),
            root: 0,
            links: Vec::new(),
            fields: Fields::default(),
            fields_page: 0,
            seen: Vec::new(),
            hits: Vec::new(),
            scrollers: Vec::new(),
            open: None,
            waiting: None,
            sent: 0,
            told: None,
            told_size: size,
            size_since: (Instant::now(), size),
            told_boxes: Vec::new(),
            told_scroll: 0.0,
            told_mouse: (-100.0, -100.0),
            held: None,
            held_at: (0.0, 0.0),
            new_images: Vec::new(),
            reveal: None,
            touched: None,
            content_height: 0.0,
            scroll_y: 0.0,
            loading: false,
            loading_since: Instant::now(),
            error: None,
            layout_dirty: true,
            paint_dirty: true,
            chrome_dirty: true,
            page_layer: None,
            win_size: size,
            req_tx,
            img_tx,
            menu: chrome::MenuUi::new(),
            mouse: (-100.0, -100.0),
            tabs: vec![TabState::fresh()],
            current_tab: 0,
            restore_scroll: None,
            addr: chrome::AddressUi::new(),
            marks: marks::Marks::default(),
            mouse_down: false,
            maximized: false,
            quit_requested: false,
        }
    }

    fn max_scroll(&self) -> f32 {
        (self.content_height - self.win_size.1 as f32).max(0.0)
    }

    fn live_title(&self) -> String {
        match &self.view {
            Some(v) if !v.page_title.trim().is_empty() => v.page_title.trim().to_owned(),
            _ if !self.current_url.is_empty() => self.current_url.clone(),
            _ => "Toby nav".to_owned(),
        }
    }

    fn remember_tab(&mut self) {
        if self.current_url.is_empty() {
            return;
        }
        let title = self.live_title();
        if let Some(t) = self.tabs.get_mut(self.current_tab) {
            t.url = self.current_url.clone();
            t.history = self.history.clone();
            t.hist_index = self.hist_index;
            t.scroll_y = self.scroll_y;
            t.title = title;
        }
    }

    /// Mirrors `switchTab` in `WebActivity.java`: closes menu, restores the
    /// tab history and URL (or opens `about:inicio` for a brand new tab).
    /// Caller must invoke `remember_tab` beforehand if the outgoing tab is kept.
    fn switch_tab(&mut self, index: usize, win: Option<&Window>) {
        if index >= self.tabs.len() {
            return;
        }
        self.menu.close();
        self.current_tab = index;
        let tab = self.tabs[index].clone();
        if tab.history.is_empty() || tab.url.is_empty() {
            self.history.clear();
            self.hist_index = 0;
            self.restore_scroll = Some(0.0);
            self.navigate(chrome::HOME_URL, true, win);
        } else {
            self.history = tab.history;
            self.hist_index = tab.hist_index.min(self.history.len() - 1);
            self.restore_scroll = Some(tab.scroll_y);
            self.navigate(&tab.url, false, win);
        }
    }

    fn new_tab(&mut self, win: Option<&Window>) {
        self.remember_tab();
        self.tabs.push(TabState {
            url: String::new(),
            history: Vec::new(),
            ..TabState::fresh()
        });
        let last = self.tabs.len() - 1;
        self.switch_tab(last, win);
    }

    fn select_tab(&mut self, index: usize, win: Option<&Window>) {
        if index >= self.tabs.len() {
            return;
        }
        if index == self.current_tab {
            self.menu.close();
        } else {
            self.remember_tab();
            self.switch_tab(index, win);
        }
    }

    /// Mirrors the `×` listener of `showTabs` in `WebActivity.java` (drawer list:
    /// closing a background tab opens the tabs list).
    fn close_tab(&mut self, index: usize, win: Option<&Window>) {
        self.close_tab_inner(index, win, true);
    }

    /// `×` of a top-bar tab pill: never opens the drawer's tabs list when
    /// closing a background tab.
    fn close_tab_from_bar(&mut self, index: usize, win: Option<&Window>) {
        self.close_tab_inner(index, win, false);
    }

    fn close_tab_inner(&mut self, index: usize, win: Option<&Window>, open_list: bool) {
        if index >= self.tabs.len() {
            return;
        }
        if index != self.current_tab {
            self.remember_tab();
        }
        self.tabs.remove(index);
        if self.tabs.is_empty() {
            self.tabs.push(TabState {
                url: String::new(),
                history: Vec::new(),
                ..TabState::fresh()
            });
        }
        if index == self.current_tab {
            let target = index.min(self.tabs.len() - 1);
            self.switch_tab(target, win);
        } else {
            if index < self.current_tab {
                self.current_tab -= 1;
            }
            if open_list {
                self.menu.tabs_view = true;
            }
            self.menu.dirty = true;
        }
        self.paint_dirty = true;
    }

    fn tab_labels(&self) -> Vec<(String, bool)> {
        self.tabs
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let active = i == self.current_tab;
                let label = if active {
                    self.live_title()
                } else if t.title.trim().is_empty() {
                    if t.url.is_empty() {
                        chrome::HOME_URL.to_owned()
                    } else {
                        t.url.clone()
                    }
                } else {
                    t.title.clone()
                };
                (label, active)
            })
            .collect()
    }

    fn menu_action_at(&self, x: f32, y: f32) -> MenuAction {
        let act = chrome::action_at(
            x,
            y,
            self.win_size.0 as f32,
            self.win_size.1 as f32,
            self.menu.progress,
            self.menu.open,
            self.menu.tabs_view,
            self.tabs.len(),
        );
        if act == MenuAction::Swallow && self.menu.progress >= 1.0 && !self.menu.tabs_view {
            let win = (self.win_size.0 as f32, self.win_size.1 as f32);
            return chrome::mark_at(x, y, win, self.marks.list.len()).unwrap_or(act);
        }
        act
    }

    fn bar(&self) -> chrome::Bar {
        chrome::Bar {
            back: self.hist_index > 0,
            forward: self.hist_index + 1 < self.history.len(),
            spin: self.loading.then(|| self.loading_since.elapsed().as_secs_f32()),
            star: self.current_url.contains("://").then(|| self.marks.has(&self.current_url)),
            marks: self.marks.list.iter().map(|m| m.1.clone()).collect(),
        }
    }

    fn handle_menu_action(&mut self, action: MenuAction, x: f32, y: f32, win: Option<&Window>) {
        match action {
            MenuAction::PassToPage => {
                if self.addr.focused {
                    self.addr.unfocus();
                    self.chrome_dirty = true;
                }
                let list = self.fields.popup.as_ref().map(|p| p.control);
                if self.fields.popup_click(self.win_size, x, y) {
                    self.fields.pressed = None;
                    if let Some(i) = list { self.chosen(i, win) }
                    return;
                }
                let pressed = self.fields.pressed.take();
                self.click(x, y, pressed, win);
            }
            MenuAction::Swallow | MenuAction::ResizeDrawer => {}
            MenuAction::ToggleButton => {
                // WebActivity.setMenu: `if (open) stopEditing();`
                if !self.menu.open {
                    self.addr.unfocus();
                }
                self.menu.toggle();
            }
            // Focus/caret placement happens on MouseDown (`handle_mouse_down`)
            // so click-and-drag selection works like a real text field.
            MenuAction::Address => {}
            MenuAction::Dismiss => self.menu.close(),
            MenuAction::Back => self.go_back(win),
            MenuAction::Forward => self.go_forward(win),
            MenuAction::Reload => self.reload(win),
            MenuAction::Star => {
                if self.bar().star.is_some() {
                    self.marks.toggle(&self.current_url, &self.live_title());
                }
            }
            MenuAction::OpenMark(i) => {
                if let Some(url) = self.marks.list.get(i).map(|m| m.0.clone()) {
                    self.menu.close();
                    self.navigate(&url, true, win);
                }
            }
            MenuAction::RemoveMark(i) => self.marks.remove(i),
            MenuAction::Home => {
                self.menu.close();
                self.navigate(chrome::HOME_URL, true, win);
            }
            MenuAction::Settings => {
                self.menu.close();
                self.navigate(chrome::SETTINGS_URL, true, win);
            }
            MenuAction::NewTab => self.new_tab(win),
            MenuAction::ShowTabs => self.menu.toggle_tabs_view(),
            MenuAction::CloseTabsView => self.menu.hide_tabs_view(),
            MenuAction::SelectTab(i) => self.select_tab(i, win),
            MenuAction::CloseTab(i) => self.close_tab(i, win),
            MenuAction::TabBarSelect(i) => self.select_tab(i, win),
            MenuAction::TabBarClose(i) => self.close_tab_from_bar(i, win),
            MenuAction::TabBarNewTab => self.new_tab(win),
            MenuAction::WinMinimize => {
                if let Some(w) = win {
                    w.minimize();
                }
            }
            MenuAction::WinMaximizeRestore => {
                if let Some(w) = win {
                    w.toggle_maximize();
                    self.maximized = w.is_maximized();
                    self.paint_dirty = true;
                }
            }
            MenuAction::WinClose => {
                self.quit_requested = true;
            }
            MenuAction::DragWindow => {}
        }
    }

    fn scroll_by(&mut self, delta: f32) {
        let next = (self.scroll_y + delta).clamp(0.0, self.max_scroll());
        if (next - self.scroll_y).abs() > 0.01 {
            self.scroll_y = next;
            self.paint_dirty = true;
        }
    }

    /// Control bajo el ratón; mientras carga otra página ya no valen.
    fn live_field(&self, x: f32, y: f32) -> Option<&FieldRect> {
        if self.fields_page != self.page_id { return None }
        let top = self.hit(x, y)?;
        let owner = self.view.as_ref()?.tree.elems.get(top)?.control;
        field_at(&self.seen, x, y).filter(|r| r.control < self.fields.controls.len() && owner == Some(r.control))
    }

    /// Elemento que se ve en ese sitio.
    fn hit(&self, x: f32, y: f32) -> Option<usize> {
        if self.fields_page != self.page_id { return None }
        self.hits.iter().rev().find(|(r, _)| x >= r.0 && x <= r.2 && y >= r.1 && y <= r.3).map(|h| h.1)
    }

    fn handle_of(&self, n: usize) -> Option<String> {
        self.view.as_ref()?.tree.elems.get(n).map(|e| e.handle.clone()).filter(|h| !h.is_empty())
    }

    fn click(&mut self, x: f32, y: f32, pressed: Option<usize>, win: Option<&Window>) {
        let Some(n) = self.hit(x, y) else { return };
        let Some(link) = self.view.as_ref().map(|v| v.tree.elems[n].link.clone()) else { return };
        let field = self.live_field(x, y).filter(|r| pressed == Some(r.control)).map(|r| (r.control, r.elem.map(|_| r.area)));
        let after = match field {
            Some((i, area)) => After::Press(i, area.or_else(|| self.seen.iter().find(|r| r.control == i && r.elem.is_some()).map(|r| r.area))),
            None if !link.is_empty() => After::Follow(link),
            None => After::Nothing,
        };
        let Some(target) = self.handle_of(n).filter(|_| self.open.is_some()) else { return self.finish(after, win) };
        let mut form = None;
        if let After::Press(i, _) = &after {
            let c = self.fields.controls[*i].clone();
            if c.disabled { return }
            // Una lista la abre la ventana; casillas y opciones las cambia la página.
            if c.tag == "select" { self.finish(after.clone(), win) }
            if c.submits() { form = c.form.and_then(|f| self.fields.form_handle(f)) }
        }
        let after = match after {
            After::Press(i, _) if !self.fields.controls[i].submits() && self.fields.controls[i].kind != "reset" => After::Nothing,
            a => a,
        };
        // Un clic empieza y acaba en el mismo sitio, aunque la página haya cambiado
        // el elemento mientras tanto.
        let far = (x - self.held_at.0).hypot(y - self.held_at.1) > 5.0;
        let held = match self.held.take() { Some(h) if h != target && far => { self.held = Some(h); return } h => h.is_some() };
        self.tell(web::live::Act::Click { target, at: (x, y - chrome::TOP_PAD), form, held }, after, win);
    }

    /// Cuenta un suceso a la página y deja pendiente lo de después.
    fn tell(&mut self, act: web::live::Act, after: After, win: Option<&Window>) {
        if !matches!(act, web::live::Act::Resize(_)) { self.touched = Some(Instant::now()) }
        match self.open.as_mut().and_then(|o| o.send(act)) {
            Some(n) => {
                self.sent = n;
                if !matches!(after, After::Nothing) { self.waiting = Some((n, Instant::now(), after)) }
            }
            None => self.finish(after, win),
        }
    }

    fn finish(&mut self, after: After, win: Option<&Window>) {
        match after {
            After::Nothing => {}
            After::Follow(link) => {
                if let Some(id) = self.inside(&link) {
                    if let Some(y) = self.view.as_ref().and_then(|v| layout::top_of(&v.tree, &self.frags, self.root, &id)) {
                        self.scroll_y = y.clamp(0.0, self.max_scroll());
                        self.paint_dirty = true;
                    }
                } else if !link.starts_with("javascript:") {
                    self.follow(&link, win);
                }
            }
            After::Press(i, area) => {
                let base = self.current_url.clone();
                let done = self.fields.activate(i, area, &base);
                self.settle(done, win);
            }
            After::Send(r) => self.settle(Outcome::Send(r), win),
        }
    }

    /// Sitio de esta misma página al que lleva un enlace con `#`.
    fn inside(&self, link: &str) -> Option<String> {
        let (page, id) = link.split_once('#')?;
        let here = self.current_url.split('#').next().unwrap_or("");
        (page.is_empty() || page == here).then(|| String::from_utf8_lossy(&android::percent_decode(id)).into_owned())
    }

    /// Sitio de la página: al lado del menú lateral si está abierto.
    fn page_size(&self) -> (u32, u32) {
        let (w, h) = self.win_size;
        let menu = if self.menu.open { chrome::menu_offset(w as f32).round() as u32 } else { 0 };
        (w.saturating_sub(menu).max(1), h)
    }

    /// Cuando la medida se queda quieta, la página aplica sus reglas de ancho.
    fn tell_size(&mut self) {
        let now = self.page_size();
        if self.size_since.1 != now {
            self.size_since = (Instant::now(), now);
            self.layout_dirty = true;
        }
        if now != self.told_size && self.size_since.0.elapsed() >= Duration::from_millis(80) && self.open.is_some() {
            self.told_size = now;
            self.tell(web::live::Act::Resize(page_room(now)), After::Nothing, None);
        }
    }

    /// Lo que la página conviene que sepa, sin esperar respuesta.
    fn whisper(&mut self, act: web::live::Act) {
        if let Some(o) = self.open.as_mut() { let _ = o.send(act); }
    }
    fn tell_rest(&mut self) {
        if self.open.is_none() || self.loading { return }
        if (self.scroll_y - self.told_scroll).abs() > 0.5 {
            self.told_scroll = self.scroll_y;
            self.whisper(web::live::Act::Scroll(self.scroll_y));
        }
        if self.mouse != self.told_mouse && !self.menu.is_active() {
            self.told_mouse = self.mouse;
            let (x, y) = self.mouse;
            if let Some(target) = self.hit(x, y).and_then(|n| self.handle_of(n)) { self.whisper(web::live::Act::Hover { target, at: (x, y - chrome::TOP_PAD), down: self.held.is_some() }) }
        }
        if !self.new_images.is_empty() {
            let list = std::mem::take(&mut self.new_images);
            self.whisper(web::live::Act::Images(list));
        }
    }
    /// Con la página recién colocada, le dice dónde está cada cosa.
    fn tell_boxes(&mut self) {
        let Some(view) = self.view.as_ref().filter(|_| self.fields_page == self.page_id) else { return };
        if self.open.is_none() && self.reveal.is_none() { return }
        let list = layout::boxes(&view.tree, &self.frags, self.root);
        if let Some(y) = self.reveal.take().and_then(|h| list.iter().find(|b| b.0 == h).map(|b| b.1[1])) { self.restore_scroll = Some(y.max(0.0)) }
        if self.open.is_some() && list != self.told_boxes {
            self.told_boxes = list.clone();
            self.whisper(web::live::Act::Layout(list));
        }
    }
    /// Cumple lo que pide la página, si le toca pedirlo.
    fn grant(&mut self, wish: web::live::Wish, win: Option<&Window>) {
        use web::live::Wish;
        match wish {
            Wish::ScrollTo(y) => { self.restore_scroll = Some(y.max(0.0)); self.paint_dirty = true }
            Wish::Reveal(h) => { self.reveal = Some(h); self.layout_dirty = true }
            Wish::Focus(h) if !self.addr.focused => {
                let at = h.and_then(|h| self.fields.controls.iter().position(|c| c.handle == h));
                match at { Some(i) => self.fields.focus_on(i), None => { self.fields.blur(); } }
                self.told = self.fields.focus.as_ref().map(|f| f.control);
                self.paint_dirty = true;
            }
            // Solo se copia por algo que ha hecho la persona, no porque la página quiera.
            Wish::Copy(s) if self.touched.is_some_and(|t| t.elapsed() < Duration::from_secs(5)) => if let Some(w) = win { w.set_clipboard(&s) },
            Wish::Back(n) => {
                let to = self.hist_index as i64 + n as i64;
                if n != 0 && to >= 0 { self.go_to(to as usize, win) }
            }
            Wish::Moved(url, step) => self.renamed(url, step),
            Wish::Focus(_) | Wish::Copy(_) => {}
        }
    }
    /// La página cambia su dirección sin cargar otra: solo dentro de su sitio.
    fn renamed(&mut self, url: String, step: web::live::Step) {
        use web::live::Step;
        if web::ecma::net::origin(&url).is_none() || web::ecma::net::origin(&url) != web::ecma::net::origin(&self.current_url) { return }
        self.docs.resize(self.history.len(), 0);
        match step {
            Step::New => {
                self.history.truncate(self.hist_index + 1);
                self.docs.truncate(self.hist_index + 1);
                self.history.push(url.clone());
                self.docs.push(self.page_id);
                if self.history.len() > MAX_HISTORY { self.history.remove(0); self.docs.remove(0); }
                self.hist_index = self.history.len() - 1;
            }
            Step::Same => {}
            Step::Go(n) => { let to = self.hist_index as i64 + n as i64; if self.docs.get(to as usize) == Some(&self.page_id) { self.hist_index = to as usize } }
        }
        if let Some(slot) = self.history.get_mut(self.hist_index) { *slot = url.clone() }
        self.current_url = url.clone();
        self.sync_address_loaded(&url);
        self.chrome_dirty = true;
    }
    /// Va a otro sitio del historial. Si es de la página abierta, se lo pide a
    /// ella y no se vuelve a cargar.
    fn go_to(&mut self, to: usize, win: Option<&Window>) {
        if to >= self.history.len() || to == self.hist_index { return }
        let same = !self.loading && self.open.is_some() && self.docs.get(to) == Some(&self.page_id) && self.docs.get(self.hist_index) == Some(&self.page_id);
        let by = to as i32 - self.hist_index as i32;
        self.hist_index = to;
        let url = self.history[to].clone();
        if same && self.open.as_mut().is_some_and(|o| o.send(web::live::Act::Travel(by)).is_some()) {
            self.current_url = url.clone();
            self.sync_address_loaded(&url);
            self.chrome_dirty = true;
        } else { self.navigate(&url, false, win) }
    }

    /// Lo que ha cambiado en la página desde la última vez.
    fn handle_open(&mut self, win: Option<&Window>) {
        self.take_faces();
        self.tell_size();
        self.tell_rest();
        if let Some(wishes) = self.open.as_mut().and_then(|o| o.early.take()) {
            for w in wishes { self.grant(w, win) }
        }
        while let Some(u) = self.open.as_ref().and_then(|o| o.updates.try_recv().ok()) {
            let ready = u.seq >= self.sent;
            if let Some(page) = &u.page { self.refresh(page, ready) }
            let here = self.page_id;
            for w in u.wishes { self.grant(w, win) }
            if self.page_id != here { return }
            if let Some(url) = u.effects.navigation {
                self.waiting = None;
                let url = web::resolve_url(&self.current_url, &url);
                if self.inside(&url).is_none() || !url.contains('#') { self.follow(&url, win); return }
            }
            if let Some(h) = u.effects.submit {
                let base = self.current_url.clone();
                if let Some(f) = self.fields.form_at(&h) {
                    self.waiting = None;
                    let out = self.fields.submit(Some(f), None, &base);
                    self.settle(out, win);
                    return;
                }
            }
            if let (Some(ok), Some((n, _, after))) = (u.allowed, self.waiting.clone()) {
                if u.seq >= n {
                    self.waiting = None;
                    if ok { self.finish(after, win) }
                }
            }
            if u.page.is_some() { self.update_title(win) }
        }
        // Una página que no contesta no puede dejar muerto un enlace.
        if let Some((_, since, after)) = self.waiting.clone() {
            if since.elapsed() > Duration::from_secs(3) {
                self.waiting = None;
                self.finish(after, win);
            }
        }
    }

    /// Cambia la página abierta por su versión nueva sin perder el sitio.
    fn refresh(&mut self, page: &web::Page, ready: bool) {
        let url = self.current_url.clone();
        let scrolls: HashMap<String, f32> = self.view.iter().flat_map(|v| v.tree.elems.iter().filter(|e| e.scroll > 0.0).map(|e| (e.handle.clone(), e.scroll))).collect();
        if ready { self.fields.untouch() }
        self.apply_page(page, &url);
        if let Some(v) = &mut self.view {
            for e in &mut v.tree.elems {
                if let Some(s) = scrolls.get(&e.handle) { e.scroll = *s }
            }
        }
    }

    /// Enlace pulsado en la página: la siguiente sabe de dónde se viene.
    fn follow(&mut self, href: &str, win: Option<&Window>) {
        let ask = android::Ask { url: href.to_owned(), body: None, from: self.current_url.clone() };
        self.open(ask, true, win);
    }

    fn settle(&mut self, outcome: Outcome, win: Option<&Window>) {
        self.paint_dirty = true;
        if let Outcome::Send(r) = outcome {
            let ask = android::Ask { url: r.url, body: r.body, from: self.current_url.clone() };
            self.open(ask, true, win);
        }
    }

    /// Tecla para el campo donde se está escribiendo. `false`: no era suya.
    fn field_key(&mut self, key: Key, ctrl: bool, alt: bool, shift: bool, win: Option<&Window>) -> bool {
        if self.menu.is_active() || self.fields_page != self.page_id { return false }
        let Some(view) = &self.view else { return false };
        let mut clip = |text: Option<String>| match (text, win) {
            (Some(s), Some(w)) => { w.set_clipboard(&s); None }
            (None, Some(w)) => w.get_clipboard(),
            _ => None,
        };
        let base = self.current_url.clone();
        let before = self.fields.focus.as_ref().map(|f| (f.control, f.edit.text.clone()));
        let out = self.fields.key(key, ctrl, alt, shift, &view.tree, &self.fonts, &self.seen, &base, &mut clip);
        if out == Outcome::Ignored { return false }
        let at = before.as_ref().map(|b| b.0);
        let target = at.and_then(|i| self.fields.controls.get(i)).map(|c| c.handle.clone()).filter(|h| !h.is_empty() && self.open.is_some());
        match (out, target, before) {
            // Intro: la página decide antes si se envía.
            (Outcome::Send(r), Some(target), Some((i, _))) => {
                let c = &self.fields.controls[i];
                let form = c.form.and_then(|f| self.fields.form_handle(f));
                let button = c.form.and_then(|f| web::forms::default_button(&self.fields.controls, f)).map(|b| self.fields.controls[b].handle.clone());
                let act = if c.writable() { web::live::Act::Enter { target, button, form } } else { web::live::Act::Click { target, at: (0.0, 0.0), form, held: false } };
                self.tell(act, After::Send(r), win);
            }
            (Outcome::Done, Some(target), Some((i, old))) => {
                let c = &self.fields.controls[i];
                if c.writable() {
                    if c.value != old { let act = web::live::Act::Type { target, key: key_name(key, shift), value: c.value.clone() }; self.tell(act, After::Nothing, win) }
                    else if key == Key::Return { self.tell(web::live::Act::Enter { target, button: None, form: None }, After::Nothing, win) }
                } else if matches!(key, Key::Space | Key::Return) && !c.submits() && c.tag != "select" {
                    // La casilla la cambia la página; aquí ya se ve cambiada.
                    self.tell(web::live::Act::Click { target, at: (0.0, 0.0), form: None, held: false }, After::Nothing, win);
                } else if c.tag == "select" { self.chosen(i, win) }
            }
            (out, _, _) => self.settle(out, win),
        }
        self.paint_dirty = true;
        self.tell_focus();
        if key == Key::Tab { self.reveal() }
        true
    }

    fn chosen(&mut self, i: usize, win: Option<&Window>) {
        let c = &self.fields.controls[i];
        if let Some(at) = c.choices.iter().position(|o| o.2) {
            let act = web::live::Act::Choose { target: c.handle.clone(), at };
            self.tell(act, After::Nothing, win);
        }
    }

    /// Avisa a la página de en qué campo se está.
    fn tell_focus(&mut self) {
        let now = self.fields.focus.as_ref().map(|f| f.control);
        if now == self.told || self.open.is_none() { return }
        self.told = now;
        let act = match now.and_then(|i| self.fields.controls.get(i)) { Some(c) => web::live::Act::Focus(c.handle.clone()), None => web::live::Act::Blur };
        self.tell(act, After::Nothing, None);
    }

    /// Rueda sobre una zona que se desplaza por dentro, si le queda recorrido.
    fn scroll_inside(&mut self, x: f32, y: f32, by: f32) -> bool {
        let Some(view) = &mut self.view else { return false };
        for z in self.scrollers.iter().rev().filter(|z| x >= z.area.0 && x <= z.area.2 && y >= z.area.1 && y <= z.area.3) {
            let Some(e) = view.tree.elems.get_mut(z.elem) else { continue };
            let to = (e.scroll + by).clamp(0.0, z.most);
            if (to - e.scroll).abs() > 0.5 {
                e.scroll = to;
                self.paint_dirty = true;
                return true;
            }
        }
        false
    }

    /// Mueve la página para que se vea el campo elegido.
    fn reveal(&mut self) {
        let Some(i) = self.fields.focus.as_ref().map(|f| f.control) else { return };
        let Some(r) = self.seen.iter().find(|r| r.control == i && r.elem.is_some()).map(|r| r.area) else { return };
        let (top, bottom) = (chrome::TOP_PAD + 10.0, self.win_size.1 as f32 - 20.0);
        if r.1 < top { self.scroll_by(r.1 - top) } else if r.3 > bottom { self.scroll_by(r.3 - bottom) }
    }

    fn navigate(&mut self, target: &str, push_history: bool, win: Option<&Window>) {
        self.open(android::Ask { url: target.to_owned(), ..Default::default() }, push_history, win);
    }

    fn open(&mut self, ask: android::Ask, push_history: bool, win: Option<&Window>) {
        let target = ask.url.as_str();
        let target = target.trim();
        if target.is_empty() {
            return;
        }
        let resolved = if chrome::is_local_about(target)
            || target.starts_with("data:")
            || target.starts_with("about:")
            || target.contains("://")
        {
            target.to_owned()
        } else {
            web::resolve_url(&self.current_url, target)
        };
        if !resolved.starts_with("data:")
            && !chrome::is_local_about(&resolved)
            && !android::valid(&resolved)
        {
            self.error = Some(format!("Direccion no admitida: {resolved}"));
            self.paint_dirty = true;
            return;
        }

        if push_history {
            if self.hist_index + 1 < self.history.len() {
                self.history.truncate(self.hist_index + 1);
            }
            if self.history.last().map(|s| s.as_str()) != Some(resolved.as_str()) {
                self.history.push(resolved.clone());
                if self.history.len() > MAX_HISTORY {
                    self.history.remove(0);
                }
            }
            self.hist_index = self.history.len().saturating_sub(1);
        }

        // WebActivity.load(): `stopEditing(); address.setText(HOME.equals(url) ? "" : url);`
        self.addr.unfocus();
        self.addr.set_url_display(&resolved);
        self.current_url = resolved.clone();
        self.page_id = self.page_id.wrapping_add(1).max(1);
        self.docs.truncate(self.hist_index);
        self.docs.resize(self.history.len(), 0);
        if let Some(d) = self.docs.get_mut(self.hist_index) { *d = self.page_id }
        self.latest_id.store(self.page_id, Ordering::Relaxed);
        self.loading = true;
        self.loading_since = Instant::now();
        self.error = None;
        self.images.clear();
        self.fonts.clear_web();
        self.faces.clear();
        self.asked_faces.clear();
        self.image_dims.clear();
        self.pending_images.clear();
        self.pixmap_cache.clear();
        self.links.clear();
        self.scroll_y = 0.0;
        self.content_height = 0.0;
        if let Some(w) = win {
            w.set_title(&format!("Cargando {resolved} — Toby nav"));
        }
        self.told_size = self.page_size();
        let vp = page_room(self.told_size);
        self.fields.blur();
        self.open = None;
        self.waiting = None;
        self.told = None;
        self.told_boxes.clear();
        self.told_scroll = 0.0;
        self.new_images.clear();
        self.reveal = None;
        self.touched = None;
        self.held = None;
        self.sent = 0;
        let _ = self.req_tx.send((self.page_id, android::Ask { url: resolved, ..ask }, vp));
    }

    fn go_back(&mut self, win: Option<&Window>) {
        if self.hist_index > 0 { self.go_to(self.hist_index - 1, win) }
    }

    fn go_forward(&mut self, win: Option<&Window>) {
        self.go_to(self.hist_index + 1, win)
    }

    fn reload(&mut self, win: Option<&Window>) {
        let url = self.current_url.clone();
        self.navigate(&url, false, win);
    }

    fn update_title(&self, win: Option<&Window>) {
        let title = match &self.view {
            Some(v) if !v.page_title.trim().is_empty() => {
                format!("{} — Toby nav", v.page_title.trim())
            }
            _ => format!("{} — Toby nav", self.current_url),
        };
        let title = if self.loading {
            format!("{title} (cargando)")
        } else {
            title
        };
        if let Some(w) = win {
            w.set_title(&title);
        }
    }

    fn apply_page(&mut self, page: &web::Page, url: &str) {
        let tree = Tree::from_visuals(&page.visuals, url);
        let candidates = tree.image_candidates();
        let mut to_fetch = Vec::new();
        for key in candidates {
            if !self.images.contains_key(&key) && self.pending_images.insert(key.clone()) {
                to_fetch.push(key);
            }
        }
        if !to_fetch.is_empty() {
            android::fetch_images_async(
                to_fetch,
                url.to_owned(),
                Some(self.jar.clone()),
                self.page_id,
                self.img_tx.clone(),
            );
        }
        let old = std::mem::replace(&mut self.fields, Fields::new(&page.sending, &page.controls));
        if self.fields_page == self.page_id {
            self.fields.carry(old);
        }
        self.fields_page = self.page_id;
        self.seen.clear();
        self.page_bg = page.background;
        self.view = Some(PageView {
            page_title: page.title.clone(),
            tree,
        });
        self.faces = page.faces.clone();
        self.ask_faces();
        self.layout_dirty = true;
        self.paint_dirty = true;
    }

    /// Pide las fuentes que hacen falta para el texto que hay.
    fn ask_faces(&mut self) {
        let Some(view) = self.view.as_ref().filter(|_| !self.faces.is_empty()) else { return };
        for f in layout::faces_used(&view.tree, &self.faces) {
            if self.asked_faces.contains(&f) || self.asked_faces.len() >= 60 { continue }
            self.asked_faces.push(f.clone());
            let (tx, id) = (self.face_line.0.clone(), self.page_id);
            std::thread::spawn(move || { let data = android::fetch_font(&f.url); let _ = tx.send((id, f, data)); });
        }
    }
    fn take_faces(&mut self) {
        while let Ok((id, face, data)) = self.face_line.1.try_recv() {
            let Some(data) = data.filter(|_| id == self.page_id) else { continue };
            if self.fonts.add(&face, data) { (self.layout_dirty, self.paint_dirty) = (true, true) }
        }
    }

    fn handle_worker(&mut self, msg: WorkerMsg, win: &Window) {
        self.take_worker(msg, Some(win));
    }

    fn take_worker(&mut self, msg: WorkerMsg, win: Option<&Window>) {
        match msg {
            WorkerMsg::Stage {
                page_id,
                page,
                url,
            } => {
                if page_id != self.page_id {
                    return;
                }
                self.apply_page(&page, &url);
                self.update_title(win);
            }
            WorkerMsg::Done { page_id, result } => {
                if page_id != self.page_id {
                    return;
                }
                self.loading = false;
                match result {
                    Ok((page, final_url, open)) => {
                        self.open = open;
                        self.current_url = final_url.clone();
                        if let Some(slot) = self.history.get_mut(self.hist_index) {
                            *slot = final_url.clone();
                        }
                        // WebActivity.java line 610: only update if field is not focused.
                        self.sync_address_loaded(&final_url);
                        self.apply_page(&page, &final_url);
                        if !self.addr.focused && self.scroll_y == 0.0 {
                            self.fields.autofocus();
                        }
                    }
                    Err(err) => {
                        if self.view.is_none() {
                            self.error = Some(err);
                        }
                    }
                }
                self.update_title(win);
                self.paint_dirty = true;
            }
        }
    }

    fn handle_image(&mut self, msg: android::ImageLoaded) {
        if msg.page_id != self.page_id {
            return;
        }
        self.pending_images.remove(&msg.key);
        let dims = (msg.image.width(), msg.image.height());
        if dims.0 > 0 && dims.1 > 0 {
            if self.image_dims.get(&msg.key).copied() != Some(dims) {
                self.image_dims.insert(msg.key.clone(), dims);
                self.layout_dirty = true;
            }
            self.new_images.push((msg.key.clone(), dims.0, dims.1));
            self.images.insert(msg.key, msg.image);
            self.paint_dirty = true;
        }
    }

    fn sync_address_loaded(&mut self, url: &str) {
        if !self.addr.focused {
            self.addr.set_url_display(url);
            self.paint_dirty = true;
        }
    }

    fn cursor_shape_at(&self, x: f32, y: f32) -> CursorShape {
        let act = self.menu_action_at(x, y);
        if act == MenuAction::ResizeDrawer || self.menu.resizing {
            return CursorShape::Sides;
        }
        if act == MenuAction::Address {
            return CursorShape::IBeam;
        }
        if act == MenuAction::PassToPage && !self.menu.is_active() && self.fields.popup.is_none() {
            if let Some(r) = self.live_field(x, y) {
                let c = &self.fields.controls[r.control];
                return if c.disabled { CursorShape::Arrow } else if c.writable() && r.elem.is_some() { CursorShape::IBeam } else { CursorShape::Hand };
            }
        }
        let hand = |n: usize| self.view.as_ref().is_some_and(|v| v.tree.elems[n].style.layout.pointer || !v.tree.elems[n].link.is_empty());
        if chrome::is_pointer_action(&act)
            || (act == MenuAction::PassToPage
                && !self.menu.is_active()
                && self.hit(x, y).is_some_and(hand))
        {
            return CursorShape::Hand;
        }
        CursorShape::Arrow
    }

    fn submit_address(&mut self, win: Option<&Window>) {
        if let Some(target) = chrome::address_submit_target(&self.addr.text) {
            self.addr.unfocus();
            self.menu.close();
            self.navigate(&target, true, win);
        }
    }

    fn handle_mouse_down(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        self.mouse_down = true;
        let w = self.win_size.0 as f32;
        if self.menu_action_at(x, y) == MenuAction::ResizeDrawer {
            self.menu.resizing = true;
            self.chrome_dirty = true;
            return;
        }
        let page = self.menu_action_at(x, y) == MenuAction::PassToPage && !self.menu.is_active();
        self.fields.pressed = None;
        if !page {
            self.paint_dirty |= self.fields.blur();
        } else if self.fields.popup.is_none() {
            match self.live_field(x, y).cloned() {
                Some(r) => if let Some(view) = &self.view { self.fields.press(&r, x, y, &view.tree, &self.fonts); }
                None => { self.fields.blur(); }
            }
            // La página sabe que se pulsa cuando se pulsa, no al soltar.
            self.held = self.hit(x, y).and_then(|n| self.handle_of(n)).filter(|_| self.open.is_some());
            if let Some(target) = self.held.clone() {
                self.touched = Some(Instant::now());
                (self.told_mouse, self.held_at) = ((x, y), (x, y));
                self.whisper(web::live::Act::Down { target, at: (x, y - chrome::TOP_PAD) });
            }
            self.tell_focus();
            self.paint_dirty = true;
        }
        if !self.menu.is_active() && chrome::in_address(x, y, self.menu.progress, w) {
            if !self.addr.focused {
                self.addr.focus_select_all();
            } else {
                self.addr
                    .click_to_caret(&self.fonts, x, w, self.menu.progress, false);
            }
            self.chrome_dirty = true;
        } else if self.addr.focused {
            self.addr.unfocus();
            self.chrome_dirty = true;
        }
    }

    fn handle_mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        if self.menu.resizing {
            chrome::resize_drawer(x, self.win_size.0 as f32);
            self.chrome_dirty = true;
            return;
        }
        if self.mouse_down {
            if let Some(view) = &self.view {
                self.paint_dirty |= self.fields.drag(&self.seen, x, y, &view.tree, &self.fonts);
            }
        }
        self.paint_dirty |= self.fields.popup.is_some();
        if self.addr.dragging && self.mouse_down && self.addr.focused {
            self.addr.caret = self
                .addr
                .byte_index_at(&self.fonts, x, self.win_size.0 as f32, self.menu.progress);
            self.addr.reset_blink();
            self.chrome_dirty = true;
        }
    }

    fn handle_mouse_up(&mut self, x: f32, y: f32, win: Option<&Window>) {
        self.mouse = (x, y);
        self.mouse_down = false;
        self.addr.dragging = false;
        if std::mem::take(&mut self.menu.resizing) {
            self.chrome_dirty = true;
            return;
        }
        if let Some(f) = &mut self.fields.focus {
            f.edit.dragging = false;
        }
        let action = self.menu_action_at(x, y);
        self.handle_menu_action(action, x, y, win);
        // Soltado fuera de donde vale un clic.
        if let Some(target) = self.held.take() { self.whisper(web::live::Act::Up { target, at: (x, y - chrome::TOP_PAD) }) }
        self.chrome_dirty = true;
    }

    fn handle_address_key(
        &mut self,
        key: Key,
        ctrl: bool,
        alt: bool,
        shift: bool,
        win: Option<&Window>,
    ) {
        match key {
            Key::Escape => {
                let url = self.current_url.clone();
                self.addr.set_url_display(&url);
                self.addr.unfocus();
            }
            Key::Return => self.submit_address(win),
            Key::Backspace => {
                self.addr.backspace(ctrl);
            }
            Key::Delete => {
                self.addr.delete_forward(ctrl);
            }
            Key::Left => self.addr.move_left(shift),
            Key::Right => self.addr.move_right(shift),
            Key::Home => self.addr.move_home(shift),
            Key::End => self.addr.move_end(shift),
            Key::Space => {
                self.addr.insert_char(' ');
            }
            Key::Up | Key::Down | Key::PageUp | Key::PageDown | Key::Tab => {}
            Key::F5 => self.reload(win),
            Key::Char(c) if ctrl => match c.to_ascii_lowercase() {
                'a' => self.addr.select_all(),
                'c' => {
                    if let (Some(s), Some(w)) = (self.addr.selected_text(), win) {
                        w.set_clipboard(&s);
                    }
                }
                'x' => {
                    if let Some(s) = self.addr.selected_text() {
                        self.addr.delete_selection();
                        self.addr.reset_blink();
                        if let Some(w) = win {
                            w.set_clipboard(&s);
                        }
                    }
                }
                'v' => {
                    if let Some(w) = win {
                        if let Some(s) = w.get_clipboard() {
                            self.addr.insert_str(&s);
                        }
                    }
                }
                _ => {}
            },
            Key::Char(_) if alt => {}
            Key::Char(c) => {
                self.addr.insert_char(c);
            }
        }
        self.chrome_dirty = true;
    }

    fn render_frame(&mut self) -> Canvas {
        self.menu.tick();
        if !self.menu.animating() {
            self.menu.dirty = false;
        }
        self.addr.tick_caret();
        if let Some(f) = &mut self.fields.focus {
            self.paint_dirty |= f.edit.tick_caret();
        }
        let (w, h) = self.page_size();
        let old = self.page_layer.take().filter(|c| (c.width(), c.height()) == (w.clamp(1, 8192), h.clamp(1, 8192)));
        let page = match old {
            Some(c) if !self.paint_dirty && !self.layout_dirty => c,
            _ => self.render_page(),
        };
        self.chrome_dirty = false;
        let out = self.render_chrome(&page);
        self.page_layer = Some(page);
        out
    }

    fn render_page(&mut self) -> Canvas {
        if self.fields_page == self.page_id || !self.loading {
            if let Some(view) = &mut self.view { view.tree.sync(&self.fields); }
        }

        let (w, h) = self.page_size();
        let page_canvas = if self.view.is_some() {
            if self.layout_dirty {
                if let Some(view) = &self.view {
                    let (frags, root, _) = compute_layout(
                        &view.tree,
                        &self.fonts,
                        &self.image_dims,
                        page_room((w, h)),
                    );
                    self.frags = frags;
                    self.root = root;
                }
                self.tell_boxes();
                self.layout_dirty = false;
            }
            if let Some(view) = &self.view {
                if let Some(sy) = self.restore_scroll.take() {
                    self.scroll_y = sy;
                }
                let mut rendered = paint_page(
                    &view.tree,
                    &self.frags,
                    self.root,
                    &self.fonts,
                    &self.images,
                    &mut self.pixmap_cache,
                    (w, h),
                    self.page_bg,
                    self.scroll_y,
                    chrome::TOP_PAD,
                );
                self.content_height = rendered
                    .content_height
                    .max(view_height(&self.frags, self.root) + chrome::TOP_PAD)
                    + chrome::BOTTOM_PAD;
                let clamped = self.scroll_y.clamp(0.0, self.max_scroll());
                if (clamped - self.scroll_y).abs() > 0.01 {
                    self.scroll_y = clamped;
                    rendered = paint_page(
                        &view.tree,
                        &self.frags,
                        self.root,
                        &self.fonts,
                        &self.images,
                        &mut self.pixmap_cache,
                        (w, h),
                        self.page_bg,
                        self.scroll_y,
                        chrome::TOP_PAD,
                    );
                }
                self.links = rendered.links;
                self.seen = rendered.fields;
                // Un botón que la página ha quitado no se queda con el teclado.
                if self.fields.focus.as_ref().is_some_and(|f| !self.fields.controls[f.control].writable() && !self.seen.iter().any(|r| r.control == f.control)) {
                    self.fields.blur();
                }
                self.hits = rendered.hits;
                self.scrollers = rendered.scrollers;
                self.fields.paint_popup(&mut rendered.canvas, &self.fonts, (w, h), self.mouse);
                Some(rendered.canvas)
            } else {
                None
            }
        } else {
            None
        };

        let page = match page_canvas {
            Some(c) => c,
            None => {
                // Status / error screen painted with our own fonts (no OS widgets).
                let bg = self.page_bg.unwrap_or(0xffff_ffff);
                let mut canvas = Canvas::new(w, h, bg);
                let key = FontBook::key_for_status();
                let mut lines = Vec::new();
                if self.loading {
                    lines.push(format!("Cargando {}", self.current_url));
                } else if let Some(err) = &self.error {
                    lines.push("No se pudo cargar la pagina".to_owned());
                    lines.push(self.current_url.clone());
                    lines.push(err.clone());
                } else {
                    lines.push("Toby nav".to_owned());
                }
                let max_w = (w as f32 - 80.0).max(80.0);
                let mut y = chrome::TOP_PAD + 20.0;
                let lh = 28.0f32;
                for line in lines {
                    let mut cur = String::new();
                    for word in line.split_whitespace() {
                        let cand = if cur.is_empty() {
                            word.to_owned()
                        } else {
                            format!("{cur} {word}")
                        };
                        if self.fonts.measure(key, &cand) > max_w && !cur.is_empty() {
                            canvas.draw_text(&self.fonts, key, 0xff20_2732, &cur, 40.0, y, lh);
                            y += lh + 6.0;
                            cur = word.to_owned();
                        } else {
                            cur = cand;
                        }
                    }
                    if !cur.is_empty() {
                        canvas.draw_text(&self.fonts, key, 0xff20_2732, &cur, 40.0, y, lh);
                        y += lh + 6.0;
                    }
                }
                canvas
            }
        };

        self.paint_dirty = false;
        page
    }

    fn render_chrome(&mut self, page: &Canvas) -> Canvas {
        let w = self.win_size.0;
        let ar = chrome::address_rect(w as f32, self.menu.progress);
        self.addr
            .ensure_caret_visible(&self.fonts, (ar.2 - 28.0).max(1.0));
        let tabs = self.tab_labels();
        chrome::compose_frame(
            self.win_size,
            page,
            &self.fonts,
            &self.addr,
            &self.bar(),
            self.menu.progress,
            self.menu.open,
            self.menu.tabs_view,
            &tabs,
            self.maximized,
            self.mouse,
        )
    }
}

/// Sitio que le queda a la página bajo la barra.
fn page_room((w, h): (u32, u32)) -> (f32, f32) {
    (w as f32, (h as f32 - chrome::TOP_PAD).max(50.0))
}

/// Nombre de una tecla como lo espera una página.
fn key_name(key: Key, shift: bool) -> String {
    match key {
        Key::Char(c) if shift => c.to_uppercase().to_string(),
        Key::Char(c) => c.to_string(),
        Key::Space => " ".into(),
        Key::Backspace => "Backspace".into(),
        Key::Delete => "Delete".into(),
        Key::Return => "Enter".into(),
        _ => "Unidentified".into(),
    }
}

fn view_height(frags: &[Fragment], root: usize) -> f32 {
    frags.get(root).map(|f| f.h).unwrap_or(0.0)
}

trait StatusFont {
    fn key_for_status() -> fonts::FontKey;
}

impl StatusFont for FontBook {
    fn key_for_status() -> fonts::FontKey {
        fonts::FontKey::new(18.0, false, false, false)
    }
}

struct Cli {
    screenshot: Option<PathBuf>,
    size: (u32, u32),
    wait_ms: u64,
    self_test: bool,
    bench: bool,
    /// Textos que se pulsan, en orden, antes de la captura.
    presses: Vec<String>,
    /// Texto que se escribe en el primer campo y se envía.
    typed: Option<String>,
    url: String,
}

fn parse_cli() -> Result<Cli, String> {
    let mut cli = Cli {
        screenshot: None,
        size: (1120, 760),
        wait_ms: 3500,
        self_test: false,
        bench: false,
        presses: Vec::new(),
        typed: None,
        url: DEFAULT_URL.to_owned(),
    };
    let mut args = std::env::args().skip(1).peekable();
    let mut url_set = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--screenshot" => {
                let p = args.next().ok_or("--screenshot requiere una ruta PNG")?;
                cli.screenshot = Some(PathBuf::from(p));
            }
            "--size" => {
                let s = args.next().ok_or("--size requiere WxH")?;
                cli.size = parse_size(&s)?;
            }
            "--wait" => {
                let w = args.next().ok_or("--wait requiere milisegundos")?;
                cli.wait_ms = w.parse::<u64>().map_err(|_| "--wait invalido")?;
            }
            "--escribe" => cli.typed = Some(args.next().ok_or("--escribe requiere un texto")?),
            "--pulsa" => cli.presses.push(args.next().ok_or("--pulsa requiere un texto")?),
            "--banco" => cli.bench = true,
            "--self-test" => cli.self_test = true,
            "-h" | "--help" => {
                println!(
                    "asteroid-desktop [URL]\n  --screenshot out.png [--size WxH] [--wait MS] [--escribe TEXTO] [--pulsa TEXTO]... [URL]\n  --self-test"
                );
                std::process::exit(0);
            }
            other => {
                if other.starts_with("--") {
                    return Err(format!("Opcion desconocida: {other}"));
                }
                if url_set {
                    return Err(format!("Argumento extra inesperado: {other}"));
                }
                cli.url = other.to_owned();
                url_set = true;
            }
        }
    }
    Ok(cli)
}

fn parse_size(s: &str) -> Result<(u32, u32), String> {
    let (w, h) = s.split_once(['x', 'X']).ok_or("--size debe ser WxH")?;
    let w = w.parse::<u32>().map_err(|_| "ancho invalido")?;
    let h = h.parse::<u32>().map_err(|_| "alto invalido")?;
    if w < 64 || h < 64 || w > 8192 || h > 8192 {
        return Err("tamano fuera de rango (64..8192)".into());
    }
    Ok((w, h))
}

fn run_headless_screenshot(
    url: &str,
    out: &Path,
    size: (u32, u32),
    wait_ms: u64,
    typed: Option<&str>,
) -> Result<(), String> {
    let jar = prepare_jar();
    let fonts = FontBook::new();
    let vp = page_room(size);
    let (mut page, mut final_url) = android::load(url, &jar, vp, |_, _| {})?;
    let mut filled = Fields::new(&page.sending, &page.controls);
    if let Some(text) = typed {
        // Como a mano: se escribe en el primer campo que se ve y se pulsa Intro.
        filled.autofocus();
        if filled.focus.is_none() {
            let first = page.visuals.iter().find_map(|v| match v {
                web::Visual::Box { control: Some(i), .. } if page.controls[*i].writable() && page.controls[*i].focusable() => Some(*i),
                _ => None,
            });
            filled.focus_on(first.ok_or("la página no tiene ningún campo de texto")?);
        }
        let tree = Tree::from_visuals(&page.visuals, &final_url);
        let mut press = |key| filled.key(key, false, false, false, &tree, &fonts, &[], &final_url, &mut |_| None);
        for c in text.chars() { press(Key::Char(c)); }
        match press(Key::Return) {
            Outcome::Send(r) => {
                let ask = android::Ask { url: r.url, body: r.body, from: final_url.clone() };
                (page, final_url) = android::load_from(&ask, &jar, vp, |_, _| {})?;
                filled = Fields::new(&page.sending, &page.controls);
            }
            _ => return Err("el campo no se envía con Intro".into()),
        }
    }
    filled.autofocus();
    let mut tree = Tree::from_visuals(&page.visuals, &final_url);
    tree.sync(&filled);
    let candidates = tree.image_candidates();
    let expected = candidates.len().min(60);
    let mut images: HashMap<String, image::RgbaImage> = HashMap::new();
    let mut image_dims: HashMap<String, (u32, u32)> = HashMap::new();

    if !candidates.is_empty() {
        let (tx, rx) = mpsc::channel();
        android::fetch_images_async(
            candidates,
            final_url.clone(),
            Some(jar.clone()),
            1,
            tx,
        );
        let deadline = Instant::now() + Duration::from_millis(wait_ms);
        while images.len() < expected {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            match rx.recv_timeout(deadline - now) {
                Ok(loaded) => {
                    let dims = (loaded.image.width(), loaded.image.height());
                    if dims.0 > 0 && dims.1 > 0 {
                        image_dims.insert(loaded.key.clone(), dims);
                        images.insert(loaded.key, loaded.image);
                    }
                }
                Err(_) => break,
            }
        }
    }

    let mut fonts = fonts;
    std::thread::scope(|s| {
        let got: Vec<_> = layout::faces_used(&tree, &page.faces).into_iter().take(60).map(|f| s.spawn(move || { let d = android::fetch_font(&f.url); (f, d) })).collect();
        for g in got { if let Ok((f, Some(d))) = g.join() { fonts.add(&f, d); } }
    });
    let mut pixmap_cache = HashMap::new();
    let (frags, root, _) = compute_layout(&tree, &fonts, &image_dims, vp);
    if std::env::var_os("TOBY_REGISTRO").is_some_and(|v| v == "cajas") {
        print_boxes(&tree, &frags, root, 0);
    }
    let rendered = paint_page(
        &tree,
        &frags,
        root,
        &fonts,
        &images,
        &mut pixmap_cache,
        size,
        page.background,
        0.0,
        chrome::TOP_PAD,
    );
    let mut addr = chrome::AddressUi::new();
    addr.set_url_display(&final_url);
    let composed = chrome::compose_frame(
        size,
        &rendered.canvas,
        &fonts,
        &addr,
        &chrome::Bar { star: Some(false), spin: std::env::var("TOBY_GIRO").ok().and_then(|v| v.parse().ok()), ..Default::default() },
        0.0,
        false,
        false,
        &[(page.title.clone(), true)],
        false,
        (-100.0, -100.0),
    );
    composed.save_png(out)?;
    let _ = fs::remove_file(&jar);
    println!(
        "Screenshot guardado en {} ({}x{}, {} imagenes, titulo: {})",
        out.display(),
        size.0,
        size.1,
        images.len(),
        page.title
    );
    Ok(())
}

/// Usa la ventana sin abrirla: espera a la página, pulsa y la guarda.
fn run_presses(url: &str, out: &Path, size: (u32, u32), wait_ms: u64, presses: &[String], typed: Option<&str>) -> Result<(), String> {
    let jar = prepare_jar();
    let (stage_tx, stage_rx) = mpsc::channel();
    let (img_tx, img_rx) = mpsc::channel();
    let latest = Arc::new(AtomicU64::new(0));
    let req_tx = spawn_worker(jar.clone(), Arc::clone(&latest), stage_tx);
    let mut b = Browser::new(jar.clone(), FontBook::new(), latest, req_tx, img_tx, size);
    b.navigate(url, true, None);
    let pump = |b: &mut Browser, ms: u64| {
        let limit = Instant::now() + Duration::from_secs(40);
        let mut quiet = Instant::now();
        while Instant::now() < limit && (b.loading || quiet.elapsed() < Duration::from_millis(ms)) {
            if b.loading { quiet = Instant::now() }
            for m in stage_rx.try_iter() { b.take_worker(m, None) }
            b.handle_open(None);
            for m in img_rx.try_iter() { b.handle_image(m) }
            std::thread::sleep(Duration::from_millis(10));
        }
        b.render_frame();
    };
    pump(&mut b, wait_ms);
    if let Some(w) = std::env::var("TOBY_MENU").ok().and_then(|v| v.parse::<f32>().ok()) {
        // Con el menú lateral abierto a ese ancho.
        (b.menu.open, b.menu.progress) = (true, 1.0);
        chrome::resize_drawer(w, size.0 as f32);
        pump(&mut b, wait_ms);
    }
    for text in presses {
        let view = b.view.as_ref().ok_or("sin página")?;
        let has = |n: usize| {
            let e = &view.tree.elems[n];
            e.label.contains(text.as_str()) || e.children.iter().any(|c| matches!(c, layout::Child::Text(t) if t.contains(text.as_str())))
        };
        let exact = |n: usize| {
            let e = &view.tree.elems[n];
            e.label.trim() == text || e.children.iter().any(|c| matches!(c, layout::Child::Text(t) if t.trim() == text))
        };
        let all = 0..view.tree.elems.len();
        let mut found: Vec<usize> = all.clone().filter(|&n| exact(n)).collect();
        if found.is_empty() { found = all.filter(|&n| has(n)).collect() }
        let spot = |b: &Browser| b.hits.iter().rev().find(|h| found.contains(&h.1)).map(|h| h.0);
        // Baja, por dentro o por fuera, hasta que se vea.
        for _ in 0..60 {
            if spot(&b).is_some() { break }
            let (x, y) = (size.0 as f32 * 0.5, size.1 as f32 * 0.5);
            if !b.scroll_inside(x, y, WHEEL_STEP) { b.scroll_by(WHEEL_STEP) }
            b.handle_open(None);
            b.render_frame();
        }
        let r = spot(&b).ok_or(format!("no se ve «{text}»"))?;
        let (x, y) = ((r.0 + r.2) * 0.5, (r.1 + r.3) * 0.5);
        b.handle_mouse_down(x, y);
        b.handle_mouse_up(x, y, None);
        pump(&mut b, wait_ms);
        println!("Pulsado «{text}» en {x:.0},{y:.0}: {}", b.current_url);
    }
    if let Some(text) = typed {
        if b.fields.focus.as_ref().is_none_or(|f| !b.fields.controls[f.control].writable()) {
            let first = b.seen.iter().find(|r| r.elem.is_some() && b.fields.controls[r.control].writable()).map(|r| r.control);
            b.fields.focus_on(first.ok_or("no se ve ningún campo de texto")?);
        }
        for c in text.chars() {
            b.field_key(if c == ' ' { Key::Space } else { Key::Char(c) }, false, false, false, None);
            pump(&mut b, 60);
        }
        b.render_frame().save_png(&out.with_extension("escrito.png"))?;
        b.field_key(Key::Return, false, false, false, None);
        pump(&mut b, wait_ms);
        println!("Escrito «{text}»: {}", b.current_url);
    }
    let canvas = b.render_frame();
    if let Some(v) = b.view.as_ref().filter(|_| std::env::var_os("TOBY_REGISTRO").is_some_and(|v| v == "cajas")) { print_boxes(&v.tree, &b.frags, b.root, 0) }
    let _ = fs::remove_file(&jar);
    canvas.save_png(out)
}

/// Milisegundos por imagen de lo que más se repite al usar la ventana.
fn run_bench(url: &str, size: (u32, u32)) -> Result<(), String> {
    let jar = prepare_jar();
    let vp = page_room(size);
    let (req_tx, _req) = mpsc::channel();
    let (img_tx, img_rx) = mpsc::channel();
    let mut b = Browser::new(jar.clone(), FontBook::new(), Arc::new(AtomicU64::new(0)), req_tx, img_tx, size);
    b.navigate(url, true, None);
    let (page, end) = android::load(url, &jar, vp, |_, _| {})?;
    let _ = fs::remove_file(&jar);
    b.current_url = end.clone();
    b.apply_page(&page, &end);
    b.loading = false;
    while let Ok(m) = img_rx.recv_timeout(Duration::from_millis(1500)) { b.handle_image(m) }
    b.render_frame();
    let mut run = |name: &str, step: &mut dyn FnMut(&mut Browser, usize)| {
        let mut times: Vec<f32> = (0..40).map(|i| {
            step(&mut b, i);
            let t = Instant::now();
            std::hint::black_box(b.render_frame().to_framebuffer());
            t.elapsed().as_secs_f32() * 1000.0
        }).collect();
        times.sort_by(f32::total_cmp);
        println!("{name:12} {:6.1} ms  (peor {:.1})", times[20], times[39]);
    };
    run("raton", &mut |b, i| { b.mouse = (200.0 + i as f32, 20.0); b.chrome_dirty = true; });
    run("desplazar", &mut |b, i| b.scroll_by(if i < 20 { WHEEL_STEP } else { -WHEEL_STEP }));
    run("menu", &mut |b, i| { b.menu.open = true; b.menu.progress = i as f32 / 40.0; b.chrome_dirty = true; });
    run("colocar", &mut |b, _| { b.menu.open = false; b.menu.progress = 0.0; b.layout_dirty = true; });
    Ok(())
}

/// Cajas ya colocadas, para ver dónde se pierde algo.
fn print_boxes(tree: &Tree, frags: &[Fragment], i: usize, depth: usize) {
    let (f, e) = (&frags[i], &tree.elems[frags[i].node]);
    let g = &e.style.layout;
    eprintln!("{:w$}{}{} {:.0},{:.0} {:.0}x{:.0} {:?} pos{} op{} {}", "", e.tag, if f.anon || f.holder { "*" } else { "" }, f.x, f.y, f.w, f.h, e.style.display, g.position, g.opacity, f.text.as_deref().unwrap_or(""), w = depth);
    for &c in &f.children { print_boxes(tree, frags, c, depth + 1) }
}

fn run_self_test() -> Result<(), String> {
    assert!(android::valid("https://example.com/a?b=1"));
    assert!(!android::valid("javascript:alert(1)"));
    assert!(!android::valid("https://user@example.com/"));

    let html = concat!(
        "<!doctype html><html><head><title>Prueba ÁÉ</title>",
        "<style>",
        ".row{display:flex;flex-direction:row;gap:10px}",
        ".grow{flex:1;background:#e8f0fe;padding:8px;border:1px solid #90caf9}",
        ".box{width:50%;margin:4px auto;float:left}",
        ".abs{position:absolute;right:10px;top:20px}",
        "</style></head><body style='margin:8px'>",
        "<h1>Encabezado ñandú 日本語</h1>",
        "<div class='row'><div class='grow'>Uno dos tres</div>",
        "<div class='grow'>Cuatro cinco seis</div></div>",
        "<p><a href='/ruta'>Enlace relativo</a> y texto con ",
        "supercalifragilisticoespialidosounapalabralarguissimaparacortar</p>",
        "<form><input type='text' placeholder='Escribe aqui' value=''>",
        "<input type='password' value='secreto'><button type='submit'>Enviar</button>",
        "<select><option value='a'>Primero</option><option value='b' selected>Segundo</option></select>",
        "<textarea placeholder='mensaje'></textarea></form>",
        "<svg viewBox='0 0 24 24' width='48' height='48'><path fill='#e53935' d='M12 2L2 22h20z'/></svg>",
        "<div class='box'>Flotante</div><div class='abs'>Abs</div>",
        "</body></html>"
    );
    let base = "https://example.com/dir/index.html";
    let page = web::render_viewport(html, base, 1.0, false, (900.0, 700.0));
    assert_eq!(page.title, "Prueba ÁÉ");
    let tree = Tree::from_visuals(&page.visuals, base);
    let fonts = FontBook::new();
    let dims = HashMap::new();
    let mut cache = HashMap::new();

    assert!(chrome::local_about_html(chrome::HOME_URL).is_some());
    assert!(chrome::local_about_html(chrome::SETTINGS_URL).is_some());
    assert!(chrome::local_about_html("about:otro").is_none());

    let (frags1, root1, _) = compute_layout(&tree, &fonts, &dims, (900.0, 700.0));
    let r1 = paint_page(
        &tree,
        &frags1,
        root1,
        &fonts,
        &HashMap::new(),
        &mut cache,
        (900, 700),
        page.background,
        0.0,
        chrome::TOP_PAD,
    );
    assert!(r1.content_height > 100.0, "content height too small");
    assert!(!r1.links.is_empty(), "expected clickable links");

    let fb_a = r1.canvas.to_framebuffer();
    let r1b = paint_page(
        &tree,
        &frags1,
        root1,
        &fonts,
        &HashMap::new(),
        &mut HashMap::new(),
        (900, 700),
        page.background,
        0.0,
        chrome::TOP_PAD,
    );
    assert_eq!(fb_a, r1b.canvas.to_framebuffer(), "non deterministic frame");

    let (frags2, root2, _) = compute_layout(&tree, &fonts, &dims, (480.0, 700.0));
    let r2 = paint_page(
        &tree,
        &frags2,
        root2,
        &fonts,
        &HashMap::new(),
        &mut cache,
        (480, 700),
        page.background,
        40.0,
        chrome::TOP_PAD,
    );
    assert!(r2.content_height > 0.0);

    for f in &frags2 {
        assert!(f.w.is_finite() && f.h.is_finite() && f.x.is_finite() && f.y.is_finite());
        assert!(f.w >= 0.0 && f.h >= 0.0);
    }

    // Relative hrefs resolved by engine; verify at least one absolute link.
    let has_abs = r1.links.iter().any(|l| l.4.starts_with("https://example.com/"));
    assert!(has_abs, "expected resolved link URL");

    // Hit test on a link rect center.
    let (lx, ly, rx, by, _) = &r1.links[0];
    let found = link_at(&r1.links, (lx + rx) * 0.5, (ly + by) * 0.5);
    assert!(found.is_some(), "link hit test failed");

    println!("--self-test OK");
    Ok(())
}

fn run_window(start_url: String, size: (u32, u32)) -> Result<(), String> {
    let jar = prepare_jar();
    let fonts = FontBook::new();
    let mut win = Window::new("Toby nav", size.0, size.1)?;
    let actual_size = win.size();
    let actual_size = if actual_size.0 > 0 && actual_size.1 > 0 {
        actual_size
    } else {
        size
    };

    let latest_id = Arc::new(AtomicU64::new(0));
    let (stage_tx, stage_rx) = mpsc::channel::<WorkerMsg>();
    let (img_tx, img_rx) = mpsc::channel::<android::ImageLoaded>();
    let req_tx = spawn_worker(jar.clone(), Arc::clone(&latest_id), stage_tx);

    let mut browser = Browser::new(
        jar.clone(),
        fonts,
        latest_id,
        req_tx,
        img_tx,
        actual_size,
    );
    browser.marks = marks::Marks::load();
    browser.navigate(&start_url, true, Some(&win));

    let mut last_drag_click: Option<(Instant, f32, f32)> = None;
    let mut suppress_up_after_drag = false;
    loop {
        for event in win.poll() {
            match event {
                Event::Close => {
                    break;
                }
                Event::Resize(w, h) => {
                    if w > 0 && h > 0 && (w, h) != browser.win_size {
                        browser.win_size = (w, h);
                        browser.layout_dirty = true;
                        browser.paint_dirty = true;
                        browser.scroll_y = browser.scroll_y.min(browser.max_scroll());
                    }
                }
                Event::MouseWheel(_, dy) => {
                    if browser.fields.popup_scroll(-dy.signum() as i32) {
                        browser.paint_dirty = true;
                    } else if !browser.menu.is_active() && !browser.scroll_inside(browser.mouse.0, browser.mouse.1, -dy * WHEEL_STEP) {
                        browser.scroll_by(-dy * WHEEL_STEP);
                    }
                }
                Event::MouseMove(x, y) => {
                    browser.handle_mouse_move(x, y);
                    win.set_cursor(browser.cursor_shape_at(x, y));
                    let act = browser.menu_action_at(x, y);
                    // Repaint for hover feedback on button / tab bar / drawer controls.
                    if browser.menu.is_active()
                        || chrome::is_pointer_action(&act)
                        || y < chrome::TAB_BAR_H
                    {
                        browser.chrome_dirty = true;
                    }
                }
                Event::MouseDown(x, y) => {
                    let act = browser.menu_action_at(x, y);
                    browser.handle_mouse_down(x, y);
                    if act == MenuAction::DragWindow {
                        suppress_up_after_drag = true;
                        // Native modal move (Windows handles Aero Snap inside).
                        // Double-click on the empty strip maximizes/restores.
                        let now = Instant::now();
                        let dbl = last_drag_click
                            .map(|(t, lx, ly)| {
                                now.duration_since(t) < Duration::from_millis(450)
                                    && (x - lx).abs() < 8.0
                                    && (y - ly).abs() < 8.0
                            })
                            .unwrap_or(false);
                        if dbl {
                            last_drag_click = None;
                            win.toggle_maximize();
                            browser.maximized = win.is_maximized();
                        } else {
                            last_drag_click = Some((now, x, y));
                            win.start_drag();
                        }
                        browser.win_size = win.size();
                        browser.layout_dirty = true;
                        browser.paint_dirty = true;
                        win.set_cursor(CursorShape::Arrow);
                        continue;
                    }
                    win.set_cursor(browser.cursor_shape_at(x, y));
                }
                Event::MouseUp(x, y) => {
                    if suppress_up_after_drag {
                        suppress_up_after_drag = false;
                        browser.handle_mouse_move(x, y);
                        continue;
                    }
                    browser.handle_mouse_up(x, y, Some(&win));
                    browser.maximized = win.is_maximized();
                    if browser.quit_requested {
                        break;
                    }
                    win.set_cursor(browser.cursor_shape_at(x, y));
                }
                Event::Key { key, ctrl, alt, shift } => {
                    // Global shortcuts that stay active while editing the address.
                    if ctrl && matches!(key, Key::Char(c) if c.eq_ignore_ascii_case(&'q')) {
                        break;
                    }
                    if ctrl && matches!(key, Key::Char(c) if c.eq_ignore_ascii_case(&'t')) {
                        browser.new_tab(Some(&win));
                        continue;
                    }
                    if ctrl && matches!(key, Key::Char(c) if c.eq_ignore_ascii_case(&'w')) {
                        let cur = browser.current_tab;
                        browser.close_tab_from_bar(cur, Some(&win));
                        continue;
                    }
                    if ctrl && key == Key::Tab {
                        let n = browser.tabs.len();
                        if n > 1 {
                            let next = if shift {
                                (browser.current_tab + n - 1) % n
                            } else {
                                (browser.current_tab + 1) % n
                            };
                            browser.select_tab(next, Some(&win));
                        }
                        continue;
                    }
                    if ctrl && matches!(key, Key::Char(c) if c.eq_ignore_ascii_case(&'l')) {
                        browser.menu.close();
                        browser.fields.blur();
                        browser.addr.focus_select_all();
                        browser.paint_dirty = true;
                        win.set_cursor(CursorShape::IBeam);
                        continue;
                    }
                    if Key::Left == key && alt {
                        browser.go_back(Some(&win));
                        continue;
                    }
                    if Key::Right == key && alt {
                        browser.go_forward(Some(&win));
                        continue;
                    }
                    if matches!(key, Key::F5) || (ctrl && matches!(key, Key::Char(c) if c.eq_ignore_ascii_case(&'r'))) {
                        browser.reload(Some(&win));
                        continue;
                    }

                    if browser.addr.focused {
                        browser.handle_address_key(key, ctrl, alt, shift, Some(&win));
                        continue;
                    }

                    if browser.field_key(key, ctrl, alt, shift, Some(&win)) {
                        continue;
                    }

                    match key {
                        Key::Escape => {
                            browser.tell(web::live::Act::Key { target: None, key: "Escape".into() }, After::Nothing, Some(&win));
                            if browser.menu.tabs_view {
                                browser.menu.hide_tabs_view();
                            } else if browser.menu.is_active() {
                                browser.menu.close();
                            }
                            browser.paint_dirty = true;
                        }
                        Key::PageDown if !browser.menu.is_active() => {
                            let step = 0.85 * browser.win_size.1 as f32;
                            browser.scroll_by(step);
                        }
                        Key::PageUp if !browser.menu.is_active() => {
                            let step = -0.85 * browser.win_size.1 as f32;
                            browser.scroll_by(step);
                        }
                        Key::Down if !browser.menu.is_active() => browser.scroll_by(40.0),
                        Key::Up if !browser.menu.is_active() => browser.scroll_by(-40.0),
                        Key::Home if !browser.menu.is_active() => browser.scroll_by(-f32::MAX / 4.0),
                        Key::End if !browser.menu.is_active() => browser.scroll_by(f32::MAX / 4.0),
                        Key::Space if !browser.menu.is_active() => {
                            let step = 0.85 * browser.win_size.1 as f32;
                            browser.scroll_by(if shift { -step } else { step });
                        }
                        Key::Backspace if !ctrl => browser.go_back(Some(&win)),
                        _ => {}
                    }
                }
            }
        }

        if browser.quit_requested {
            break;
        }

        for msg in stage_rx.try_iter() {
            browser.handle_worker(msg, &mut win);
        }
        browser.handle_open(Some(&win));
        for msg in img_rx.try_iter() {
            browser.handle_image(msg);
        }

        if browser.paint_dirty
            || browser.chrome_dirty
            || browser.layout_dirty
            || browser.menu.dirty
            || browser.menu.animating()
            || browser.loading
            || browser.addr.needs_caret_tick()
            || browser.fields.focus.as_ref().is_some_and(|f| f.edit.needs_caret_tick())
        {
            browser.maximized = win.is_maximized();
            let canvas = browser.render_frame();
            let fb = canvas.to_framebuffer();
            win.update(&fb, browser.win_size.0, browser.win_size.1);
        }

        // En reposo despierta con cada evento; en una animación, a 60 por segundo.
        win.wait(if browser.menu.animating() { 4 } else if browser.loading { 14 } else { 25 });
    }

    browser.latest_id.store(0, Ordering::Relaxed);
    let _ = fs::remove_file(&jar);
    Ok(())
}

fn main() {
    android::sweep();
    let code = start();
    android::leave_nothing();
    if code != 0 { std::process::exit(code) }
}

fn start() -> i32 {
    let cli = match parse_cli() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Error: {e}");
            return 2;
        }
    };
    if cli.self_test {
        if let Err(e) = run_self_test() {
            eprintln!("Self-test fallo: {e}");
            return 1;
        }
        return 0;
    }
    if cli.bench {
        if let Err(e) = run_bench(&cli.url, cli.size) {
            eprintln!("Banco fallo: {e}");
            return 1;
        }
        return 0;
    }
    if let (Some(out), false) = (&cli.screenshot, cli.presses.is_empty() && std::env::var_os("TOBY_MENU").is_none()) {
        if let Err(e) = run_presses(&cli.url, out, cli.size, cli.wait_ms, &cli.presses, cli.typed.as_deref()) {
            eprintln!("Fallo: {e}");
            return 1;
        }
        return 0;
    }
    if let Some(out) = cli.screenshot {
        if let Err(e) = run_headless_screenshot(&cli.url, &out, cli.size, cli.wait_ms, cli.typed.as_deref()) {
            eprintln!("Screenshot fallo: {e}");
            return 1;
        }
        return 0;
    }
    if let Err(e) = run_window(cli.url, cli.size) {
        eprintln!("Error de ventana: {e}");
        return 1;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_html_layout_and_utf8_wrap() {
        let uri = "data:text/html;charset=utf-8,%3Cmeta%20charset%3D%22utf-8%22%3E%3Ctitle%3ET%C3%ADtulo%3C%2Ftitle%3E%3Ca%20href%3D%22https%3A%2F%2Fexample.com%2Fx%22%3E%C3%A1%C3%A9%C3%AD%F0%9F%9A%80%E6%97%A5%E6%9C%AC%E8%AA%9E%3C%2Fa%3E";
        let dir = std::env::temp_dir().join(format!("asteroid-test-jar-{}.txt", std::process::id()));
        let (page, final_url) = android::load(uri, &dir, (600.0, 500.0), |_, _| {}).unwrap();
        assert_eq!(final_url, uri);
        assert_eq!(page.title, "Título");
        let tree = Tree::from_visuals(&page.visuals, &final_url);
        let fonts = FontBook::new();
        let (frags, root, _) = compute_layout(&tree, &fonts, &HashMap::new(), (320.0, 500.0));
        let r = paint_page(
            &tree,
            &frags,
            root,
            &fonts,
            &HashMap::new(),
            &mut HashMap::new(),
            (320, 500),
            page.background,
            0.0,
            chrome::TOP_PAD,
        );
        assert!(r.links.iter().any(|l| l.4 == "https://example.com/x"));
        assert!(r.links.iter().all(|l| l.1 >= chrome::TOP_PAD));
        assert!(r.content_height >= chrome::TOP_PAD);
    }

    fn test_browser() -> Browser {
        let jar = std::env::temp_dir().join(format!(
            "asteroid-tab-test-{}.txt",
            std::process::id()
        ));
        let (req_tx, _req_rx) = mpsc::channel();
        let (img_tx, _img_rx) = mpsc::channel();
        Browser::new(
            jar,
            FontBook::new(),
            Arc::new(AtomicU64::new(0)),
            req_tx,
            img_tx,
            (1000, 700),
        )
    }

    #[test]
    fn local_about_loads_without_network() {
        let dir = std::env::temp_dir().join(format!("asteroid-about-jar-{}.txt", std::process::id()));
        let (page, final_url) =
            android::load(chrome::HOME_URL, &dir, (800.0, 600.0), |_, _| {}).unwrap();
        assert_eq!(final_url, chrome::HOME_URL);
        assert_eq!(page.title, "Toby nav");
        let has_wiki = page.visuals.iter().any(
            |v| matches!(v, web::Visual::Box { url, .. } if url.starts_with("https://es.wikipedia.org")),
        );
        assert!(has_wiki, "inicio.html Wikipedia link missing in visuals");

        let (settings, _) =
            android::load(chrome::SETTINGS_URL, &dir, (800.0, 600.0), |_, _| {}).unwrap();
        assert_eq!(settings.title, "Ajustes");
    }

    #[test]
    fn tabs_switch_new_and_close_like_android() {
        let mut b = test_browser();
        b.navigate("https://example.com/", true, None);
        b.current_url = "https://example.com/".to_owned();
        b.history = vec!["https://example.com/".to_owned()];
        b.hist_index = 0;
        b.view = Some(PageView {
            page_title: "Example".to_owned(),
            tree: Tree::from_visuals(&[], "https://example.com/"),
        });
        b.scroll_y = 42.0;

        // Nueva pestaña opens about:inicio and switches active tab to index 1.
        b.handle_menu_action(MenuAction::NewTab, 0.0, 0.0, None);
        assert_eq!(b.tabs.len(), 2);
        assert_eq!(b.current_tab, 1);
        assert_eq!(b.current_url, chrome::HOME_URL);
        assert_eq!(b.tabs[0].url, "https://example.com/");
        assert_eq!(b.tabs[0].scroll_y, 42.0);
        assert_eq!(b.tabs[0].title, "Example");

        // Navigate tab 1 to a second page.
        b.navigate("https://www.rust-lang.org/es/", true, None);
        assert_eq!(b.history.len(), 2);
        assert_eq!(b.hist_index, 1);

        // Switching back to tab 0 restores its history and scroll (not tab 1's).
        b.select_tab(0, None);
        assert_eq!(b.current_tab, 0);
        assert_eq!(b.current_url, "https://example.com/");
        assert_eq!(b.history, vec!["https://example.com/".to_owned()]);
        assert_eq!(b.restore_scroll, Some(42.0));
        assert_eq!(b.tabs[1].url, "https://www.rust-lang.org/es/");

        // Tabs list view: closing a non-active tab before current adjusts index.
        b.new_tab(None); // opens tab index 2 (about:inicio)
        b.select_tab(1, None); // active = 1
        b.close_tab(0, None);
        assert_eq!(b.tabs.len(), 2);
        assert_eq!(b.current_tab, 0); // shifted from 1 to 0
        assert_eq!(b.current_url, "https://www.rust-lang.org/es/"); // active tab kept its own page

        // Closing the active tab switches to neighbor without polluting it.
        b.close_tab(0, None);
        assert_eq!(b.tabs.len(), 1);
        assert_eq!(b.current_tab, 0);
        assert_eq!(b.current_url, chrome::HOME_URL);

        // Closing the last remaining tab replaces it with a fresh home tab.
        b.close_tab(0, None);
        assert_eq!(b.tabs.len(), 1);
        assert_eq!(b.current_tab, 0);
        assert_eq!(b.current_url, chrome::HOME_URL);
    }

    /// Una página puesta en la ventana, ya pintada, y lo que pide al enviar.
    fn opened(html: &str) -> (Browser, mpsc::Receiver<Load>) {
        let (tx, rx) = mpsc::channel();
        let mut b = test_browser();
        b.req_tx = tx;
        b.navigate("https://e.org/dir/", true, None);
        let _ = rx.try_recv();
        let page = web::render_viewport(html, "https://e.org/dir/", 1.0, true, (1000.0, 700.0));
        b.apply_page(&page, "https://e.org/dir/");
        b.loading = false;
        b.render_frame();
        (b, rx)
    }
    fn click(b: &mut Browser, control: usize) {
        let r = b.seen.iter().find(|r| r.control == control && r.elem.is_some()).unwrap().area;
        let (x, y) = ((r.0 + r.2) * 0.5, (r.1 + r.3) * 0.5);
        b.handle_mouse_down(x, y);
        b.handle_mouse_up(x, y, None);
        b.render_frame();
    }
    fn typing(b: &mut Browser, text: &str) {
        for c in text.chars() { assert!(b.field_key(if c == ' ' { Key::Space } else { Key::Char(c) }, false, false, false, None)); }
        b.render_frame();
    }

    #[test]
    fn typing_in_a_page_and_enter_sends_the_form() {
        let (mut b, rx) = opened("<!doctype html><form action=/s><input name=q><input type=checkbox name=c><select name=l><option>a<option>b</select><button name=go value=1>Ir</button></form>");
        assert!(!b.field_key(Key::Char('x'), false, false, false, None), "sin campo elegido la tecla es de la página");
        click(&mut b, 0);
        typing(&mut b, "ñu y má");
        b.field_key(Key::Left, false, false, false, None);
        b.field_key(Key::Backspace, false, false, false, None);
        assert_eq!(b.fields.controls[0].value, "ñu y á");
        click(&mut b, 1);
        assert!(b.fields.controls[1].checked);
        // La lista se abre y se elige la segunda.
        click(&mut b, 2);
        let r = b.seen.iter().find(|r| r.control == 2).unwrap().area;
        b.handle_mouse_down(r.0 + 5.0, r.3 + 2.0 + 4.0 + 45.0);
        b.handle_mouse_up(r.0 + 5.0, r.3 + 2.0 + 4.0 + 45.0, None);
        assert!(b.fields.popup.is_none() && rx.try_recv().is_err());
        click(&mut b, 0);
        assert!(b.field_key(Key::Return, false, false, false, None));
        let (_, ask, _) = rx.try_recv().unwrap();
        assert_eq!((ask.url.as_str(), ask.from.as_str()), ("https://e.org/s?q=%C3%B1u+y+%C3%A1&c=on&l=b&go=1", "https://e.org/dir/"));
        assert_eq!(b.current_url, ask.url);
    }

    #[test]
    fn buttons_post_tab_limits_and_long_text() {
        let (mut b, rx) = opened("<!doctype html><form method=post><input name=a maxlength=3><textarea name=t style='width:60px;height:40px'></textarea><button type=button>Nada</button><button><span>Enviar</span></button></form>");
        click(&mut b, 0);
        typing(&mut b, "abcd");
        assert_eq!(b.fields.controls[0].value, "abc");
        b.field_key(Key::Tab, false, false, false, None);
        typing(&mut b, "uno dos tres cuatro");
        b.field_key(Key::Up, false, false, false, None);
        b.field_key(Key::Return, false, false, false, None);
        assert!(b.fields.controls[1].value.contains('\n') && !b.fields.controls[1].value.ends_with('\n'));
        click(&mut b, 2);
        assert!(rx.try_recv().is_err());
        click(&mut b, 3);
        let body = String::from_utf8(rx.try_recv().unwrap().1.body.unwrap().1).unwrap();
        assert!(body.starts_with("a=abc&t=uno+dos+") && body.contains("%0D%0A"), "{body}");
    }

    #[test]
    fn text_typed_while_loading_survives() {
        let html = "<!doctype html><form><input name=q autofocus></form>";
        let (mut b, _rx) = opened(html);
        click(&mut b, 0);
        typing(&mut b, "hola");
        let page = web::render_viewport(&html.replace("<form>", "<input name=x><form>"), "https://e.org/dir/", 1.0, true, (1000.0, 700.0));
        b.apply_page(&page, "https://e.org/dir/");
        b.render_frame();
        typing(&mut b, "!");
        assert_eq!(b.fields.controls[1].value, "hola!");
    }

    /// Página con scripts vivos dentro de la ventana.
    fn alive(html: &str) -> (Browser, mpsc::Receiver<Load>) {
        let (tx, rx) = mpsc::channel();
        let mut b = test_browser();
        b.req_tx = tx;
        b.navigate("https://e.org/dir/", true, None);
        let _ = rx.try_recv();
        let (page, open) = web::open_live(html.to_owned(), "https://e.org/dir/".to_owned(), (1000.0, 620.0)).unwrap();
        b.open = open;
        assert!(b.open.is_some());
        b.apply_page(&page, "https://e.org/dir/");
        b.loading = false;
        b.render_frame();
        (b, rx)
    }
    /// Atiende a la página hasta que se cumple algo.
    fn until(b: &mut Browser, what: &str, done: impl Fn(&Browser) -> bool) {
        let start = Instant::now();
        while !done(b) {
            assert!(start.elapsed() < Duration::from_secs(10), "no llega: {what}");
            b.handle_open(None);
            if b.layout_dirty || b.paint_dirty { b.render_frame(); }
            std::thread::sleep(Duration::from_millis(5));
        }
        b.render_frame();
    }
    fn press(b: &mut Browser, id: &str) {
        let n = b.view.as_ref().unwrap().tree.elems.iter().position(|e| e.id == id).unwrap();
        let r = b.hits.iter().find(|h| h.1 == n).unwrap_or_else(|| panic!("no se ve {id}")).0;
        let (x, y) = ((r.0 + r.2) * 0.5, (r.1 + r.3) * 0.5);
        b.handle_mouse_down(x, y);
        b.handle_mouse_up(x, y, None);
    }
    fn says(b: &Browser, text: &str) -> bool {
        b.view.as_ref().unwrap().tree.elems.iter().any(|e| e.children.iter().any(|c| matches!(c, layout::Child::Text(t) if t.contains(text))))
    }

    #[test]
    fn script_buttons_work_after_loading() {
        let (mut b, rx) = alive("<!doctype html><body><div id=aviso style='position:fixed;inset:0;background:#fff'>Cookies<button id=no>Rechazar</button><button id=roto>Roto</button></div><p id=n>0</p><a id=l href=/otra>Enlace</a><button id=mas onclick='suma(); return false'>+</button>\
            <script>var n=0;function suma(){n++;document.getElementById('n').textContent='van '+n}\
            document.addEventListener('click',function(e){if(e.target.id=='no'&&e.isTrusted)document.getElementById('aviso').remove()});\
            document.getElementById('roto').addEventListener('click',function(){throw new Error('x')});\
            document.getElementById('l').addEventListener('click',function(e){if(n<2)e.preventDefault()});\
            setTimeout(function(){document.title='tarde'},4000)</script>");
        press(&mut b, "roto");
        press(&mut b, "no");
        until(&mut b, "quitar el aviso", |b| !says(b, "Cookies"));
        press(&mut b, "mas");
        until(&mut b, "contar", |b| says(b, "van 1"));
        press(&mut b, "l");
        std::thread::sleep(Duration::from_millis(200));
        b.handle_open(None);
        assert!(rx.try_recv().is_err(), "la página ha impedido el enlace");
        press(&mut b, "mas");
        until(&mut b, "contar otra vez", |b| says(b, "van 2"));
        press(&mut b, "l");
        until(&mut b, "seguir el enlace", |b| b.current_url.ends_with("/otra"));
        assert_eq!(rx.try_recv().unwrap().1.url, "https://e.org/otra");
    }

    #[test]
    fn page_sees_typing_and_can_stop_or_send_the_form() {
        let (mut b, rx) = alive("<!doctype html><body><form id=f action=/s><input id=q name=q><input type=checkbox id=c name=c><input type=radio name=r id=r1 value=1 checked><input type=radio name=r id=r2 value=2></form><button id=va>Va</button><p id=eco></p>\
            <script>var q=document.getElementById('q'),f=document.getElementById('f');\
            q.addEventListener('input',function(){document.getElementById('eco').textContent='eco '+q.value;if(q.value=='abc')q.value='ABC'});\
            f.addEventListener('submit',function(e){e.preventDefault();document.getElementById('eco').textContent='parado'});\
            document.getElementById('va').onclick=function(){f.submit()}</script>");
        press(&mut b, "q");
        typing(&mut b, "ab");
        until(&mut b, "eco", |b| says(b, "eco ab"));
        typing(&mut b, "c");
        until(&mut b, "cambio de la página", |b| b.fields.controls[0].value == "ABC");
        typing(&mut b, "d");
        until(&mut b, "seguir escribiendo", |b| says(b, "eco ABCd"));
        b.field_key(Key::Return, false, false, false, None);
        until(&mut b, "envío parado", |b| says(b, "parado"));
        assert!(rx.try_recv().is_err());
        press(&mut b, "c");
        until(&mut b, "casilla", |b| b.fields.controls[1].checked);
        press(&mut b, "r2");
        until(&mut b, "opción", |b| b.fields.controls[3].checked && !b.fields.controls[2].checked);
        press(&mut b, "va");
        until(&mut b, "envío", |b| b.current_url.contains("/s?"));
        assert_eq!(rx.try_recv().unwrap().1.url, "https://e.org/s?q=ABCd&c=on&r=2");
    }

    #[test]
    fn covered_things_are_not_clicked_and_boxes_scroll_inside() {
        let (mut b, rx) = opened("<!doctype html><body style='margin:0'><a href=/debajo style='display:block;height:300px'>Debajo</a><div id=z style='position:fixed;top:0;left:0;width:400px;height:200px;overflow:auto;background:#fff'><p style='height:900px;margin:0'>Alto</p><button id=fin>Fin</button></div>");
        let top = chrome::TOP_PAD;
        b.click(100.0, top + 100.0, None, None);
        assert!(rx.try_recv().is_err(), "el enlace está tapado");
        assert!(!b.hits.iter().any(|h| b.view.as_ref().unwrap().tree.elems[h.1].id == "fin"));
        for _ in 0..20 { b.scroll_inside(100.0, top + 100.0, WHEEL_STEP); }
        b.render_frame();
        let n = b.view.as_ref().unwrap().tree.elems.iter().position(|e| e.id == "fin").unwrap();
        let r = b.hits.iter().find(|h| h.1 == n).expect("el botón del fondo ya se ve").0;
        assert!(r.3 <= top + 200.5);
        b.click(600.0, top + 100.0, None, None);
        assert_eq!(rx.try_recv().unwrap().1.url, "https://e.org/debajo");
    }

    #[test]
    fn dragging_the_drawer_edge_resizes_it_and_keeps_it_open() {
        let mut b = test_browser();
        b.menu.open = true;
        b.menu.progress = 1.0;
        let edge = chrome::menu_offset(1000.0);
        assert_eq!(b.cursor_shape_at(edge, 300.0), CursorShape::Sides);
        b.handle_mouse_down(edge, 300.0);
        b.handle_mouse_move(420.0, 310.0);
        b.handle_mouse_up(420.0, 310.0, None);
        assert_eq!(chrome::menu_offset(1000.0), 420.0);
        assert!(b.menu.open && !b.menu.resizing);
        b.handle_mouse_move(600.0, 310.0);
        assert_eq!(chrome::menu_offset(1000.0), 420.0);
    }

    #[test]
    fn arrows_star_and_reload() {
        let (tx, rx) = mpsc::channel();
        let mut b = test_browser();
        b.req_tx = tx;
        let go = |b: &mut Browser, a| { b.handle_menu_action(a, 0.0, 0.0, None); rx.try_iter().last().map(|l: Load| l.1.url) };
        b.navigate("https://a.org/", true, None);
        b.navigate("https://b.org/", true, None);
        assert!(b.bar().back && !b.bar().forward);
        assert_eq!(go(&mut b, MenuAction::Forward).as_deref(), Some("https://b.org/"), "no hay adelante: solo lo ya pedido");
        assert_eq!(go(&mut b, MenuAction::Back).as_deref(), Some("https://a.org/"));
        assert!(!b.bar().back && b.bar().forward);
        assert_eq!(go(&mut b, MenuAction::Forward).as_deref(), Some("https://b.org/"));
        assert_eq!(go(&mut b, MenuAction::Reload).as_deref(), Some("https://b.org/"));
        go(&mut b, MenuAction::Star);
        assert_eq!(b.bar().star, Some(true));
        go(&mut b, MenuAction::Back);
        assert_eq!(b.bar().star, Some(false));
        assert_eq!(go(&mut b, MenuAction::OpenMark(0)).as_deref(), Some("https://b.org/"));
        go(&mut b, MenuAction::Star);
        assert_eq!(b.bar().star, Some(false));
    }

    #[test]
    fn scripts_added_later_run_and_innerhtml_ones_do_not() {
        let (mut b, _rx) = alive("<!doctype html><body><p id=p>nada</p><div id=d></div><button id=b>b</button><script>document.getElementById('b').onclick=function(){\
            document.getElementById('d').innerHTML='<script>document.getElementById(\\'p\\').textContent=\\'mal\\'<\\/script>';\
            var s=document.createElement('script');s.textContent='document.getElementById(\\'p\\').textContent+=\\' bien\\'';document.body.appendChild(s)}</script>");
        press(&mut b, "b");
        until(&mut b, "script añadido", |b| says(b, "nada bien"));
    }

    #[test]
    fn nested_brackets_are_read_once_and_built_ins_can_be_extended() {
        // Leído de las dos maneras en cada nivel, esto no acabaría nunca.
        let deep = format!("{}1{}", "(0,".repeat(60), ")".repeat(60));
        let (b, _rx) = alive(&format!("<!doctype html><body><p id=p></p><script>var x={deep};String.doble=function(s){{return s+s}};String.prototype.eco=function(){{return this+'!'}};\
            var o={{}};o[Symbol.iterator]=function(){{var n=0;return{{next:function(){{return n<3?{{value:n++,done:false}}:{{done:true}}}}}}}};var t='';for(var v of o)t+=v;\
            document.getElementById('p').textContent=[x,String.doble('a'),'b'.eco(),t,String.prototype.slice.call('hola',1),String.fromCodePoint(233)].join(' ')</script>"));
        assert!(says(&b, "1 aa b! 012 ola é"));
    }

    #[test]
    fn layers_follow_their_number_and_veils_let_see_through() {
        let html = "<!doctype html><body style='margin:0'>\
            <div id=a style='position:absolute;z-index:9;left:0;top:0;width:50px;height:50px;background:#ff0000'></div><div style='position:fixed;z-index:5;left:0;top:0;width:100px;height:50px;background:#0000ff'></div>\
            <div style='position:relative;z-index:1;left:200px;top:0;width:50px;height:50px;background:#00ff00'><i style='position:absolute;z-index:99;left:0;top:0;width:20px;height:20px;background:#ff0000'></i></div><div style='position:absolute;z-index:2;left:200px;top:0;width:10px;height:10px;background:#0000ff'></div>\
            <div style='position:relative;left:300px;top:-50px;width:50px;height:50px'><i style='position:absolute;z-index:3;left:0;top:0;width:20px;height:20px;background:#ff0000'></i></div><div style='position:absolute;z-index:2;left:300px;top:0;width:50px;height:50px;background:#0000ff'></div>\
            <div style='position:absolute;left:500px;top:0'><i style='position:relative;display:block;width:50px;height:50px;background:#ff0000'></i></div><div style='position:absolute;left:500px;top:0;width:50px;height:50px;background:#0000ff'></div>\
            <div style='position:absolute;left:400px;top:0;width:50px;height:50px;background:#000;opacity:.5'><i style='display:block;width:20px;height:20px;background:#fff'></i></div><script>1</script>";
        let (mut b, _rx) = alive(html);
        let c = b.render_frame().to_framebuffer();
        let at = |x: usize, y: usize| c[(y + chrome::TOP_PAD as usize) * b.win_size.0 as usize + x] & 0xff_ffff;
        assert_eq!((at(10, 10), at(70, 10)), (0xff0000, 0x0000ff), "más número, más arriba, aunque la otra sea fija");
        assert_eq!((at(205, 5), at(215, 15)), (0x0000ff, 0xff0000), "lo de dentro no sale de su capa");
        assert_eq!((at(305, 5), at(340, 40)), (0xff0000, 0x0000ff), "sin número, sus hijos compiten fuera");
        assert_eq!(at(510, 10), 0x0000ff, "a igual número, el último del documento");
        assert_eq!(at(410, 10), 0xffffff);
        assert!((0x7f..=0x81).contains(&(at(440, 40) & 0xff)), "{:x}", at(440, 40));
    }

    #[test]
    fn a_grid_of_pieces_shows_a_different_piece_in_each_cell() {
        // Como los retos de imágenes: la misma foto, corrida en % dentro de cada celda.
        let cell = |x: i32, y: i32| format!("<div style='position:absolute;overflow:hidden;left:{}px;top:{}px;width:50px;height:50px'><b id=p{x}{y} style='position:relative;display:block;width:100px;height:100px;left:-{}%;top:-{}%'><i style='position:absolute;left:0;top:0;width:50px;height:50px;background:#ff0000'></i><i style='position:absolute;left:50px;top:0;width:50px;height:50px;background:#00ff00'></i><i style='position:absolute;left:0;top:50px;width:50px;height:50px;background:#0000ff'></i></b></div>", x * 60, y * 60, x * 100, y * 100);
        let (mut b, _rx) = alive(&format!("<!doctype html><body style='margin:0;background:#fff'>{}{}{}<p id=o style='margin-top:200px'></p><script>setInterval(function(){{var r=document.getElementById('p10').getBoundingClientRect();document.getElementById('o').textContent='mide '+r.left+' '+r.top}},100)</script>", cell(0, 0), cell(1, 0), cell(0, 1)));
        let c = b.render_frame().to_framebuffer();
        let at = |x: usize, y: usize| c[(y + chrome::TOP_PAD as usize) * b.win_size.0 as usize + x] & 0xff_ffff;
        assert_eq!((at(25, 25), at(85, 25), at(25, 85)), (0xff0000, 0x00ff00, 0x0000ff));
        until(&mut b, "medida", |b| says(b, "mide 10 0"));
    }

    #[test]
    fn a_page_can_bring_its_own_font() {
        let face = |family: &str, ranges| web::FontFace { family: family.into(), weight: (400, 400), italic: false, ranges, url: String::new() };
        let mut book = FontBook::new();
        let page = web::render_viewport("<p style='font:16px/1 \"Mi Letra\", serif'>hola</p><p style='font-family:otra'>hola</p>", "", 1.0, false, (800.0, 600.0));
        let tree = Tree::from_visuals(&page.visuals, "");
        let keys: Vec<_> = tree.elems.iter().filter(|e| e.tag == "p").map(|e| e.font_key()).collect();
        let before = (book.measure(keys[0], "iiii"), book.measure(keys[1], "iiii"));
        assert_eq!(layout::faces_used(&tree, &[face("mi letra", vec![]), face("nadie", vec![]), face("otra", vec![(0x400, 0x4ff)])]).len(), 1, "solo la que hace falta");
        // La de ancho fijo se distingue enseguida por la medida.
        assert!(book.add(&face("mi letra", vec![(0, 0x7f)]), include_bytes!("fonts/DroidSansMono.ttf").to_vec()));
        assert!(book.measure(keys[0], "iiii") > before.0 * 1.5);
        assert_eq!(book.measure(keys[1], "iiii"), before.1);
        book.clear_web();
        assert_eq!(book.measure(keys[0], "iiii"), before.0);
        assert!(!book.add(&face("mi letra", vec![]), b"nada".to_vec()));
    }

    #[test]
    fn a_hidden_field_filled_by_a_frame_is_sent() {
        let inner = "<button id=ok onclick='parent.postMessage(`vale-123`,`*`)'>ok</button>";
        let (mut b, rx) = alive(&format!("<!doctype html><body><form action='/ver?k=1' method=POST><input name=n value=Jane><div style='width:300px;height:80px'><div><iframe width=300 height=70 srcdoc=\"{inner}\"></iframe></div><textarea id=resp name=respuesta style='display:none'></textarea></div><input type=submit id=va value=Enviar></form><p id=o>-</p><script>onmessage=function(e){{document.getElementById('resp').value=e.data;document.getElementById('o').textContent='listo'}}</script>"));
        until(&mut b, "marco", |b| b.view.as_ref().unwrap().tree.elems.iter().any(|e| e.id == "ok"));
        press(&mut b, "ok");
        until(&mut b, "respuesta puesta", |b| says(b, "listo"));
        press(&mut b, "va");
        let start = Instant::now();
        let (_, ask, _) = loop { b.handle_open(None); if let Ok(r) = rx.try_recv() { break r } assert!(start.elapsed() < Duration::from_secs(5), "no se envía"); std::thread::sleep(Duration::from_millis(5)); };
        assert_eq!(ask.url, "https://e.org/ver?k=1");
        assert_eq!(String::from_utf8(ask.body.unwrap().1).unwrap(), "n=Jane&respuesta=vale-123");
    }

    #[test]
    fn going_back_stays_in_a_page_that_moves_by_itself() {
        let (mut b, rx) = alive("<!doctype html><body><button id=a>a</button><a id=h href='#z'>h</a><p id=o>inicio</p><p id=z>z</p><script>var o=document.getElementById('o');document.getElementById('a').onclick=function(){history.pushState({n:1},'','/uno');o.textContent='uno'};onpopstate=function(e){o.textContent='vuelta '+JSON.stringify(e.state)+location.pathname}</script>");
        press(&mut b, "a");
        until(&mut b, "paso nuevo", |b| says(b, "uno") && b.current_url == "https://e.org/uno" && b.hist_index == 1);
        b.go_back(None);
        until(&mut b, "atrás sin cargar", |b| says(b, "vuelta null/dir/"));
        assert_eq!((b.current_url.as_str(), b.hist_index, b.loading), ("https://e.org/dir/", 0, false));
        b.go_forward(None);
        until(&mut b, "adelante", |b| says(b, "vuelta {\"n\":1}/uno"));
        assert!(rx.try_recv().is_err(), "no se ha pedido nada");
        // A una página anterior de verdad sí se va cargándola.
        b.history.insert(0, "https://e.org/antes".into());
        b.docs.insert(0, 0);
        b.hist_index = 1;
        b.go_back(None);
        assert_eq!(rx.try_recv().unwrap().1.url, "https://e.org/antes");
    }

    #[test]
    fn the_mouse_is_told_as_it_happens_also_inside_frames() {
        let inner = "<body style=margin:0><div id=d style=height:80px;width:200px>dentro</div><p id=n>-</p><script>var l=[],t=0,d=document.getElementById(`d`);[`mouseover`,`mousemove`,`mousedown`,`mouseup`,`click`,`mouseout`].forEach(function(k){d.addEventListener(k,function(e){l.push(k.slice(5)||k,e.clientX,e.screenX-e.clientX,e.movementX,e.buttons,e.isTrusted);if(k==`mousedown`)t=e.timeStamp;if(k==`mouseup`)l.push(e.timeStamp-t>90);document.getElementById(`n`).textContent=l.join(` `)})})</script>";
        let (mut b, _rx) = alive(&format!("<!doctype html><body style='margin:0'><p id=f>fuera</p><iframe id=m style='margin-left:300px' width=400 height=300 srcdoc=\"{inner}\"></iframe><p id=o>-</p><script>document.getElementById('m').onmouseover=function(){{document.getElementById('o').textContent='sobre el marco'}}</script>"));
        until(&mut b, "marco", |b| b.view.as_ref().unwrap().tree.elems.iter().any(|e| e.id == "d"));
        let n = b.view.as_ref().unwrap().tree.elems.iter().position(|e| e.id == "d").unwrap();
        let r = b.hits.iter().find(|h| h.1 == n).unwrap().0;
        b.handle_mouse_move(r.0 + 10.0, r.1 + 5.0);
        until(&mut b, "entra", |b| says(b, "over 10 300 0 0 true move 10 300 0 0 true") && says(b, "sobre el marco"));
        b.handle_mouse_move(r.0 + 14.0, r.1 + 5.0);
        until(&mut b, "se mueve", |b| says(b, "move 14 300 4 0 true"));
        b.handle_mouse_down(r.0 + 14.0, r.1 + 5.0);
        until(&mut b, "aprieta sin soltar", |b| says(b, "down 14 300 0 1 true") && !says(b, "up"));
        std::thread::sleep(Duration::from_millis(100));
        b.handle_mouse_up(r.0 + 14.0, r.1 + 5.0, None);
        until(&mut b, "suelta y hace clic", |b| says(b, "up 14 300 0 0 true true click 14 300 0 0 true"));
        b.handle_mouse_move(5.0, chrome::TOP_PAD + 20.0);
        until(&mut b, "sale", |b| says(b, "out"));
    }

    #[test]
    fn a_frame_takes_clicks_letters_links_and_forms() {
        let hex = |h: &str| format!("data:text/html,{}", h.bytes().map(|b| format!("%{b:02X}")).collect::<String>());
        let last = hex("<!doctype html><p id=ult>llegada</p>");
        let inner = hex(&format!("<!doctype html><body style='margin:0'><p id=dice>-</p><button id=toca>toca</button><input id=letra><a id=va href='{last}'>va</a><script>var $=function(i){{return document.getElementById(i)}};$('toca').onclick=function(e){{$('dice').textContent='en '+(e.clientX<200&&e.clientY<200)+' '+innerWidth;parent.postMessage('tocado','*')}};$('letra').oninput=function(){{$('dice').textContent='letra '+this.value}}</script>"));
        let (mut b, rx) = alive(&format!("<!doctype html><body style='margin:0'><div style='height:300px'></div><p id=o>-</p><iframe style='margin-left:300px;border:0' width=400 height=200 src=\"{inner}\"></iframe><script>onmessage=function(e){{document.getElementById('o').textContent='oye '+e.data+' '+e.origin}}</script>"));
        until(&mut b, "marco dibujado", |b| b.view.as_ref().unwrap().tree.elems.iter().any(|e| e.id == "toca"));
        press(&mut b, "toca");
        until(&mut b, "clic dentro, con sus coordenadas", |b| says(b, "en true 400") && says(b, "oye tocado null"));
        press(&mut b, "letra");
        b.field_key(Key::Char('q'), false, false, false, None);
        until(&mut b, "letra dentro", |b| says(b, "letra q"));
        press(&mut b, "va");
        until(&mut b, "el enlace cambia solo el marco", |b| says(b, "llegada") && says(b, "oye tocado"));
        assert!(rx.try_recv().is_err(), "la página sigue siendo la misma");
    }

    #[test]
    fn a_page_knows_where_things_are_and_can_ask_to_move() {
        let (mut b, _rx) = alive("<!doctype html><style>body{margin:0}#c{margin:10px;width:200px;height:50px;padding:5px}</style><body><div id=c>caja</div><p id=o>-</p><p id=r>-</p><button id=ve>ve</button><div style='height:3000px'></div><p id=fin>final</p><input id=i><script>\
            var $=function(i){return document.getElementById(i)};\
            addEventListener('scroll',function(){$('r').textContent='baja '+(scrollY>500)});\
            new IntersectionObserver(function(l){if(l[l.length-1].isIntersecting)$('fin').textContent='visto'}).observe($('fin'));\
            $('c').addEventListener('mouseenter',function(){var r=this.getBoundingClientRect();$('o').textContent='en '+[r.left,r.top,r.width,r.height].join()});\
            $('ve').onclick=function(){history.pushState({},'','/otra?x');$('i').focus();$('fin').scrollIntoView()}</script>");
        b.handle_mouse_move(50.0, chrome::TOP_PAD + 30.0);
        until(&mut b, "medida al pasar el ratón", |b| says(b, "en 10,10,210,60"));
        assert!(!says(&b, "visto"), "aún no se ve");
        press(&mut b, "ve");
        until(&mut b, "dirección nueva", |b| b.current_url == "https://e.org/otra?x");
        until(&mut b, "se ha desplazado", |b| says(b, "baja true") && says(b, "visto"));
        assert!(b.scroll_y > 1000.0);
        assert!(b.fields.focus.is_some());
        b.renamed("https://malo.org/".into(), web::live::Step::New);
        assert_eq!(b.current_url, "https://e.org/otra?x");
    }

    #[test]
    fn page_adapts_to_the_drawer_and_its_width() {
        let (mut b, _rx) = alive("<!doctype html><style>#a{display:none}@media(max-width:700px){#a{display:block}}</style><body><p id=a>estrecha</p><p id=w>ancha</p><script>addEventListener('resize',function(){document.getElementById('w').textContent='mide '+innerWidth})</script>");
        assert!(!says(&b, "estrecha"));
        b.menu.open = true;
        b.menu.progress = 1.0;
        chrome::resize_drawer(400.0, 1000.0);
        until(&mut b, "aviso de medida", |b| says(b, "mide 600") && says(b, "estrecha"));
        assert_eq!(b.page_layer.as_ref().unwrap().width(), 600);
        assert!(b.frags[b.root].w <= 600.0);
        chrome::resize_drawer(250.0, 1000.0);
        until(&mut b, "menú más estrecho", |b| says(b, "mide 750") && !says(b, "estrecha"));
        b.menu.open = false;
        b.menu.progress = 0.0;
        until(&mut b, "ancho entero", |b| says(b, "mide 1000"));
        assert_eq!(b.page_layer.as_ref().unwrap().width(), 1000);
    }

    #[test]
    fn link_hit_test_reverse_order() {
        let links = vec![
            (10.0, 10.0, 100.0, 30.0, "outer".to_owned()),
            (20.0, 12.0, 50.0, 25.0, "inner".to_owned()),
        ];
        assert_eq!(link_at(&links, 30.0, 15.0).as_deref(), Some("inner"));
        assert_eq!(link_at(&links, 80.0, 15.0).as_deref(), Some("outer"));
        assert_eq!(link_at(&links, 5.0, 15.0), None);
    }

    #[test]
    fn address_pill_focus_submit_and_menu_layering() {
        let mut b = test_browser();
        let (req_tx, req_rx) = mpsc::channel::<Load>();
        b.req_tx = req_tx;
        b.addr.set_url_display("https://example.com/start");
        b.history = vec![
            "https://example.com/".to_owned(),
            "https://example.com/start".to_owned(),
        ];
        b.hist_index = 1;
        b.current_url = "https://example.com/start".to_owned();

        // Cursor shapes: I-beam on pill, hand on circular menu button, arrow on page.
        assert_eq!(b.cursor_shape_at(300.0, 59.0), CursorShape::IBeam);
        assert_eq!(b.cursor_shape_at(25.0, 59.0), CursorShape::Hand);
        assert_eq!(b.cursor_shape_at(400.0, 400.0), CursorShape::Arrow);

        // First click focuses and selects all (Android setSelectAllOnFocus(true)).
        b.handle_mouse_down(300.0, 59.0);
        b.handle_mouse_up(300.0, 59.0, None);
        assert!(b.addr.focused);
        assert_eq!(b.addr.selected_text().as_deref(), Some("https://example.com/start"));

        // Typing replaces the selected URL instead of appending to it.
        b.handle_address_key(Key::Char('w'), false, false, false, None);
        assert_eq!(b.addr.text, "w");
        for ch in "ikipedia.org".chars() {
            b.handle_address_key(Key::Char(ch), false, false, false, None);
        }
        assert_eq!(b.addr.text, "wikipedia.org");

        // Enter submits `https://wikipedia.org` to the worker, unfocuses and closes menu.
        b.handle_address_key(Key::Return, false, false, false, None);
        let (_, url, _) = req_rx.try_recv().expect("navigation request sent");
        assert_eq!(url.url, "https://wikipedia.org");
        assert!(!b.addr.focused);
        assert_eq!(b.addr.text, "https://wikipedia.org");

        // Worker `Done` updates pill when unfocused, never while focused.
        b.current_url = "https://es.wikipedia.org/wiki/Rust".to_owned();
        b.sync_address_loaded("https://es.wikipedia.org/wiki/Rust");
        assert_eq!(b.addr.text, "https://es.wikipedia.org/wiki/Rust");
        b.handle_mouse_down(200.0, 59.0);
        b.handle_mouse_up(200.0, 59.0, None);
        assert!(b.addr.focused);
        // Simulate `Done` of a redirect: current_url advances, field untouched while focused.
        b.current_url = "https://redirected.example/".to_owned();
        b.sync_address_loaded("https://redirected.example/");
        assert_eq!(b.addr.text, "https://es.wikipedia.org/wiki/Rust");

        // Escape restores current URL and unfocuses; Backspace while focused edits, never goes back.
        b.handle_address_key(Key::Char('Z'), false, false, false, None);
        b.handle_address_key(Key::Escape, false, false, false, None);
        assert!(!b.addr.focused);
        assert_eq!(b.addr.text, "https://redirected.example/");
        b.history.push("https://redirected.example/".to_owned());
        b.hist_index = b.history.len() - 1;
        let idx_before = b.hist_index;

        b.handle_mouse_down(200.0, 59.0);
        b.handle_mouse_up(200.0, 59.0, None);
        b.handle_address_key(Key::End, false, false, false, None);
        b.handle_address_key(Key::Backspace, false, false, false, None);
        assert_eq!(b.addr.text, "https://redirected.example");
        assert_eq!(b.hist_index, idx_before);
        assert!(req_rx.try_recv().is_err(), "Backspace must not navigate back");

        // Opening the drawer unfocuses the pill; clicking its shifted location hits the veil.
        b.handle_address_key(Key::Escape, false, false, false, None);
        b.handle_mouse_down(200.0, 59.0);
        assert!(b.addr.focused);
        // Click on circular menu button unfocuses the pill and opens the drawer.
        b.handle_mouse_down(25.0, 59.0);
        assert!(!b.addr.focused, "MouseDown outside pill unfocuses it");
        b.handle_mouse_up(25.0, 59.0, None);
        assert!(b.menu.open, "menu button opened drawer");
        assert!(!b.addr.focused);

        b.menu.progress = 1.0;
        let dx = chrome::content_x_offset(1.0, b.win_size.0 as f32);
        let px = 82.0 + dx + 60.0;
        assert_eq!(b.menu_action_at(px, 59.0), MenuAction::Dismiss);
        assert_eq!(b.cursor_shape_at(px, 59.0), CursorShape::Arrow);
        b.handle_mouse_down(px, 59.0);
        assert!(!b.addr.focused, "click on scrim must not focus pill");
        b.handle_mouse_up(px, 59.0, None);
        assert!(!b.menu.open, "clicking scrim dismissed the menu");
    }

    #[test]
    fn top_tab_bar_actions_switch_close_new_and_window_buttons() {
        let mut b = test_browser();
        b.win_size = (1120, 760);
        // Local about pages load without network via worker channel mock? Navigate pushes to req_tx
        // (test_browser's req_rx is dropped, navigate handles send failure gracefully).
        b.navigate(chrome::HOME_URL, true, None);
        let l = chrome::tab_bar_layout(1120.0, b.tabs.len());
        assert_eq!(b.tabs.len(), 1);

        // Click `+` pill in top bar creates a second tab and switches to it.
        let px = l.plus.0 + 10.0;
        let py = l.plus.1 + 14.0;
        assert_eq!(b.menu_action_at(px, py), MenuAction::TabBarNewTab);
        assert_eq!(b.cursor_shape_at(px, py), CursorShape::Hand);
        b.handle_mouse_down(px, py);
        b.handle_mouse_up(px, py, None);
        assert_eq!(b.tabs.len(), 2);
        assert_eq!(b.current_tab, 1);

        // Layout widened for 2 tabs: click tab 0 pill switches back.
        let l2 = chrome::tab_bar_layout(1120.0, 2);
        let t0x = l2.tabs[0].pill.0 + 30.0;
        assert_eq!(b.menu_action_at(t0x, 19.0), MenuAction::TabBarSelect(0));
        b.handle_mouse_down(t0x, 19.0);
        b.handle_mouse_up(t0x, 19.0, None);
        assert_eq!(b.current_tab, 0);

        // Add a third tab so we can close a *background* tab from its pill `×`.
        b.new_tab(None);
        b.select_tab(2, None);
        assert_eq!(b.current_tab, 2);
        assert_eq!(b.tabs.len(), 3);
        let l3 = chrome::tab_bar_layout(1120.0, 3);
        let c0 = l3.tabs[0].close.unwrap();
        let (cx, cy) = (c0.0 + 10.0, c0.1 + 10.0);
        assert_eq!(b.menu_action_at(cx, cy), MenuAction::TabBarClose(0));
        b.handle_mouse_down(cx, cy);
        b.handle_mouse_up(cx, cy, None);
        assert_eq!(b.tabs.len(), 2, "closed background tab");
        assert_eq!(b.current_tab, 1, "current_tab index shifted down");
        assert!(!b.menu.tabs_view, "closing from pill bar must NOT open drawer tabs view");
        assert!(!b.menu.open, "closing from pill bar must NOT open drawer");

        // Contrast: closing background tab from drawer list keeps opening tabs_view.
        b.menu.open = true;
        b.menu.progress = 1.0;
        b.close_tab(0, None);
        assert!(b.menu.tabs_view, "drawer list close keeps tabs_view open");
        b.menu.tabs_view = false;
        b.menu.close();
        b.menu.progress = 0.0;

        // Empty area of tab bar drags window; cursor is Arrow, never follows page links underneath.
        b.links = vec![(0.0, 0.0, 800.0, 38.0, "https://should-not-click.example".to_owned())];
        let lx = (l3.plus.0 + l3.plus.2 + l3.min_btn.0) * 0.5;
        assert_eq!(b.menu_action_at(lx, 19.0), MenuAction::DragWindow);
        assert_eq!(b.cursor_shape_at(lx, 19.0), CursorShape::Arrow);

        // Window buttons at far right execute OS actions with a real window (no-op without window),
        // and WinClose sets quit_requested (which run_window checks to exit cleanly).
        let w = 1120.0;
        assert_eq!(b.menu_action_at(w - 23.0, 19.0), MenuAction::WinClose);
        assert_eq!(b.menu_action_at(w - 69.0, 19.0), MenuAction::WinMaximizeRestore);
        assert_eq!(b.menu_action_at(w - 115.0, 19.0), MenuAction::WinMinimize);
        assert_eq!(b.cursor_shape_at(w - 23.0, 19.0), CursorShape::Hand);
        b.handle_mouse_up(w - 115.0, 19.0, None); // WinMinimize with win=None must not panic
        b.handle_mouse_up(w - 69.0, 19.0, None); // WinMaximizeRestore with win=None
        assert!(!b.quit_requested);
        b.handle_mouse_down(w - 23.0, 19.0);
        b.handle_mouse_up(w - 23.0, 19.0, None);
        assert!(b.quit_requested, "top-right close button requests clean app exit");
    }

    #[test]
    fn address_pill_home_hint_and_search_target() {
        let mut b = test_browser();
        let (req_tx, req_rx) = mpsc::channel::<Load>();
        b.req_tx = req_tx;

        // Navigating to about:inicio clears text so the hint is shown.
        b.navigate(chrome::HOME_URL, true, None);
        let _ = req_rx.try_recv(); // drain the about:inicio worker request
        assert!(b.addr.text.is_empty());
        b.sync_address_loaded(chrome::HOME_URL);
        assert!(b.addr.text.is_empty());

        // Free-text query with accents -> DuckDuckGo HTML endpoint percent-encoded.
        b.addr.focus_select_all();
        for ch in "café con leche".chars() {
            b.handle_address_key(Key::Char(ch), false, false, false, None);
        }
        b.handle_address_key(Key::Return, false, false, false, None);
        let (_, url, _) = req_rx.try_recv().unwrap();
        assert_eq!(
            url.url,
            "https://html.duckduckgo.com/html/?q=caf%C3%A9%20con%20leche"
        );

        // about:ajustes typed directly navigates locally.
        b.addr.focus_select_all();
        b.handle_address_key(Key::Char('a'), false, false, false, None);
        b.addr.select_all();
        b.addr.insert_str("about:ajustes");
        b.handle_address_key(Key::Return, false, false, false, None);
        let (_, url2, _) = req_rx.try_recv().unwrap();
        assert_eq!(url2.url, chrome::SETTINGS_URL);
        assert_eq!(b.addr.text, chrome::SETTINGS_URL);
    }

    #[test]
    fn parse_size_validates() {
        assert_eq!(parse_size("1024x768").unwrap(), (1024, 768));
        assert!(parse_size("10x10").is_err());
        assert!(parse_size("abc").is_err());
    }
}
