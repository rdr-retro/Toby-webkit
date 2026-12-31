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
//!   asteroid-desktop --google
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
mod dialog;
mod edit;
mod keys;
mod marks;
mod notice;
mod fields;
mod fonts;
mod heap;
mod flow;
mod layout;
mod paint;
mod pick;
mod shade;
mod vault;
mod view;
mod window;
mod woff;
#[cfg(any(target_os = "android", feature = "embed"))]
pub mod phone;

// Dentro de otro programa, el reparto de memoria es cosa suya.
#[cfg(not(feature = "embed"))]
#[global_allocator]
static HEAP: heap::Own = heap::Own;

use chrome::MenuAction;
use fields::{Fields, Outcome};
use fonts::FontBook;
use layout::{compute_layout, paint_page, Fragment, LinkRect, Tree};
use paint::Canvas;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use view::{page_room, After, Out, View};
use window::{CursorShape, Event, Key, Window};

const DEFAULT_URL: &str = "https://www.google.com/";
const MAX_HISTORY: usize = 15;
const WHEEL_STEP: f32 = 60.0;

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

struct TabState {
    url: String,
    history: Vec<String>,
    hist_index: usize,
    title: String,
    scroll_y: f32,
    /// Su página, viva, mientras se mira otra pestaña.
    kept: Option<Box<View>>,
    /// Es la que se deja: al cambiar, su página se guarda.
    leaving: bool,
    /// Adónde ha pedido ir mientras no se veía.
    pending: Option<android::Ask>,
    /// Qué ventana es, y quién la abrió.
    seat: web::live::Seat,
    /// Cuándo se miró por última vez.
    seen: Instant,
}

impl TabState {
    fn fresh() -> Self {
        Self {
            url: chrome::HOME_URL.to_owned(),
            history: vec![chrome::HOME_URL.to_owned()],
            hist_index: 0,
            title: String::new(),
            scroll_y: 0.0,
            kept: None,
            leaving: false,
            pending: None,
            seat: web::live::Seat { window: web::live::new_window(), ..Default::default() },
            seen: Instant::now(),
        }
    }
}

struct Browser {
    /// La página: todo lo que se ve y se toca dentro de la ventana.
    v: View,
    history: Vec<String>,
    /// Qué página puso cada paso: varios pueden ser de la misma.
    docs: Vec<u64>,
    hist_index: usize,
    latest_id: Arc<AtomicU64>,
    loading_since: Instant,
    /// Solo ha cambiado la barra o el menú: la página ya pintada vale.
    chrome_dirty: bool,
    page_layer: Option<Canvas>,
    win_size: (u32, u32),
    req_tx: mpsc::Sender<Load>,
    menu: chrome::MenuUi,
    tabs: Vec<TabState>,
    current_tab: usize,
    addr: edit::EditBox,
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
                if ask.url.starts_with("http") { vault::settle() }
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

impl std::ops::Deref for Browser { type Target = View; fn deref(&self) -> &View { &self.v } }
impl std::ops::DerefMut for Browser { fn deref_mut(&mut self) -> &mut View { &mut self.v } }

impl Browser {
    /// La vista sabe cuánto sitio tiene y si hay algo encima.
    fn sync(&mut self) {
        self.v.size = self.page_size();
        self.v.covered = self.menu.is_active();
        self.v.away = self.addr.focused;
    }
    /// Hace lo que la vista ha pedido.
    fn attend(&mut self, win: Option<&Window>) {
        let (id, here) = (self.v.page_id, self.tabs[self.current_tab].seat.window);
        for o in std::mem::take(&mut self.v.out) {
            // Si ya se mira otra página, de esta solo queda lo que diga a otras ventanas.
            if (self.v.page_id, self.tabs[self.current_tab].seat.window) != (id, here) && !matches!(o, Out::Window(_)) { continue }
            match o {
                // Con otra página en camino, lo que pidiera esta ya no cuenta.
                Out::Go(ask) => self.open(ask, true, win),
                Out::Moved(url, step) => self.renamed(url, step),
                Out::Back(n) => { let to = self.hist_index as i64 + n as i64; if n != 0 && to >= 0 { self.go_to(to as usize, win) } }
                Out::Copy(s) => if let Some(w) = win { w.set_clipboard(&s) },
                Out::Window(w) => self.window(w, win),
                Out::Title => self.update_title(win),
            }
        }
    }
    /// Con `TOBY_ACCESO=carpeta`, al aparecer ahí un fichero `pide` se deja al
    /// lado el esqueleto de la página que se ve.
    fn sketch(&mut self) {
        let Some(dir) = std::env::var_os("TOBY_ACCESO").map(PathBuf::from).filter(|d| d.is_absolute()) else { return };
        if fs::remove_file(dir.join("pide")).is_ok() { self.v.whisper(web::live::Act::Bones(dir.join("esqueleto.html"))) }
    }
    fn handle_open(&mut self, win: Option<&Window>) { if web::live::watching() { self.sketch() } self.sync(); self.v.handle_open(); self.attend(win); self.attend_kept(win) }
    /// Las páginas de las otras pestañas siguen atendiendo, sin pintarse.
    fn attend_kept(&mut self, win: Option<&Window>) {
        for i in 0..self.tabs.len() {
            let Some(t) = self.tabs.get_mut(i) else { return };
            let Some(v) = t.kept.as_mut() else { continue };
            v.handle_open();
            let id = t.seat.window;
            for o in std::mem::take(&mut v.out) {
                if let Out::Window(w) = o { self.window(w, win); continue }
                let Some(t) = self.tabs.get_mut(i).filter(|t| t.seat.window == id && t.kept.is_some()) else { continue };
                match o {
                    Out::Go(ask) => { t.url = ask.url.clone(); t.pending = Some(ask); t.kept = None }
                    Out::Moved(url, _) => { if let Some(s) = t.history.get_mut(t.hist_index) { *s = url.clone() } t.url = url }
                    _ => {}
                }
            }
            if self.tabs.get(i).is_none_or(|t| t.seat.window != id) { return }
        }
    }
    fn tab_of(&self, window: u64) -> Option<usize> { self.tabs.iter().position(|t| t.seat.window == window) }
    /// Cuenta algo a la página de una pestaña, se vea o no.
    fn tell_tab(&mut self, window: u64, act: web::live::Act) {
        let Some(i) = self.tab_of(window) else { return };
        if i == self.current_tab { self.v.whisper(act) } else if let Some(v) = &mut self.tabs[i].kept { v.whisper(act) }
    }
    /// Lo que una página pide de otra ventana.
    fn window(&mut self, word: web::live::Word, win: Option<&Window>) {
        use web::live::{Act, Seat, Word};
        match word {
            Word::Open { to, url, name, from, base } => {
                if self.tabs.len() >= 60 || url != "about:blank" && !android::valid(&url) { return }
                web::live::diary("ventana", &format!("la página abre otra: {url}"));
                self.remember_tab();
                let seat = Seat { window: to, opener: from.map(|f| (f, base.clone())), name, from: String::new() };
                // Al lado de la que la abre.
                let at = self.current_tab + 1;
                self.tabs.insert(at, TabState { url: url.clone(), history: vec![url.clone()], pending: Some(android::Ask { url, from: base, ..Default::default() }), seat, ..TabState::fresh() });
                self.switch_tab(at, win);
            }
            Word::Say { to, .. } | Word::Call { to, .. } => self.tell_tab(to.window, Act::Window(word)),
            Word::Go { to, url, base } => {
                if to.realm != 0 || !android::valid(&url) { return }
                let ask = android::Ask { url: url.clone(), from: base, ..Default::default() };
                match self.tab_of(to.window) {
                    Some(i) if i == self.current_tab => self.open(ask, true, win),
                    Some(i) => { let t = &mut self.tabs[i]; t.history.truncate(t.hist_index + 1); t.history.push(url.clone()); t.hist_index = t.history.len() - 1; t.url = url; t.pending = Some(ask); t.kept = None }
                    None => {}
                }
            }
            // Solo se cierra lo que abrió una página, y solo lo cierra quien lo abrió o ella misma.
            Word::Close { to, by } => if let Some(i) = self.tab_of(to) {
                let seat = &self.tabs[i].seat;
                if seat.opener.as_ref().is_some_and(|o| to == by || o.0.window == by) { self.close_tab_from_bar(i, win) }
            },
        }
    }
    /// Una ventana abierta por otra dice a esta dónde está, o que se ha cerrado.
    fn tell_opener(&mut self, seat: &web::live::Seat, url: Option<String>) {
        if let Some((o, _)) = &seat.opener { self.tell_tab(o.window, web::live::Act::Other(*o, web::live::Spot { window: seat.window, realm: 0 }, url)) }
    }
    fn handle_image(&mut self, m: android::ImageLoaded) {
        if m.page_id == self.v.page_id { return self.v.handle_image(m) }
        if let Some(v) = self.tabs.iter_mut().filter_map(|t| t.kept.as_mut()).find(|v| v.page_id == m.page_id) { v.handle_image(m) }
    }
    fn click(&mut self, x: f32, y: f32, pressed: Option<usize>, win: Option<&Window>) { self.sync(); self.v.click(x, y, pressed); self.attend(win) }
    fn settle(&mut self, outcome: Outcome, win: Option<&Window>) { self.v.settle(outcome); self.attend(win) }
    fn tell(&mut self, act: web::live::Act, after: After, win: Option<&Window>) { self.v.tell(act, after); self.attend(win) }
    fn chosen(&mut self, i: usize, win: Option<&Window>) { self.v.chosen(i); self.attend(win) }
    fn field_key(&mut self, key: Key, ctrl: bool, alt: bool, shift: bool, win: Option<&Window>) -> bool {
        self.sync();
        let mut clip = |text: Option<String>| match (text, win) {
            (Some(s), Some(w)) => { w.set_clipboard(&s); None }
            (None, Some(w)) => w.get_clipboard(),
            _ => None,
        };
        let used = self.v.field_key(key, ctrl, alt, shift, &mut clip);
        self.attend(win);
        used
    }
    fn new(
        jar: PathBuf,
        fonts: FontBook,
        latest_id: Arc<AtomicU64>,
        req_tx: mpsc::Sender<Load>,
        img_tx: mpsc::Sender<android::ImageLoaded>,
        size: (u32, u32),
    ) -> Self {
        let mut v = View::new(jar, fonts, img_tx, size);
        (v.top, v.low) = (chrome::TOP_PAD, chrome::BOTTOM_PAD);
        Self {
            v,
            history: Vec::new(),
            docs: Vec::new(),
            hist_index: 0,
            latest_id,
            loading_since: Instant::now(),
            chrome_dirty: true,
            page_layer: None,
            win_size: size,
            req_tx,
            menu: chrome::MenuUi::new(),
            tabs: vec![TabState::fresh()],
            current_tab: 0,
            addr: edit::EditBox::new(),
            marks: marks::Marks::default(),
            mouse_down: false,
            maximized: false,
            quit_requested: false,
        }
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
            t.url = self.v.current_url.clone();
            t.history = self.history.clone();
            t.hist_index = self.hist_index;
            t.scroll_y = self.v.scroll_y;
            t.title = title;
            t.leaving = true;
            t.seen = Instant::now();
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
        // Cada pestaña tiene su página: la que se deja sigue viva donde estaba.
        let next = self.tabs[index].kept.take();
        let alive = next.is_some();
        let mut v = next.map_or_else(|| View::new(self.v.jar.clone(), FontBook::new(), self.v.img_tx.clone(), self.v.size), |b| *b);
        (v.top, v.low) = (self.v.top, self.v.low);
        let old = std::mem::replace(&mut self.v, v);
        for (i, t) in self.tabs.iter_mut().enumerate() { if std::mem::take(&mut t.leaving) && i != index && !old.loading && old.open.is_some() { t.kept = Some(Box::new(old)); break } }
        // Las que hace más que no se miran se vuelven a cargar al volver, salvo
        // que alguna ventana abierta desde ellas las necesite.
        let needed: Vec<u64> = self.tabs.iter().filter_map(|t| t.seat.opener.as_ref().map(|o| o.0.window)).collect();
        while self.tabs.iter().filter(|t| t.kept.is_some()).count() > 12 {
            let Some(t) = self.tabs.iter_mut().filter(|t| t.kept.is_some() && !needed.contains(&t.seat.window)).min_by_key(|t| t.seen) else { break };
            t.kept = None;
        }
        self.page_layer = None;
        let t = &mut self.tabs[index];
        let tab = TabState { url: t.url.clone(), history: t.history.clone(), hist_index: t.hist_index, scroll_y: t.scroll_y, pending: t.pending.take(), ..TabState::fresh() };
        if alive {
            self.history = tab.history;
            self.hist_index = tab.hist_index;
            // Solo se sabe qué página puso el paso en el que está.
            self.docs = vec![0; self.history.len()];
            let id = self.v.page_id;
            if let Some(d) = self.docs.get_mut(self.hist_index) { *d = id }
            self.sync();
            (self.v.layout_dirty, self.v.paint_dirty) = (true, true);
            let url = self.v.current_url.clone();
            self.addr.unfocus();
            self.addr.set_url_display(&url);
            self.update_title(win);
            return;
        }
        if let Some(ask) = tab.pending {
            (self.history, self.hist_index) = (tab.history, tab.hist_index);
            return self.open(ask, false, win);
        }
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
        let gone = self.tabs.remove(index).seat;
        self.tell_opener(&gone, None);
        if self.tabs.is_empty() {
            self.tabs.push(TabState {
                url: String::new(),
                history: Vec::new(),
                ..TabState::fresh()
            });
        }
        if index == self.current_tab {
            // Al cerrar una ventana se vuelve a la que la abrió.
            let target = gone.opener.as_ref().and_then(|o| self.tab_of(o.0.window)).unwrap_or(index.min(self.tabs.len() - 1));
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
                let size = self.win_size;
                if self.fields.popup_click(size, x, y) {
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
                    let title = self.live_title();
                    self.marks.toggle(&self.v.current_url, &title);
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
            MenuAction::Outside => {
                if let Some(mut c) = outside(&self.v.current_url) {
                    self.menu.close();
                    // Aparte: el otro navegador puede tardar en abrirse.
                    std::thread::spawn(move || if let Err(e) = c.status() { eprintln!("no se ha podido abrir otro navegador: {e}") });
                }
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

    /// Sitio de la página: al lado del menú lateral si está abierto.
    fn page_size(&self) -> (u32, u32) {
        let (w, h) = self.win_size;
        let menu = if self.menu.open { chrome::menu_offset(w as f32).round() as u32 } else { 0 };
        (w.saturating_sub(menu).max(1), h)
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
            && resolved != "about:blank"
            && !android::valid(&resolved)
        {
            self.error = Some(format!("Direccion no admitida: {resolved}"));
            self.paint_dirty = true;
            return;
        }

        // Solo desde los ajustes: una página no puede cerrar las sesiones de otras.
        if resolved == chrome::NAME_URL {
            if ask.from == chrome::SETTINGS_URL {
                web::use_own_name(!web::own_name());
                marks::keep_own_name(web::own_name());
            }
            return self.navigate(chrome::SETTINGS_URL, push_history, win);
        }
        if resolved == chrome::FORGET_URL {
            if ask.from != chrome::SETTINGS_URL { return self.navigate(chrome::SETTINGS_URL, push_history, win) }
            vault::forget();
            for t in &mut self.tabs { t.kept = None }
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
        self.sync();
        let (page_id, vp) = self.v.start(&resolved);
        self.v.out.clear();
        self.docs.truncate(self.hist_index);
        self.docs.resize(self.history.len(), 0);
        if let Some(d) = self.docs.get_mut(self.hist_index) { *d = page_id }
        self.latest_id.store(page_id, Ordering::Relaxed);
        self.loading_since = Instant::now();
        if let Some(w) = win {
            w.set_title(&format!("Cargando {resolved} — Toby nav"));
        }
        let _ = self.req_tx.send((page_id, android::Ask { url: resolved, seat: self.tabs[self.current_tab].seat.clone(), ..ask }, vp));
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
                        let seat = self.tabs[self.current_tab].seat.clone();
                        self.tell_opener(&seat, Some(final_url.clone()));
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
        if act == MenuAction::PassToPage && !self.menu.is_active() && self.v.over_text(x, y) { return CursorShape::IBeam }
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
        self.sync();
        if page { self.v.press(x, y) } else { self.fields.pressed = None; let was = self.fields.blur(); self.paint_dirty |= was }
        if !self.menu.is_active() && chrome::in_address(x, y, self.menu.progress, w) {
            if !self.addr.focused {
                self.addr.focus_select_all();
            } else {
                self.addr
                    .click_to_caret(&self.v.fonts, x, w, self.menu.progress, false);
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
            self.v.drag(x, y);
        }
        let open = self.fields.popup.is_some();
        self.paint_dirty |= open;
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
        self.v.let_go(x, y);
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

    fn render_chrome(&mut self, page: &Canvas) -> Canvas {
        let w = self.win_size.0;
        let ar = chrome::address_rect(w as f32, self.menu.progress);
        self.addr
            .ensure_caret_visible(&self.v.fonts, (ar.2 - 28.0).max(1.0));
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

struct Cli {
    /// Acceso interactivo con el perfil habitual y sin registro de la página.
    google: bool,
    screenshot: Option<PathBuf>,
    size: (u32, u32),
    wait_ms: u64,
    self_test: bool,
    bench: bool,
    /// Textos que se pulsan, en orden, antes de la captura.
    presses: Vec<String>,
    alive: bool,
    /// Texto que se escribe en el primer campo y se envía.
    typed: Option<String>,
    url: String,
}

fn parse_cli(mut args: impl Iterator<Item = String>) -> Result<Cli, String> {
    let mut cli = Cli {
        google: false,
        screenshot: None,
        size: (1120, 760),
        wait_ms: 3500,
        self_test: false,
        bench: false,
        presses: Vec::new(),
        alive: false,
        typed: None,
        url: DEFAULT_URL.to_owned(),
    };
    let mut url_set = false;
    let mut first = true;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--google" => {
                if !first || args.next().is_some() { return Err("Usa --google sin más opciones para entrar a mano en la ventana de Toby".into()) }
                cli.google = true;
                cli.url = chrome::GOOGLE_ACCOUNT.to_owned();
                return Ok(cli);
            }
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
            #[cfg(feature = "pruebas")]
            "--escribe" => cli.typed = Some(args.next().ok_or("--escribe requiere un texto")?),
            #[cfg(feature = "pruebas")]
            "--pulsa" => cli.presses.push(args.next().ok_or("--pulsa requiere un texto")?),
            #[cfg(feature = "pruebas")]
            "--hasta" => std::env::set_var("TOBY_HASTA", args.next().ok_or("--hasta requiere un trozo de dirección")?),
            // La página viva, como en la ventana, y no solo su primera imagen.
            "--viva" => cli.alive = true,
            "--banco" => cli.bench = true,
            "--self-test" => cli.self_test = true,
            "-h" | "--help" => {
                println!(
                    "asteroid-desktop [URL]\n  --google    Abrir la cuenta de Google en Toby, con su nombre propio y sin registro\n  --screenshot out.png [--size WxH] [--wait MS] [--viva] [URL]\n  --self-test"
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
        first = false;
    }
    Ok(cli)
}

/// Lo que abre una página en el navegador del sistema. Solo páginas de la web: ni
/// ficheros ni otros programas. La dirección va como un argumento, sin intérprete.
fn outside(url: &str) -> Option<std::process::Command> {
    if !(url.starts_with("https://") || url.starts_with("http://")) || url.chars().any(|c| c.is_control() || c == ' ' || c == '"') { return None }
    let (program, before): (&str, &[&str]) = if cfg!(windows) { ("rundll32", &["url.dll,FileProtocolHandler"]) } else if cfg!(target_os = "macos") { ("open", &[]) } else { ("xdg-open", &[]) };
    let mut c = std::process::Command::new(program);
    c.args(before).arg(url).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    Some(c)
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
    let vp = page_room(size, chrome::TOP_PAD);
    // Solo cambian si se escribe en ella, y eso es cosa de las pruebas.
    #[cfg_attr(not(feature = "pruebas"), allow(unused_mut))]
    let (mut page, mut final_url) = android::load(url, &jar, vp, |_, _| {})?;
    let mut filled = Fields::new(&page.sending, &page.controls);
    #[cfg(not(feature = "pruebas"))]
    let _ = typed;
    #[cfg(feature = "pruebas")]
    if let Some(text) = typed {
        // Como a mano: se escribe en el primer campo que se ve y se pulsa Intro.
        filled.autofocus();
        if filled.focus.is_none() {
            let first = page.visuals.iter().find_map(|v| match &**v {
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
                let ask = android::Ask { url: r.url, body: r.body, from: final_url.clone(), ..Default::default() };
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
    let drawings = tree.drawings(|_| false);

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

    images.extend(drawings);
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
    let mut addr = edit::EditBox::new();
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
        // TOBY_PACIENCIA: segundos que se le dan a una página muy larga.
        let most = std::env::var("TOBY_PACIENCIA").ok().and_then(|v| v.parse().ok()).unwrap_or(40);
        let limit = Instant::now() + Duration::from_secs(most);
        let until = std::env::var("TOBY_HASTA").ok();
        let mut quiet = Instant::now();
        while Instant::now() < limit && (b.loading || quiet.elapsed() < Duration::from_millis(ms)) && !until.as_ref().is_some_and(|u| b.current_url.contains(u.as_str())) {
            if b.loading { quiet = Instant::now() }
            for m in stage_rx.try_iter() { b.take_worker(m, None) }
            b.handle_open(None);
            for m in img_rx.try_iter() { b.handle_image(m) }
            // Como en la ventana: lo que cambia se coloca y se pinta.
            if !b.loading && (b.layout_dirty || b.paint_dirty) { b.render_frame(); }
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
    #[cfg(not(feature = "pruebas"))]
    let _ = (presses, typed);
    #[cfg(feature = "pruebas")]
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
    #[cfg(feature = "pruebas")]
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
    println!("Al final: {} «{}»", b.current_url, b.live_title());
    let canvas = b.render_frame();
    if let Some(v) = b.view.as_ref().filter(|_| std::env::var_os("TOBY_REGISTRO").is_some_and(|v| v == "cajas")) { print_boxes(&v.tree, &b.frags, b.root, 0) }
    let _ = fs::remove_file(&jar);
    canvas.save_png(out)
}

/// Milisegundos por imagen de lo que más se repite al usar la ventana.
fn run_bench(url: &str, size: (u32, u32)) -> Result<(), String> {
    let jar = prepare_jar();
    let vp = page_room(size, chrome::TOP_PAD);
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
    android::use_jar(&jar);
    if let Some(d) = vault::folder() { android::remember_strict(d.join("https")) }
    vault::start();
    browser.navigate(&start_url, true, Some(&win));

    let mut last_drag_click: Option<(Instant, f32, f32)> = None;
    let mut suppress_up_after_drag = false;
    // La ventana ha encogido: hay que enseñar el campo donde se escribe.
    let mut squeezed = false;
    loop {
        for event in win.poll() {
            match event {
                Event::Close => {
                    break;
                }
                Event::Resize(w, h) => {
                    if w > 0 && h > 0 && (w, h) != browser.win_size {
                        squeezed = h < browser.win_size.1;
                        browser.win_size = (w, h);
                        browser.layout_dirty = true;
                        browser.paint_dirty = true;
                        browser.scroll_y = browser.scroll_y.min(browser.max_scroll());
                    }
                }
                Event::Open(url) => browser.navigate(&url, true, Some(&win)),
                Event::MouseWheel(_, dy) => {
                    if browser.fields.popup_scroll(-dy.signum() as i32) {
                        browser.paint_dirty = true;
                    } else if !browser.menu.is_active() && { let (x, y) = browser.mouse; !browser.scroll_inside(x, y, -dy * WHEEL_STEP) } {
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
                        if browser.menu.is_active() { browser.menu.close(); browser.paint_dirty = true; continue }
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
                            browser.v.unpick();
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
            // Una página que no se sabe pintar no cierra las demás: se deja en blanco.
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| browser.render_frame())) {
                Ok(canvas) => win.update(&canvas.to_framebuffer(), browser.win_size.0, browser.win_size.1),
                Err(_) => { eprintln!("Esta página no se puede pintar"); browser.v.give_up() }
            }
            if std::mem::take(&mut squeezed) { browser.v.reveal_focus() }
        }

        win.tell(browser.addr.focused || browser.fields.focus.as_ref().is_some_and(|f| browser.fields.controls.get(f.control).is_some_and(|c| c.writable())), browser.menu.is_active() || browser.hist_index > 0);
        // En reposo despierta con cada evento; en una animación, a 60 por segundo.
        win.wait(if browser.menu.animating() { 4 } else if browser.loading { 14 } else { 25 });
    }

    browser.latest_id.store(0, Ordering::Relaxed);
    vault::save();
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
    let cli = match parse_cli(std::env::args().skip(1)) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Error: {e}");
            return 2;
        }
    };
    if cli.google {
        // Antes de arrancar los hilos. El registro normal incluye lo tecleado.
        std::env::remove_var("TOBY_REGISTRO");
        std::env::remove_var("TOBY_ACCESO");
    }
    // El nombre se aplica a toda la ventana, sin excepciones por dominio ni
    // cambios en la preferencia que se guardó en Ajustes.
    web::use_own_name(cli.google || marks::own_name_kept());
    // Sin nadie delante, las páginas tienen que saberlo.
    web::live::driven(cli.screenshot.is_some() || cli.bench);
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
    if let (Some(out), false) = (&cli.screenshot, !cli.alive && cli.presses.is_empty() && std::env::var_os("TOBY_MENU").is_none()) {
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
        assert_eq!(page.title, "Nueva pestaña");
        let has_wiki = page.visuals.iter().any(
            |v| matches!(&**v, web::Visual::Box { url, .. } if url.starts_with("https://es.wikipedia.org")),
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
        b.view = Some(view::PageView {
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
        let (page, open) = web::open_live(html.to_owned(), "https://e.org/dir/".to_owned(), (1000.0, 620.0), b.tabs[0].seat.clone()).unwrap();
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
    fn a_login_popup_uses_one_real_gesture() {
        let (mut b, rx) = alive(r#"<!doctype html><button id=p>Acceder</button><p id=o></p>
            <script>
            const a = navigator.userActivation;
            function estado(){ return [a.hasBeenActive, a.isActive].join('/'); }
            p.onclick = () => { o.textContent += ' clic ' + estado(); };
            p.click();
            p.onmousedown = () => { o.textContent = estado(); open('about:blank'); };
            p.onclick = () => { o.textContent += ' ' + estado() + ' ' + (open('about:blank') === null); };
            </script>"#);
        assert!(says(&b, "clic false/false"), "el clic de un script no da permiso");
        press(&mut b, "p");
        until(&mut b, "abrir una ventana", |b| b.tabs.len() >= 2);
        assert_eq!(rx.try_recv().unwrap().1.url, "about:blank");
        b.close_tab_from_bar(1, None);
        until(&mut b, "consumir el permiso", |b| says(b, "true/true true/false true"));
        assert_eq!(b.tabs.len(), 1);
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
    fn only_web_pages_open_in_another_browser() {
        let c = outside("https://e.org/a?b=1&c=$(x);y").unwrap();
        assert_eq!(c.get_args().last().unwrap(), "https://e.org/a?b=1&c=$(x);y");
        for u in ["about:inicio", "file:///etc/passwd", "javascript:alert(1)", "data:text/html,x", "-h", "https://e.org/ x", ""] { assert!(outside(u).is_none(), "{u}") }
    }

    /// La página puede preparar el envío al salir del campo, antes de perder el foco.
    #[test]
    fn typed_field_changes_once_before_blur_and_submit() {
        let html = "<!doctype html><form id=f method=post action=/paso>\
            <input id=q name=q><input type=hidden id=h name=h><button id=va>Siguiente</button></form>\
            <script>var q=document.getElementById('q'),h=document.getElementById('h');\
            q.oninput=function(){if(q.value==='x')document.getElementById('va').focus()};\
            q.onchange=function(){h.value+='c'};q.onblur=function(){h.value+='b'};\
            document.getElementById('f').onsubmit=function(){h.value+='s'}</script>";
        for (how, value, events) in [
            ("clic", "ab", "cbs"), ("tabulador", "ab", "cbs"), ("intro", "ab", "cs"),
            ("script", "x", "cbs"), ("sin escribir", "", "bs"),
        ] {
            let (mut b, rx) = alive(html);
            press(&mut b, "q");
            typing(&mut b, value);
            if how == "tabulador" { b.field_key(Key::Tab, false, false, false, None); }
            if how == "intro" { b.field_key(Key::Return, false, false, false, None); } else { press(&mut b, "va") }
            until(&mut b, how, |b| b.current_url.ends_with("/paso"));
            let body = rx.try_recv().unwrap().1.body.unwrap().1;
            assert_eq!(String::from_utf8(body).unwrap(), format!("q={value}&h={events}"), "{how}");
        }
    }

    /// Lo que rellena la página justo antes de enviar tiene que ir en el envío.
    #[test]
    fn what_the_page_fills_in_before_sending_is_sent() {
        let form = |code: &str| format!("<!doctype html><body><form id=f action=/s><input id=q name=q><input type=hidden id=h name=h value=no><button id=va name=va value=1>Va</button></form><script>var f=document.getElementById('f'),h=document.getElementById('h'),va=document.getElementById('va');{code}</script>");
        let slow = "var t=Date.now();while(Date.now()-t<3600);";
        for (what, code, want) in [
            ("al enviar", "f.addEventListener('submit',function(){h.value='si'})".to_owned(), "q=a&h=si&va=1"),
            ("al pulsar el botón", "va.addEventListener('click',function(){h.value='si'})".to_owned(), "q=a&h=si&va=1"),
            ("más tarde", "f.addEventListener('submit',function(e){e.preventDefault();setTimeout(function(){h.value='si';f.submit()},50)})".to_owned(), "q=a&h=si"),
            ("más tarde y con botón", "var ya;f.addEventListener('submit',function(e){if(ya)return;e.preventDefault();ya=1;Promise.resolve().then(function(){h.value='si';f.requestSubmit(va)})})".to_owned(), "q=a&h=si&va=1"),
            ("un campo nuevo", "f.addEventListener('submit',function(){var i=document.createElement('input');i.type='hidden';i.name='n';i.value='2';f.prepend(i)})".to_owned(), "n=2&q=a&h=no&va=1"),
            ("calculando un rato", format!("f.addEventListener('submit',function(){{{slow}h.value='si'}})"), "q=a&h=si&va=1"),
        ] {
            for enter in [true, false] {
                let (mut b, rx) = alive(&form(&code));
                press(&mut b, "q");
                typing(&mut b, "a");
                if enter { b.field_key(Key::Return, false, false, false, None); } else { press(&mut b, "va") }
                until(&mut b, what, |b| b.current_url.contains("/s?"));
                assert_eq!(rx.try_recv().unwrap().1.url, format!("https://e.org/s?{want}"), "{what}, intro: {enter}");
            }
        }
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
    fn sheets_added_by_a_script_say_when_they_arrive() {
        let (mut b, _rx) = alive("<p id=o></p><script>function f(n,h){var l=document.createElement('link');l.rel='stylesheet';l.href=h;l.onload=l.onerror=function(e){o.textContent+=n+e.type+' '};document.head.appendChild(l)}\
            setTimeout(function(){f('a','data:text/css,p{color:red}');setTimeout(function(){f('b','nada:x')},200)},50)</script>");
        until(&mut b, "aload y berror", |b| says(b, "aload") && says(b, "berror"));
    }

    #[test]
    fn a_popover_goes_above_everything_and_closes_outside() {
        let (mut b, _rx) = alive("<body style='margin:0'><style>#m{position:absolute;inset:auto;margin:0;border:0;padding:0;width:80px;height:60px;top:10px;left:20px;background:#f00}#m:popover-open{color:#010203}</style>\
            <div style='position:relative;z-index:1;opacity:.9;margin:0 0 0 200px;overflow:hidden;height:30px'><button id=a popovertarget=m>abre</button><div id=m popover><b id=i>menu</b></div></div>\
            <div style='position:relative;z-index:9;width:300px;height:90px;background:#00f' id=z></div><p id=o></p>\
            <script>var n=[];m.addEventListener('beforetoggle',function(e){n.push(e.newState)});m.addEventListener('toggle',function(e){n.push(e.oldState+'>'+e.newState);o.textContent=n.join()+m.matches(':popover-open')+m.popover+/native code/.test(m.showPopover)})</script>");
        let at = |b: &mut Browser, x: usize, y: usize| { let c = b.render_page(); let i = ((y + chrome::TOP_PAD as usize) * c.width() as usize + x) * 4; let p = &c.pixmap.data()[i..i + 3]; (p[0], p[1], p[2]) };
        assert_eq!(at(&mut b, 90, 60), (0, 0, 255), "cerrado no se ve");
        press(&mut b, "a");
        until(&mut b, "open,closed>opentrueautotrue", |b| says(b, "open,closed>opentrueautotrue"));
        assert_eq!(at(&mut b, 90, 60), (255, 0, 0), "por encima de lo demás, contando desde la página");
        press(&mut b, "i");
        press(&mut b, "z");
        until(&mut b, "closed,open>closedfalse", |b| says(b, "open,closed>open,closed,open>closedfalse"));
        assert_eq!(at(&mut b, 90, 60), (0, 0, 255));
    }

    #[test]
    fn a_drawing_is_cut_by_a_shape_and_can_carry_a_box() {
        let (mut b, _rx) = alive("<body style='margin:0'><svg width='40px' height='40px' viewBox='0 0 400 400' style='display:block'><clipPath id=c><path d='M0 0h200v400H0z'/></clipPath>\
            <g clip-path='url(#c)'><foreignObject width=400 height=400><div style='width:100%;height:100%;background:conic-gradient(#f00 0 25%,#0f0 25% 50%,#00f 50% 75%,#ff0 75%)'></div></foreignObject><rect y=300 width=400 height=100 fill=#000 /></g></svg><p id=o></p>\
            <script>var s=document.querySelector('svg').getBoundingClientRect();o.textContent='mide '+s.width+' '+s.height</script>");
        until(&mut b, "mide 40 40", |b| says(b, "mide 40 40"));
        let c = b.render_page();
        let at = |x: usize, y: usize| { let i = ((y + chrome::TOP_PAD as usize) * c.width() as usize + x) * 4; let p = &c.pixmap.data()[i..i + 3]; (p[0], p[1], p[2]) };
        assert_eq!((at(8, 8), at(8, 26), at(8, 35)), ((255, 255, 0), (0, 0, 255), (0, 0, 0)));
        assert_eq!((at(30, 8), at(30, 35)), ((255, 255, 255), (255, 255, 255)), "fuera del recorte no se pinta");
    }

    #[test]
    fn scaled_things_are_whole_also_at_the_edge_of_the_window() {
        // Mide 400, se ve a la mitad y empieza cerca del borde de abajo: la parte
        // azul cae fuera de la ventana antes de encoger.
        let mut b = alive("<body style='margin:0'><div style='height:500px'></div><div style='width:100px;height:400px;transform:scale(.5);transform-origin:0 0'><i style='display:block;height:100px;background:#f00'></i><i style='display:block;height:100px;background:#00f'></i><i id=k style='display:block;height:40px;background:#0f0'></i></div><p style='height:900px'></p>").0;
        let c = b.render_page();
        let at = |x: usize, y: usize| { let i = ((y + chrome::TOP_PAD as usize) * c.width() as usize + x) * 4; let p = &c.pixmap.data()[i..i + 3]; (p[0], p[1], p[2]) };
        let last = c.height() as usize - chrome::TOP_PAD as usize - 1;
        assert!(last > 530, "{last}");
        for y in 502..last.min(698) {
            let want = match y { ..=548 => (255, 0, 0), 552..=598 => (0, 0, 255), 602..=618 => (0, 255, 0), 623.. => (255, 255, 255), _ => continue };
            assert_eq!(at(20, y), want, "fila {y}");
        }
    }

    #[test]
    fn the_field_being_written_stays_above_the_keyboard() {
        let mut b = alive("<body style='margin:0'><div style='height:420px'></div><input id=q style='height:40px'><p style='height:50px'></p></body>").0;
        press(&mut b, "q");
        let low = |b: &Browser| b.seen.iter().map(|r| r.area.3).fold(0.0, f32::max);
        assert!(low(&b) > 450.0);
        b.win_size.1 = 380;
        b.sync();
        (b.layout_dirty, b.paint_dirty) = (true, true);
        b.render_frame();
        b.v.reveal_focus();
        b.render_frame();
        assert!((300.0..=366.0).contains(&low(&b)), "{}", low(&b));
    }

    #[test]
    fn pages_know_if_nobody_is_there() {
        // En la ventana hay una persona; en las capturas, un programa.
        let (mut b, _rx) = alive("<p id=o></p><script>o.textContent='solo: '+navigator.webdriver</script>");
        until(&mut b, "solo: false", |b| says(b, "solo: false"));
        web::live::driven(true);
        let (mut c, _rx) = alive("<p id=o></p><script>o.textContent='solo: '+navigator.webdriver</script>");
        web::live::driven(false);
        until(&mut c, "solo: true", |b| says(b, "solo: true"));
    }

    #[test]
    fn a_field_in_a_row_rises_with_its_number() {
        // Como los campos de acceso: el campo va antes, y encima lleva dos capas
        // que no se ven. Su `z-index` vale por estar en una caja flexible.
        let (mut b, _rx) = alive("<body style='margin:0'><div style='display:flex;position:relative;width:300px;height:56px'><input id=q style='z-index:1;flex:1;border:0'><div style='position:absolute;inset:0;opacity:0;background:#000'></div><div id=l style='position:absolute;inset:0'></div></div><p id=o></p><script>q.onfocus=function(){o.textContent='con foco'}</script>");
        b.handle_mouse_down(100.0, chrome::TOP_PAD + 28.0);
        b.handle_mouse_up(100.0, chrome::TOP_PAD + 28.0, None);
        until(&mut b, "con foco", |b| says(b, "con foco"));
        // Sin caja flexible, como siempre: tapa lo que tiene posición.
        let (mut b, _rx) = alive("<body style='margin:0'><div style='position:relative;width:300px;height:56px'><input id=q style='z-index:1;width:300px;height:56px;border:0'><div id=l style='position:absolute;inset:0'></div></div>");
        let top = b.hit(100.0, chrome::TOP_PAD + 28.0).unwrap();
        assert_eq!(b.view.as_ref().unwrap().tree.elems[top].id, "l");
        b.render_frame();
    }

    #[test]
    fn only_the_settings_page_changes_the_name() {
        let mut b = test_browser();
        assert!(chrome::local_about_html(chrome::SETTINGS_URL).unwrap().contains("Presentarse solo como TobyNav"));
        b.open(android::Ask { url: chrome::NAME_URL.into(), from: "https://e.org/".into(), ..Default::default() }, true, None);
        assert!(!web::own_name(), "una página no puede cambiarlo");
        assert_eq!(b.current_url, chrome::SETTINGS_URL);
    }

    #[test]
    fn pages_are_told_when_transitions_and_animations_end() {
        let (mut b, _rx) = alive("<style>@keyframes k{to{opacity:1}}.t{transition:opacity 60ms ease,transform .05s}.o{opacity:.2;transform:scale(2)}.a{animation:k 40ms 2}</style><div id=c><p id=t class=t>x</p></div><p id=o></p><script>\
            var n=[];function say(e){n.push(e.type+':'+(e.propertyName||e.animationName)+':'+e.elapsedTime);o.textContent=n.slice().sort().join(' ')}\
            c.addEventListener('transitionend',say);t.addEventListener('webkitAnimationEnd',say);t.ontransitionstart=function(){};\
            t.classList.add('o');setTimeout(function(){t.className='a'},200)</script>");
        until(&mut b, "los avisos", |b| says(b, "animationend:k:0.08 transitionend:opacity:0.06 transitionend:transform:0.05"));
    }

    #[test]
    fn data_is_packed_and_unpacked_and_permissions_tell_the_truth() {
        let (mut b, _rx) = alive("<p id=o></p><script>(async function(){var r=[];for(var f of ['gzip','deflate','deflate-raw']){var s=new Blob(['hola '.repeat(400)]).stream().pipeThrough(new CompressionStream(f));var z=new Uint8Array(await new Response(s).arrayBuffer());var t=await new Response(new Blob([z]).stream().pipeThrough(new DecompressionStream(f))).text();r.push(z.length<100,t.length)}\
            try{await new Response(new Blob(['no']).stream().pipeThrough(new DecompressionStream('gzip'))).text()}catch(e){r.push(e.name)}\
            r.push((await navigator.permissions.query({name:'geolocation'})).state);try{await navigator.permissions.query({name:'volar'})}catch(e){r.push(e.name)}\
            var a=document.body.animate({opacity:[0,1]},50);r.push(a.playState);await a.finished;r.push(a.playState);o.textContent=r.join()})()</script>");
        until(&mut b, "comprimir", |b| says(b, "true,2000,true,2000,true,2000,TypeError,denied,TypeError,running,finished"));
    }

    #[test]
    fn icons_kept_apart_are_drawn_where_they_are_used() {
        let mut b = alive("<body style='margin:0'><svg style='display:none'><symbol id=s viewBox='0 0 10 10'><path fill=#f00 d='M0 0h5v10H0z'/></symbol><g id=g><rect width=4 height=4 fill=#00f /></g></svg>\
            <svg style='width:40px;height:40px;display:block'><use href='#s'/></svg><svg width=40 height=40 viewBox='0 0 40 40' style='display:block'><use xlink:href='#g' x=20 y=20 transform='scale(1.5)'/></svg><svg width=20 height=20><use href='#nada'/></svg>").0;
        let c = b.render_page();
        let at = |x: usize, y: usize| { let i = ((y + chrome::TOP_PAD as usize) * c.width() as usize + x) * 4; let p = &c.pixmap.data()[i..i + 3]; (p[0], p[1], p[2]) };
        assert_eq!((at(10, 20), at(30, 20)), ((255, 0, 0), (255, 255, 255)), "llena su caja");
        assert_eq!((at(33, 40 + 33), at(28, 40 + 28)), ((0, 0, 255), (255, 255, 255)), "movido y escalado");
    }

    #[test]
    fn pages_have_their_own_database() {
        let (mut b, _rx) = alive(include_str!("../vm/ecma/pruebas/basedatos.html"));
        until(&mut b, "la base de datos", |b| says(b, "0>2|1|10|ConstraintError|5|3|false|2|BAE|2|1|30:9 30:1 25:2 -1:10|4|2|2|ReadOnlyError|-1|1|-1|1|true|nueva0|AbortError"));
    }

    #[test]
    fn a_grid_can_be_very_long() {
        let mut b = alive("<div style='display:grid;grid-template-columns:1fr 1fr'><i style='grid-row:950/span 200'>a</i><i style='grid-row:1/span 300'>b</i><i style='grid-row:990/span 90'>c</i></div>").0;
        b.render_page();
        b.v.give_up();
        assert!(b.render_page().width() > 0, "en blanco, pero sigue");
    }

    #[test]
    fn what_is_not_seen_keeps_its_place() {
        let page = "<body style='margin:0'><style>.f{display:flex}.f *{height:20px}.o{order:3}.o>*{order:inherit}</style>\
            <div class=f><a id=a href=/x style='visibility:hidden;width:50px'><i id=k style='visibility:visible;width:9px;display:block;background:#f00'></i></a><b id=b style='opacity:0;width:30px'></b><u id=u style='width:10px'></u></div>\
            <div id=c style='clip-path:Circle(0);width:20px;height:20px;background:#00f'></div>\
            <div id=t></div><script>t.textContent=[a.offsetWidth,b.offsetWidth,u.offsetLeft,getComputedStyle(a).visibility].join()</script>";
        let (mut b, _rx) = alive(page);
        until(&mut b, "50,30,80,hidden", |b| says(b, "50,30,80,hidden"));
        let c = b.render_page();
        let at = |x: usize, y: usize| { let i = (y * c.width() as usize + x) * 4; let p = &c.pixmap.data()[i..i + 3]; (p[0], p[1], p[2]) };
        let top = chrome::TOP_PAD as usize;
        assert_eq!(at(4, top + 10), (255, 0, 0), "lo de dentro puede verse");
        assert_eq!(at(10, top + 30), (255, 255, 255), "recortado del todo");
        assert!(b.links.iter().all(|l| !l.4.ends_with("/x")), "lo invisible no se pulsa");
    }

    #[test]
    fn a_denser_screen_shows_the_same_with_more_detail() {
        let draw = |k: f32| {
            let mut c = Canvas::sheet(60, 40, 0xffff_ffff, k);
            c.push_clip(5.0, 5.0, 50.0, 30.0, 6.0);
            c.fill_rect(0.0, 0.0, 30.0, 40.0, 0xffff_0000);
            c.draw_frame(32.0, 8.0, 20.0, 20.0, 4.0, 0xff00_ff00, [2.0; 4], [0xff00_00ff; 4], [1; 4]);
            assert_eq!((c.width(), c.height(), c.clip_bounds()), (60, 40, (5.0, 5.0, 55.0, 35.0)));
            c.pop_clip();
            c
        };
        let (one, three) = (draw(1.0), draw(3.0));
        assert_eq!((three.pixmap.width(), three.pixmap.height()), (180, 120));
        for (x, y) in [(1, 1), (20, 20), (33, 18), (42, 18), (58, 20), (20, 37)] {
            assert_eq!(one.pixmap.pixel(x, y), three.pixmap.pixel(x * 3 + 1, y * 3 + 1), "{x},{y}");
        }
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
    fn small_things_of_a_page_are_where_they_should() {
        let html = "<!doctype html><body style='margin:0'>\
            <div style='display:flex;height:20px'><b style='width:10px;height:10px;background:#f00'></b> &nbsp; <b style='width:10px;height:10px;background:#00f'></b></div>\
            <div style='display:grid;height:40px;grid-auto-flow:column;max-height:40px;grid-template-columns:20px 20px'><i style='height:32px;background:#0f0'></i><i style='height:50%;align-self:start;background:#f0f'></i></div>\
            <div style='position:absolute;left:200px;top:0;width:10px;height:100px;background:#f00;transform:rotate(90deg);transform-origin:5px 100px'></div>\
            <div style='position:absolute;left:0;top:100px;min-height:10px;width:50px'><div><div style='height:10px;margin-bottom:40px;background:#0f0'></div></div><div id=low style='margin-top:30px;height:10px;background:#00f'></div></div>\
            <svg width=40 height=20 style='position:absolute;left:100px;top:150px'><rect width=90 height=20 fill=#f00 /></svg>\
            <details style='position:absolute;left:300px;top:0;width:90px'><summary>t</summary><p style='background:#f00;height:50px'>x</p></details>\
            <a style='position:absolute;left:400px;top:0;width:20px;height:20px;background:#f00;clip:rect(1px,1px,1px,1px)'></a><a style='position:absolute;left:430px;top:0;width:20px;height:20px;background:#f00;clip-path:inset(50%)'></a><a style='position:absolute;left:460px;top:0;width:20px;height:20px;background:#f00;clip-path:inset(10%)'></a><script>1</script>";
        let (mut b, _rx) = alive(html);
        let c = b.render_frame().to_framebuffer();
        let at = |x: usize, y: usize| c[(y + chrome::TOP_PAD as usize) * b.win_size.0 as usize + x] & 0xff_ffff;
        assert!(at(12, 5) == 0xffffff && (14..40).any(|x| at(x, 5) == 0x0000ff), "un espacio fijo separa");
        assert_eq!((at(30, 25), at(30, 50)), (0xff00ff, 0xffffff), "un alto en % es de su hueco");
        assert_eq!((at(290, 100), at(205, 50)), (0xff0000, 0xffffff), "gira alrededor de un punto en píxeles");
        assert_eq!((at(5, 105), at(5, 140), at(5, 155)), (0x00ff00, 0xffffff, 0x0000ff), "dos márgenes seguidos son uno");
        assert_eq!((at(120, 160), at(150, 160)), (0xff0000, 0xffffff), "un dibujo no se sale de su caja");
        assert_eq!((at(410, 10), at(440, 10), at(470, 10)), (0xffffff, 0xffffff, 0xff0000), "recortada del todo no se ve");
        assert_ne!(at(320, 50), 0xff0000, "cerrado no enseña lo de dentro");
    }

    #[test]
    fn text_of_a_page_is_picked_with_the_mouse_and_copied() {
        let html = "<!doctype html><body style='margin:0;font-size:20px;line-height:30px'>\
            <p style='margin:0;width:230px'>Una frase <b>muy</b> larga que ocupa dos<br>o tres renglones</p>\
            <div style='user-select:none'>nada</div><button>boton</button><h2 id=h style='margin:20px 0'><a id=l href='/otra'>Un enlace</a></h2><table><td>uno<td>dos</table><script>1</script>";
        let (mut b, _rx) = alive(html);
        b.render_frame();
        let find = |b: &Browser, t: &str| b.spots.iter().find_map(|s| { let x = b.frags[s.frag].text.as_deref()?; let i = x.find(t)?; Some((s.area.0 + b.fonts.measure(s.key, &x[..i]) + 1.0, (s.area.1 + s.area.3) / 2.0, s.area.0 + b.fonts.measure(s.key, &x[..i + t.len()]) + 1.0)) }).unwrap_or_else(|| panic!("no se ve {t}"));
        let drag = |b: &mut Browser, from: (f32, f32), to: (f32, f32)| { b.v.pressed.0 = None; b.handle_mouse_down(from.0, from.1); b.handle_mouse_move((from.0 + to.0) / 2.0, to.1); b.handle_mouse_move(to.0, to.1); b.handle_mouse_up(to.0, to.1, None); b.render_frame() };
        let (a, z) = (find(&b, "frase"), find(&b, "tres"));
        let before = b.render_frame().to_framebuffer();
        let after = drag(&mut b, (a.0, a.1), (z.2, z.1)).to_framebuffer();
        assert_eq!(b.picked().unwrap(), "frase muy larga que ocupa dos\no tres");
        assert_ne!(before, after, "se ve lo elegido");
        drag(&mut b, (z.2, z.1), (a.0, a.1));
        assert_eq!(b.picked().unwrap(), "frase muy larga que ocupa dos\no tres", "también hacia atrás");
        // Al cambiar de ancho los renglones son otros y lo elegido, lo mismo.
        b.v.size.0 = 160; b.v.layout_dirty = true; b.render_frame();
        assert_eq!(b.picked().unwrap(), "frase muy larga que ocupa dos\no tres");
        b.v.size.0 = b.win_size.0; b.v.layout_dirty = true; b.render_frame();
        // Dos veces, la palabra; tres, el párrafo; una, nada.
        let m = find(&b, "larga");
        b.v.pressed.0 = None;
        for (n, want) in [None, Some("larga"), Some("Una frase muy larga que ocupa dos\no tres renglones")].into_iter().enumerate() {
            b.handle_mouse_down(m.0 + 8.0, m.1); b.handle_mouse_up(m.0 + 8.0, m.1, None);
            assert_eq!(b.picked().as_deref(), want, "{}", n + 1);
        }
        // Arrastrar sobre un enlace elige; no lo abre.
        let l = find(&b, "enlace");
        drag(&mut b, (l.0, l.1), (l.2, l.1));
        assert_eq!((b.picked().as_deref(), b.current_url.as_str()), (Some("enlace"), "https://e.org/dir/"));
        let mut kept = None;
        assert!(b.v.field_key(Key::Char('a'), true, false, false, &mut |_| None));
        assert!(b.v.field_key(Key::Char('c'), true, false, false, &mut |t| { kept = t; None }));
        assert_eq!(kept.unwrap(), "Una frase muy larga que ocupa dos\no tres renglones\n\nUn enlace\n\nuno\tdos");
        b.v.unpick();
        assert!(!b.v.field_key(Key::Char('c'), true, false, false, &mut |_| panic!("nada que copiar")));
    }

    #[test]
    fn backgrounds_corners_and_borders_are_painted_as_written() {
        let icon = "url(\"data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='20' height='20'><rect width='10' height='20'/></svg>\")";
        let at_x = |n: usize, css: &str| format!("<div style='position:absolute;left:{}px;top:0;width:60px;height:60px;box-sizing:border-box;{css}'></div>", n * 100);
        let html = format!("<!doctype html><body style='margin:0'>{}<script>1</script>", [
            at_x(0, "background:linear-gradient(to right,#f00,#00f)"),
            at_x(1, "background:linear-gradient(#0f0,#0f0) no-repeat 50% 50%/20px 20px,#ff0"),
            at_x(2, "background:radial-gradient(circle at center,#f00 0 10px,#00f 10px)"),
            at_x(3, "background:conic-gradient(#f00 25%,#0f0 0 50%,#00f 0)"),
            at_x(4, "background:#f00;border-radius:0 30px 0 0"),
            at_x(5, "border-top:10px solid #f00;border-bottom:10px solid #00f;border-left:none"),
            at_x(6, "border:6px dashed #f00"),
            at_x(7, "background:repeating-linear-gradient(90deg,#f00 0 5px,#0f0 5px 10px)"),
            at_x(8, "background:#f00;width:20px;height:20px;mask:ICONO").replace('\'', "\"").replace("ICONO", &icon.replace('"', "&quot;")),
            at_x(9, "box-shadow:0 5px #f00"),
        ].concat());
        let (mut b, _rx) = alive(&html);
        for (k, i) in b.view.as_ref().unwrap().tree.image_candidates().into_iter().filter_map(|k| { let i = android::decode_inline_image(&k)?; Some((k, i)) }).collect::<Vec<_>>() { b.v.images.insert(k, i); }
        b.paint_dirty = true;
        let c = b.render_frame().to_framebuffer();
        let at = |n: usize, x: usize, y: usize| c[(y + chrome::TOP_PAD as usize) * b.win_size.0 as usize + n * 100 + x] & 0xff_ffff;
        let near = |c: u32, want: u32| [0, 8, 16].iter().all(|s| ((c >> s & 255) as i32 - (want >> s & 255) as i32).abs() < 12);
        assert!(near(at(0, 0, 30), 0xff0000) && near(at(0, 30, 30), 0x7f0080) && near(at(0, 59, 30), 0x0000ff), "degradado");
        assert_eq!((at(1, 30, 30), at(1, 15, 30), at(1, 30, 45)), (0x00ff00, 0xffff00, 0xffff00), "capas con sitio y medida");
        assert_eq!((at(2, 30, 35), at(2, 30, 45)), (0xff0000, 0x0000ff), "redondo");
        assert_eq!((at(3, 45, 15), at(3, 45, 45), at(3, 15, 30)), (0xff0000, 0x00ff00, 0x0000ff), "en abanico");
        assert_eq!((at(4, 1, 6), at(4, 58, 6), at(4, 58, 58)), (0xff0000, 0xffffff, 0xff0000), "cada esquina la suya");
        assert_eq!((at(5, 30, 5), at(5, 30, 55), at(5, 2, 30), at(5, 1, 9)), (0xff0000, 0x0000ff, 0xffffff, 0xff0000), "cada lado el suyo");
        let dashes = (0..60).map(|x| at(6, x, 57) == 0xff0000).collect::<Vec<_>>();
        assert!((2..=6).contains(&dashes.windows(2).filter(|w| w[0] && !w[1]).count()) && at(6, 30, 30) == 0xffffff, "a rayas");
        assert_eq!((at(7, 2, 9), at(7, 7, 9), at(7, 12, 9), at(7, 57, 9)), (0xff0000, 0x00ff00, 0xff0000, 0x00ff00), "se repite");
        assert_eq!((at(8, 5, 10), at(8, 15, 10)), (0xff0000, 0xffffff), "la máscara recorta");
        assert_eq!((at(9, 0, 30), at(9, 30, 6), at(9, 30, 62), at(9, 30, 30)), (0xffffff, 0xffffff, 0xff0000, 0xffffff), "la sombra solo asoma por debajo");
    }

    #[test]
    fn lines_break_before_what_cannot_be_split_and_notes_go_up() {
        let (mut b, _rx) = alive("<!doctype html><body style='margin:0;font-size:16px;line-height:20px'><p style='margin:0;width:150px'>algo de texto <span style='white-space:nowrap'>3 506 730 habitantes</span><sup style='line-height:1'><a href=x><span>9</span></a></sup> fin</p><script>1</script>");
        b.render_frame();
        let find = |t: &str| b.spots.iter().find(|s| b.frags[s.frag].text.as_deref().is_some_and(|x| x.contains(t))).map(|s| s.area).unwrap();
        assert!(find("3 506").0 < 1.0 && find("3 506").1 > find("algo").1 + 10.0, "baja entera");
        let (note, word) = (find("9"), find("habitantes"));
        assert!((note.1 + note.3) / 2.0 < (word.1 + word.3) / 2.0 - 2.5, "{note:?} {word:?}");
    }

    #[test]
    fn the_page_changes_under_the_mouse_and_animations_end() {
        let html = "<!doctype html><style>li ul{display:none}li:hover ul{display:block}a:active{color:#0f0}#c:focus-within{letter-spacing:4px}@keyframes sale{from{opacity:0}to{opacity:1;letter-spacing:7px}}#n{opacity:0;animation:.3s ease sale forwards}</style>\
            <body style='margin:0'><ul style='margin:0'><li><a id=m>menu</a><ul><li id=dentro>dentro</li></ul></li></ul><p id=n>nota</p><div id=c><input id=i></div><script>1</script>";
        let (mut b, _rx) = alive(html);
        b.render_frame();
        let spot = |b: &Browser, id: &str| { let n = b.view.as_ref().unwrap().tree.elems.iter().position(|e| e.id == id)?; b.hits.iter().find(|h| h.1 == n).map(|h| ((h.0.0 + h.0.2) / 2.0, (h.0.1 + h.0.3) / 2.0)) };
        let style = |b: &Browser, id: &str| b.view.as_ref().unwrap().tree.elems.iter().find(|e| e.id == id).map(|e| e.style.clone()).unwrap();
        assert_eq!((style(&b, "n").layout.opacity, style(&b, "n").layout.letter), (1.0, 7.0), "se queda como acaba");
        assert!(spot(&b, "dentro").is_none());
        let m = spot(&b, "m").unwrap();
        b.handle_mouse_move(m.0, m.1);
        until(&mut b, "se abre el menú", |b| spot(b, "dentro").is_some());
        b.handle_mouse_down(m.0, m.1);
        until(&mut b, "apretado", |b| style(b, "m").color == 0xff00ff00);
        b.handle_mouse_up(m.0, m.1, None);
        until(&mut b, "suelto", |b| style(b, "m").color != 0xff00ff00);
        let i = spot(&b, "i").unwrap();
        b.handle_mouse_move(i.0, i.1);
        until(&mut b, "se cierra", |b| spot(b, "dentro").is_none());
        let i = spot(&b, "i").unwrap();
        b.handle_mouse_down(i.0, i.1);
        b.handle_mouse_up(i.0, i.1, None);
        until(&mut b, "con el teclado dentro", |b| style(b, "c").layout.letter == 4.0);
    }

    #[test]
    fn columns_share_the_room_and_titles_keep_their_line() {
        let html = "<!doctype html><style>body{margin:0;line-height:1.5;font-size:10px}.r{display:flex;flex-wrap:wrap;width:400px}.c{flex:1}img{max-width:96%}h1{font-size:40px;margin:0}#m{display:flex;align-items:center;min-height:100px}</style>\
            <div class=r><div class=c id=a><a><img width=512 height=20></a></div><div class=c id=b>dos</div></div><h1 id=t>x</h1><div id=m><i id=i style='width:20px;height:20px'></i></div><script>1</script>";
        let (mut b, _rx) = alive(html);
        b.render_frame();
        let v = b.view.as_ref().unwrap();
        let list = layout::boxes(&v.tree, &b.frags, b.root);
        let of = |id: &str| { let h = &v.tree.elems.iter().find(|e| e.id == id).unwrap().handle; list.iter().find(|x| x.0 == *h).unwrap().1 };
        assert_eq!((of("a")[2], of("b")[0]), (200.0, 200.0), "una imagen que puede encoger no ensancha su columna");
        assert_eq!(of("t")[3], 60.0, "se hereda la proporción");
        assert_eq!(of("i")[1] - of("m")[1], 40.0, "centrado en el alto mínimo");
    }

    #[test]
    fn a_page_built_in_pieces_puts_them_in_their_place() {
        // Como llegan muchas páginas: huecos marcados con comentarios que se rellenan después.
        let html = "<!doctype html><div id=d><!--$?--><template id=B0></template><i>espera</i><!--/$--></div><div hidden id=S0><b>el formulario</b></div><script>var t=document.getElementById('B0'),m=t.previousSibling;m.data='$';var p=t.parentNode;while(t.nextSibling.nodeType!==8)p.removeChild(t.nextSibling);var s=document.getElementById('S0');p.insertBefore(s.firstChild,t.nextSibling);document.title=p.childNodes.length+' '+m.nodeType</script>";
        let (mut b, _rx) = alive(html);
        until(&mut b, "en su sitio", |b| says(b, "el formulario") && !says(b, "espera"));
        assert_eq!(b.live_title(), "4 8");
    }

    #[test]
    fn a_dialog_stays_on_top_and_pushes_nobody() {
        let html = "<!doctype html><style>body{margin:0}.g{display:grid;width:80px;height:300px}</style><dialog class=g>menú</dialog><button id=b style='display:block;height:40px'>Entrar</button><p id=o>-</p><dialog id=d style='border:0'><form method=dialog><input id=u style='width:200px'><button id=k value=si>Aceptar</button></form></dialog><script>b.onclick=()=>{d.showModal();o.textContent='abierto '+(document.activeElement===u)};d.onclose=()=>{o.textContent='cerrado '+d.returnValue+(document.activeElement===b)}</script>";
        let (mut b, _rx) = alive(html);
        b.render_frame();
        let area = |b: &Browser, id: &str| { let n = b.view.as_ref().unwrap().tree.elems.iter().position(|e| e.id == id).unwrap(); b.hits.iter().rev().find(|h| h.1 == n).map(|h| h.0) };
        let r = area(&b, "b").unwrap();
        assert!(r.1 < chrome::TOP_PAD + 40.0, "el menú no empuja: {r:?}");
        let tap = |b: &mut Browser, r: (f32, f32, f32, f32)| { let (x, y) = ((r.0 + r.2) / 2.0, (r.1 + r.3) / 2.0); b.handle_mouse_down(x, y); b.handle_mouse_up(x, y, None) };
        tap(&mut b, r);
        until(&mut b, "se abre", |b| says(b, "abierto true"));
        b.render_frame();
        let d = area(&b, "d").unwrap();
        let (w, h) = (b.win_size.0 as f32, b.win_size.1 as f32);
        assert!(((d.0 + d.2) - w).abs() < 3.0 && ((d.1 + d.3) - chrome::TOP_PAD - h).abs() < 80.0 && d.2 - d.0 < 400.0, "en medio: {d:?} de {w}x{h}");
        assert_ne!(b.hit(r.0 + 5.0, r.1 + 5.0), b.view.as_ref().unwrap().tree.elems.iter().position(|e| e.id == "b"), "lo de debajo no se puede pulsar");
        let k = area(&b, "k").unwrap();
        tap(&mut b, k);
        until(&mut b, "se cierra", |b| says(b, "cerrado sitrue"));
    }

    #[test]
    fn fields_and_buttons_fill_their_column() {
        let html = "<!doctype html><style>body{margin:0}form{display:flex;flex-direction:column;width:300px}section{display:grid;width:300px}*{box-sizing:border-box}</style><form><input id=a><input id=b type=submit value=ya><button id=c>Entrar</button><button id=d style='align-self:flex-start'>x</button><input id=e type=checkbox></form><section><input id=f><button id=g>Entrar</button></section><input id=h style='display:block'><div id=s style='width:50px;height:50px;border-radius:5px;box-shadow:inset 0 0 0 2px #f00'></div><script>1</script>";
        let (mut b, _rx) = alive(html);
        let c = b.render_frame().to_framebuffer();
        let v = b.view.as_ref().unwrap();
        let list = layout::boxes(&v.tree, &b.frags, b.root);
        let of = |id: &str| { let h = &v.tree.elems.iter().find(|e| e.id == id).unwrap().handle; list.iter().find(|x| x.0 == *h).unwrap().1 };
        for id in ["a", "b", "c", "f", "g"] { assert_eq!(of(id)[2], 300.0, "{id}") }
        assert!(of("d")[2] < 60.0 && of("e")[2] < 20.0 && (120.0..220.0).contains(&of("h")[2]), "{:?}", of("h"));
        let s = of("s");
        let at = |x: f32, y: f32| c[((s[1] + y) as usize + chrome::TOP_PAD as usize) * b.win_size.0 as usize + (s[0] + x) as usize] & 0xff_ffff;
        assert_eq!((at(25.0, 1.0), at(1.0, 25.0), at(25.0, 25.0)), (0xff0000, 0xff0000, 0xffffff), "sombra por dentro");
    }

    #[test]
    fn what_a_page_locks_others_can_open() {
        let (mut b, _rx) = alive(&format!("<!doctype html><p id=o>-</p><script>{}</script>", include_str!("../vm/ecma/pruebas/claves.js")));
        until(&mut b, "termina", |b| says(b, "todo") || says(b, "mal:"));
        assert!(says(&b, "todo cuadra"), "{:?}", b.view.as_ref().unwrap().tree.elems.iter().find(|e| e.id == "o").map(|e| e.children.iter().filter_map(|c| if let layout::Child::Text(t) = c { Some(t.clone()) } else { None }).collect::<String>()));
    }

    #[test]
    fn grids_in_a_line_center_once_and_content_rules() {
        let html = "<!doctype html><style>*{box-sizing:border-box}body{margin:0;font-size:10px}.ib{display:inline-grid;place-content:center;width:32px;height:32px;padding:0;border:1px solid}img{max-width:100%}i{display:block;height:10px}</style>\
            <div><button class=ib id=a><svg id=a1 width=16 height=16></svg></button><a class=ib id=b><svg id=b1 width=16 height=16></svg></a></div>\
            <div style='display:grid;width:200px;grid-template-columns:max-content auto'><i id=c style='width:20px'></i><i id=d></i></div>\
            <div style='display:grid;width:200px;grid-template-columns:min-content 1fr'><span id=e style='display:flex;min-width:max-content'><img id=e1 width=16 height=16></span><b>muchas letras seguidas</b></div>\
            <div id=f style='width:max-content;height:5px'><i style='width:70px'></i></div><p id=t class='uno dos' title=secreto data-size=small data-user=ana>Hola ana</p><script>1</script>";
        let (mut b, _rx) = alive(html);
        b.render_frame();
        let v = b.view.as_ref().unwrap();
        let list = layout::boxes(&v.tree, &b.frags, b.root);
        let of = |id: &str| { let h = &v.tree.elems.iter().find(|e| e.id == id).unwrap().handle; list.iter().find(|x| x.0 == *h).unwrap().1 };
        for (o, i) in [("a", "a1"), ("b", "b1")] { let (o, i) = (of(o), of(i)); assert_eq!((i[0] - o[0], i[1] - o[1]), (8.0, 8.0)) }
        assert_eq!(of("a")[1], of("b")[1], "uno al lado del otro");
        assert_eq!((of("d")[0], of("e")[2], of("e1")[2], of("f")[2]), (20.0, 16.0, 16.0, 70.0));
        let to = std::env::temp_dir().join(format!("toby-huesos-{}", std::process::id()));
        b.v.whisper(web::live::Act::Bones(to.clone()));
        until(&mut b, "esqueleto", |_| std::fs::read_to_string(&to).is_ok_and(|t| t.contains("</html>")));
        let t = std::fs::read_to_string(&to).unwrap();
        let _ = std::fs::remove_file(&to);
        assert!(t.contains("<p class=\"uno dos\" data-size=\"small\">xxxx xxx</p>") && !t.contains("secreto") && !t.contains("ana"), "{t}");
    }

    #[test]
    fn many_turned_boxes_are_all_turned() {
        let one = "<b style='display:inline-block;width:20px;height:4px;background:#f00;transform:rotate(90deg)'></b>";
        let (mut b, _rx) = alive(&format!("<!doctype html><body style='margin:0;line-height:30px;width:400px'>{}<script>1</script>", one.repeat(60)));
        let c = b.render_frame().to_framebuffer();
        let wide = b.win_size.0 as usize;
        let longest = (chrome::TOP_PAD as usize..chrome::TOP_PAD as usize + 120).map(|y| (0..400).fold((0, 0), |(run, most), x| if c[y * wide + x] & 0xff_ffff == 0xff0000 { (run + 1, most.max(run + 1)) } else { (0, most) }).1).max().unwrap();
        assert!((2..=5).contains(&longest), "{longest}");
    }

    #[test]
    fn a_page_that_watches_its_fields_notices_the_person() {
        // Como hacen las bibliotecas: una propiedad propia que apunta lo que pone el script.
        let html = "<!doctype html><body style='margin:0'><input id=c type=checkbox style='position:absolute;left:0;top:0;margin:0;width:40px;height:40px'><input id=t style='position:absolute;left:0;top:50px;width:200px;height:30px'><p id=o style='margin-top:100px'>-</p><script>\
            function watch(e,k){var d=Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,k),last=d.get.call(e);Object.defineProperty(e,k,{configurable:true,get(){return d.get.call(this)},set(v){last=v;d.set.call(this,v)}});return ()=>{var n=d.get.call(e),r=n!==last;last=n;return r}}\
            var a=watch(document.getElementById('c'),'checked'),b=watch(t,'value'),said='';c.addEventListener('click',()=>{said+=a()?'marca ':'nada ';document.getElementById('o').textContent=said});t.addEventListener('input',()=>{said+=b()?'letra ':'nada ';document.getElementById('o').textContent=said});</script>";
        let (mut b, _rx) = alive(html);
        b.render_frame();
        for (x, y) in [(20.0, 20.0), (60.0, 65.0)] { b.handle_mouse_down(x, y + chrome::TOP_PAD); b.handle_mouse_up(x, y + chrome::TOP_PAD, None); }
        until(&mut b, "marca", |b| says(b, "marca"));
        b.field_key(Key::Char('a'), false, false, false, None);
        until(&mut b, "escribe", |b| says(b, "marca letra"));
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
    fn google_opens_the_account_in_the_interactive_browser_only() {
        let parse = |args: &[&str]| parse_cli(args.iter().map(|s| s.to_string()));
        let c = parse(&["--google"]).unwrap();
        assert!(c.google && !c.bench && !c.self_test && c.screenshot.is_none());
        assert_eq!(c.url, "https://accounts.google.com/");
        assert!(parse(&["--google", "--screenshot", "x.png"]).is_err());
        assert!(parse(&["--banco", "--google"]).is_err());
        assert!(parse(&["--google", "https://example.org/"]).is_err());
        assert!(!parse(&[]).unwrap().google);
    }

    #[test]
    fn parse_size_validates() {
        assert_eq!(parse_size("1024x768").unwrap(), (1024, 768));
        assert!(parse_size("10x10").is_err());
        assert!(parse_size("abc").is_err());
    }

    // --- Iniciar sesión, con un sitio y un proveedor de verdad en este equipo ---
    // Van aparte y de una en una: las cookies son del programa entero.
    // `cargo test -- --ignored acceso --test-threads=1`

    /// Un servidor mínimo. `f`: ruta, cookies y cuerpo → estado, cabeceras y página.
    fn site(f: impl Fn(&str, &str, &str) -> (&'static str, String, String) + Send + 'static) -> String {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let (mut got, mut buf) = (Vec::new(), [0u8; 4096]);
            let (head, body) = loop {
                let n = s.read(&mut buf).unwrap_or(0);
                got.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&got).into_owned();
                if let Some((h, b)) = text.split_once("\r\n\r\n") {
                    let len = h.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|n| n.trim().parse::<usize>().unwrap())).unwrap_or(0);
                    if b.len() >= len { break (h.to_owned(), b.to_owned()) }
                }
                if n == 0 { break (text, String::new()) }
            };
            let path = head.split(' ').nth(1).unwrap_or("/").to_owned();
            let cookies = head.lines().find_map(|l| l.strip_prefix("Cookie: ")).unwrap_or("").to_owned();
            let (state, more, page) = f(&path, &cookies, &body);
            let _ = write!(s, "HTTP/1.1 {state}\r\nContent-Type: text/html; charset=utf-8\r\n{more}Content-Length: {}\r\nConnection: close\r\n\r\n{page}", page.len());
        });
        at
    }
    struct Person { b: Browser, stage: mpsc::Receiver<WorkerMsg>, img: mpsc::Receiver<android::ImageLoaded> }
    impl Person {
        fn new() -> Person {
            let jar = prepare_jar();
            let (stage_tx, stage) = mpsc::channel();
            let (img_tx, img) = mpsc::channel();
            let latest = Arc::new(AtomicU64::new(0));
            let req = spawn_worker(jar.clone(), Arc::clone(&latest), stage_tx);
            Person { b: Browser::new(jar, FontBook::new(), latest, req, img_tx, (1000, 700)), stage, img }
        }
        fn turn(&mut self) {
            for m in self.stage.try_iter().collect::<Vec<_>>() { self.b.take_worker(m, None) }
            self.b.handle_open(None);
            for m in self.img.try_iter().collect::<Vec<_>>() { self.b.handle_image(m) }
            if self.b.layout_dirty || self.b.paint_dirty { self.b.render_frame(); }
            std::thread::sleep(Duration::from_millis(5));
        }
        fn wait(&mut self, what: &str, done: impl Fn(&Browser) -> bool) {
            let start = Instant::now();
            while self.b.loading || !done(&self.b) {
                assert!(start.elapsed() < Duration::from_secs(12), "no llega: {what}. Se ve en {}: {}", self.b.current_url, self.text());
                self.turn();
            }
        }
        fn text(&self) -> String { self.b.view.as_ref().map_or(String::new(), |v| v.tree.elems.iter().flat_map(|e| e.children.iter()).filter_map(|c| if let layout::Child::Text(t) = c { Some(t.as_str()) } else { None }).collect::<Vec<_>>().join(" ")) }
        fn go(&mut self, url: &str, sees: &str) { self.b.navigate(url, true, None); self.sees(sees) }
        fn sees(&mut self, t: &str) { let t = t.to_owned(); self.wait(&t.clone(), move |b| b.view.as_ref().is_some_and(|v| v.tree.elems.iter().any(|e| e.children.iter().any(|c| matches!(c, layout::Child::Text(x) if x.contains(&t))))) ) }
        fn press(&mut self, id: &str) {
            self.b.render_frame();
            let n = self.b.view.as_ref().unwrap().tree.elems.iter().position(|e| e.id == id).unwrap_or_else(|| panic!("no está {id}"));
            let r = self.b.hits.iter().find(|h| h.1 == n).unwrap_or_else(|| panic!("no se ve {id}")).0;
            let (x, y) = ((r.0 + r.2) / 2.0, (r.1 + r.3) / 2.0);
            self.b.handle_mouse_down(x, y);
            self.b.handle_mouse_up(x, y, None);
            self.turn();
        }
        fn write(&mut self, id: &str, t: &str) { self.press(id); for c in t.chars() { self.b.field_key(Key::Char(c), false, false, false, None); self.turn() } }
    }

    #[test]
    #[ignore]
    fn acceso_con_formulario_y_con_script() {
        let at = site(|path, cookies, body| {
            let inside = cookies.contains("sesion=ana");
            match path {
                "/" => ("200 OK", "Set-Cookie: ficha=f77; HttpOnly; Path=/; SameSite=Lax\r\n".into(), "<!doctype html><form method=post action=/entrar><input type=hidden name=ficha value=f77><input id=u name=usuario><input id=c name=clave type=password><label><input type=checkbox name=seguir id=s>Seguir</label><button id=e>Entrar</button></form>".into()),
                "/entrar" if body == "ficha=f77&usuario=ana&clave=se%2Bcreta&seguir=on" && cookies.contains("ficha=f77") => ("303 See Other", "Location: /cuenta\r\nSet-Cookie: sesion=ana; HttpOnly; Path=/; Max-Age=3600\r\n".into(), String::new()),
                "/entrar" => ("403 No", String::new(), format!("rechazado: {body} | {cookies}")),
                "/cuenta" if inside => ("200 OK", String::new(), "<!doctype html><p>Hola, ana</p><a id=salir href=/salir>Salir</a><script>document.title=document.cookie||'sin ver la sesion'</script>".into()),
                "/cuenta" => ("302 Found", "Location: /\r\n".into(), String::new()),
                "/salir" => ("302 Found", "Location: /js\r\nSet-Cookie: sesion=; Path=/; Max-Age=0\r\n".into(), String::new()),
                "/js" => ("200 OK", String::new(), "<!doctype html><input id=u><input id=c type=password><button id=e>Entrar</button><p id=o>fuera</p><script>e.onclick=async()=>{let r=await fetch('/api/entrar',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({u:document.getElementById('u').value,c:document.getElementById('c').value})});let j=await r.json();localStorage.setItem('quien',j.quien);if(confirm('¿Entrar como '+j.quien+'?'))location.href='/cuenta'}</script>".into()),
                "/api/entrar" if body == r#"{"u":"ana","c":"clave"}"# => ("200 OK", "Set-Cookie: sesion=ana; HttpOnly; Path=/\r\n".into(), r#"{"quien":"ana"}"#.into()),
                _ => ("404 No", String::new(), format!("nada en {path}: {body}")),
            }
        });
        let mut p = Person::new();
        p.go(&format!("{at}/cuenta"), "Seguir");
        p.write("u", "ana");
        p.write("c", "se+creta");
        p.press("s");
        p.press("e");
        p.sees("Hola, ana");
        assert_eq!(p.b.live_title(), "sin ver la sesion", "una cookie de servidor no se enseña a los scripts");
        p.press("salir");
        p.sees("fuera");
        p.write("u", "ana");
        p.write("c", "clave");
        p.press("e");
        p.wait("la pregunta", |b| b.asking.is_some());
        assert_eq!(p.b.asking.as_ref().unwrap().q.text, "¿Entrar como ana?");
        p.b.render_frame();
        p.b.field_key(Key::Return, false, false, false, None);
        p.sees("Hola, ana");
    }

    #[test]
    #[ignore]
    fn acceso_vuelve_al_servicio_desde_el_primer_script() {
        let service = site(|path, cookies, _| match path {
            "/vuelta" => ("303 See Other", "Location: /correo\r\nSet-Cookie: correo=si; HttpOnly; Path=/correo; SameSite=Lax\r\n".into(), String::new()),
            "/correo" if cookies.contains("correo=si") => ("200 OK", String::new(), "<!doctype html><p id=o></p><script>o.textContent='Bandeja desde '+document.referrer</script>".into()),
            _ => ("403 No", String::new(), "Sin sesión".into()),
        });
        let to = service.clone();
        let accounts = site(move |_, _, _| ("200 OK", String::new(), format!("<!doctype html><script>location.replace('{to}/vuelta')</script>")));
        let mut p = Person::new();
        p.go(&format!("{accounts}/fin?paso=2"), &format!("Bandeja desde {accounts}/"));
        assert_eq!(p.b.current_url, format!("{service}/correo"));
        assert!(!p.text().contains("paso=2"));
        p.b.reload(None);
        p.sees("Bandeja desde");
    }

    #[test]
    #[ignore]
    fn acceso_con_ventana_de_otro_sitio() {
        let other = site(|path, _, body| match path.split('?').next().unwrap() {
            "/auth" => ("200 OK", String::new(), format!("<!doctype html><p id=q></p><form method=post action='/ok'><input type=hidden name=para value='{}'><input id=c name=clave type=password><button id=e>Permitir</button></form><script>q.textContent='nombre '+name+(opener?' abierta':' suelta');try{{opener.location.href;q.textContent+=' espia'}}catch(e){{q.textContent+=' '+e.name}}</script>", path.split("para=").nth(1).unwrap_or(""))),
            "/ok" => { let to = String::from_utf8(android::percent_decode(body.split("para=").nth(1).unwrap().split('&').next().unwrap())).unwrap(); ("200 OK", String::new(), format!("<!doctype html><p>Listo</p><script>opener.postMessage({{codigo:'no'}},'https://otro.example');opener.postMessage({{codigo:'abc',l:[1,{{a:new Date(5)}}]}},'{to}');setTimeout(()=>close(),50)</script>")) }
            "/ida" => ("302 Found", format!("Location: {}/vuelta?codigo=abc\r\n", path.split("para=").nth(1).unwrap()), String::new()),
            _ => ("404 No", String::new(), String::new()),
        });
        let from = other.clone();
        let at = site(move |path, cookies, _| match path {
            "/" => ("200 OK", String::new(), format!("<!doctype html><button id=b>Continuar con Otro</button><a id=r href='{from}/ida?para='>Ir</a><input id=n><p id=o>espera</p><script>r.href+=location.origin;var w=open('{from}/auth','x');o.textContent=w===null?'sin permiso':'colada';b.onclick=()=>{{w=open('{from}/auth?para='+location.origin,'acceso','width=500');o.textContent+=' '+w.closed}};onmessage=e=>{{if(e.origin!=='{from}'||e.source!==w)return;o.textContent='codigo '+e.data.codigo+' '+(+e.data.l[1].a);var t=setInterval(()=>{{if(w.closed){{clearInterval(t);o.textContent+=' cerrada'}}}},20)}}</script>")),
            "/vuelta?codigo=abc" => ("302 Found", "Location: /dentro\r\nSet-Cookie: sesion=ana; HttpOnly; Path=/\r\n".into(), String::new()),
            "/dentro" if cookies.contains("sesion=ana") => ("200 OK", String::new(), "Hola, ana".into()),
            _ => ("404 No", String::new(), String::new()),
        });
        let mut p = Person::new();
        p.go(&format!("{at}/"), "sin permiso");
        assert_eq!(p.b.tabs.len(), 1, "nadie ha pulsado nada");
        p.write("n", "a medias");
        p.press("b");
        p.sees("nombre acceso abierta SecurityError");
        assert_eq!((p.b.tabs.len(), p.b.current_tab), (2, 1));
        p.write("c", "x");
        p.press("e");
        p.wait("vuelve sola", |b| b.tabs.len() == 1);
        p.sees("codigo abc 5 cerrada");
        assert_eq!(p.b.fields.controls.iter().find(|c| c.value == "a medias").map(|c| c.kind.as_str()), Some("text"), "lo que se estaba escribiendo sigue ahí");
        // Lo mismo, yendo y viniendo sin otra ventana.
        p.press("r");
        p.sees("Hola, ana");
        assert_eq!(p.b.current_url, format!("{at}/dentro"));
    }

    #[test]
    #[ignore]
    fn acceso_ventanas_del_mismo_sitio() {
        let at = site(|path, _, _| match path {
            "/" => ("200 OK", String::new(), "<!doctype html><button id=b>abrir</button><p id=o>espera</p><script>var w;function fin(a,l){o.textContent=a+l.length+' '+w.location.pathname+' '+w.location.search}b.onclick=()=>{w=window.open('','z');w.document.write('cargando');w.location='/dos?k=1'}</script>".into()),
            "/dos?k=1" => ("200 OK", String::new(), "<!doctype html><button id=f>volver</button><p id=o></p><script>o.textContent='desde '+document.referrer.split('/').pop()+'|'+name;f.onclick=()=>{opener.fin('hecho',[1,2]);setTimeout(()=>{opener.location='/tres';close()},100)}</script>".into()),
            "/tres" => ("200 OK", String::new(), "ya está".into()),
            _ => ("404 No", String::new(), String::new()),
        });
        let mut p = Person::new();
        p.go(&format!("{at}/"), "espera");
        p.press("b");
        p.sees("desde |z");
        p.press("f");
        p.sees("ya está");
        assert_eq!((p.b.tabs.len(), p.b.current_url.clone()), (1, format!("{at}/tres")));
        // Ir a otra pestaña y volver no recarga nada.
        p.go(&format!("{at}/"), "espera");
        let id = p.b.page_id;
        p.b.new_tab(None);
        p.wait("otra", |b| b.page_id != id);
        p.b.select_tab(0, None);
        p.turn();
        assert_eq!(p.b.page_id, id);
        p.sees("espera");
    }

    #[test]
    #[ignore]
    fn acceso_cookies_de_fetch_y_xhr_sin_recargar() {
        let at = site(|path, cookies, _| match path {
            "/" => ("200 OK", String::new(), r#"<!doctype html><p id=o>espera</p><script>
                (async function(){
                    var pasos = [];
                    await fetch('/reto');
                    pasos.push(document.cookie);
                    await fetch('/sin', {credentials:'omit'});
                    pasos.push(document.cookie);
                    var x = new XMLHttpRequest();
                    x.open('GET', '/actualiza', false);
                    x.send();
                    pasos.push(x.status, document.cookie);
                    await fetch('/privada');
                    pasos.push(document.cookie);
                    await fetch('/salir');
                    pasos.push(document.cookie);
                    o.textContent = pasos.join('|')+'fin';
                })();
            </script>"#.into()),
            "/reto" => ("200 OK", "Set-Cookie: paso=uno; Path=/; SameSite=Strict\r\nSet-Cookie: interna=si; HttpOnly; Path=/\r\n".into(), String::new()),
            "/sin" if cookies.is_empty() => ("200 OK", "Set-Cookie: paso=omitida; Path=/\r\n".into(), String::new()),
            "/actualiza" if cookies.contains("paso=uno") && cookies.contains("interna=si") =>
                ("200 OK", "Set-Cookie: paso=dos; Path=/\r\n".into(), String::new()),
            "/privada" => ("200 OK", "Set-Cookie: paso=dos; HttpOnly; Path=/\r\nSet-Cookie: estado=ok; Path=/\r\n".into(), String::new()),
            "/salir" if cookies.contains("paso=dos") => ("200 OK", "Set-Cookie: estado=; Max-Age=0; Path=/\r\n".into(), String::new()),
            _ => ("403 No", String::new(), String::new()),
        });
        let mut p = Person::new();
        p.go(&format!("{at}/"), "paso=uno|paso=uno|200|paso=dos|estado=ok|fin");
        android::forget_cookies();
    }

    #[test]
    #[ignore]
    fn acceso_cookies_del_script_se_aplican_en_el_acto() {
        android::use_jar(&prepare_jar());
        android::bring_cookies("#HttpOnly_cuenta.example\tFALSE\t/\tTRUE\t4102444800\tsesion\ttest\n");
        // Documento local con origen HTTPS. No sale ninguna petición.
        let url = "https://cuenta.example/inicio";
        let html = r#"<!doctype html><title></title><script>
            document.cookie='sesion=cambio; Path=/';
            document.cookie='ajena=x; Domain=otro.example; Path=/';
            document.cookie='paso=uno; Path=/cuenta/; Secure; SameSite=Strict';
            var vistos=[document.cookie];
            history.replaceState(null, '', '/cuenta');
            vistos.push(document.cookie);
            history.replaceState(null, '', '/cuenta/fin');
            vistos.push(document.cookie);
            document.cookie='paso=; Path=/cuenta/; Max-Age=0';
            vistos.push(document.cookie);
            document.title=vistos.join('|');
        </script>"#;
        let (page, _live) = web::open_live(html.into(), url.into(), (1000., 700.), Default::default()).unwrap();
        assert_eq!(page.title, "||paso=uno|");
        assert!(page.effects.cookies.is_empty(), "no se repite al entregar la página");
        assert!(android::lasting_cookies().contains("\tsesion\ttest\n"));
        assert_eq!(android::page_cookies("https://cuenta.example/cuenta/fin"), "");
        android::forget_cookies();
    }
}
