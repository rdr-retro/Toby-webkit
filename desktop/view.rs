//! La vista de una página: la coloca, la pinta y le cuenta lo que hace la
//! persona. No sabe nada de ventanas, pestañas ni barras: quien la usa le da
//! una medida, el ratón y las teclas, y atiende lo que ella pide en `out`.
//! Es la misma para el navegador y para el WebView de ASTEROID.
use crate::fields::{field_at, FieldRect, Fields, Outcome};
use crate::fonts::{self, FontBook};
use crate::layout::{self, compute_layout, paint_page, Fragment, LinkRect, Tree};
use crate::paint::Canvas;
use crate::keys::Key;
use crate::{android, web};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tiny_skia::Pixmap;

/// Lo que la vista no puede hacer sola.
pub enum Out {
    /// Ir a otra página.
    Go(android::Ask),
    /// La dirección ha cambiado sin cargar otra.
    Moved(String, web::live::Step),
    /// Moverse por el historial.
    Back(i32),
    Copy(String),
    /// Algo para otra ventana.
    Window(web::live::Word),
    /// El título puede ser otro.
    Title,
}

/// Lo que hace el navegador tras un suceso si la página no lo impide.
#[derive(Debug, Clone)]
pub enum After {
    Nothing,
    Follow(String),
    Press(usize, Option<(f32, f32, f32, f32)>),
    /// Enviar un formulario con un botón. Lo último, por si la página no contesta.
    Send(Option<String>, Option<String>, web::forms::Request),
}

pub struct PageView {
    pub page_title: String,
    pub tree: Tree,
}

pub type NewFace = (u64, web::FontFace, Option<Vec<u8>>);

pub struct View {
    /// Peticiones pendientes para quien la usa.
    pub out: Vec<Out>,
    /// Medida del sitio que ocupa, y lo que se deja libre arriba y abajo.
    pub size: (u32, u32),
    pub top: f32,
    pub low: f32,
    /// Hay algo por encima: el ratón y las teclas no son para la página.
    pub covered: bool,
    /// Se está escribiendo en otro sitio: la página no puede quitar el foco.
    pub away: bool,
    pub fonts: FontBook,
    /// Fuentes de la página: las pedidas, y por dónde llegan.
    pub faces: Vec<web::FontFace>,
    pub asked_faces: Vec<web::FontFace>,
    pub face_line: (mpsc::Sender<NewFace>, mpsc::Receiver<NewFace>),
    pub current_url: String,
    pub page_bg: Option<u32>,
    pub page_id: u64,
    pub view: Option<PageView>,
    pub images: HashMap<String, image::RgbaImage>,
    pub image_dims: HashMap<String, (u32, u32)>,
    pub pending_images: HashSet<String>,
    pub pixmap_cache: HashMap<String, Pixmap>,
    pub frags: Vec<Fragment>,
    pub root: usize,
    pub links: Vec<LinkRect>,
    pub fields: Fields,
    /// Página a la que pertenece lo escrito.
    pub fields_page: u64,
    pub seen: Vec<FieldRect>,
    /// Qué elemento hay en cada sitio y qué zonas se desplazan por dentro.
    pub hits: Vec<((f32, f32, f32, f32), usize)>,
    pub scrollers: Vec<layout::Scroller>,
    /// Scripts de la página abierta, que siguen atendiendo.
    pub open: Option<web::OpenPage>,
    /// Lo que se hará cuando la página conteste a un suceso.
    pub waiting: Option<(u64, Instant, After)>,
    pub sent: u64,
    pub told: Option<usize>,
    /// Medida que conoce la página, y desde cuándo la ventana tiene la suya.
    pub told_size: (u32, u32),
    pub size_since: (Instant, (u32, u32)),
    /// Lo último que sabe la página de sus medidas, el desplazamiento y el ratón.
    pub told_boxes: Vec<(String, [f32; 4])>,
    pub told_scroll: f32,
    pub told_mouse: (f32, f32),
    /// Elemento donde se ha apretado el botón, si la página ya lo sabe.
    pub held: Option<String>,
    pub held_at: (f32, f32),
    /// Texto elegido, el de la página en orden y el que se ve.
    pub pick: Option<crate::pick::Pick>,
    pub bits: Vec<crate::pick::Bit>,
    pub spots: Vec<crate::pick::Spot>,
    /// La última vez que se apretó, dónde, y cuántas van seguidas.
    pub pressed: (Option<Instant>, (f32, f32), u8),
    pub new_images: Vec<(String, u32, u32)>,
    /// Pregunta de la página que espera respuesta.
    pub asking: Option<crate::dialog::Asking>,
    /// Elemento que la página quiere que se vea, en cuanto esté colocado.
    pub reveal: Option<String>,
    /// Última vez que la persona ha tocado la página.
    pub touched: Option<Instant>,
    pub content_height: f32,
    pub scroll_y: f32,
    pub loading: bool,
    pub error: Option<String>,
    pub layout_dirty: bool,
    /// Hay que volver a pintar la página.
    pub paint_dirty: bool,
    pub restore_scroll: Option<f32>,
    pub mouse: (f32, f32),
    pub jar: PathBuf,
    pub img_tx: mpsc::Sender<android::ImageLoaded>,
}

impl View {
    pub fn new(jar: PathBuf, fonts: FontBook, img_tx: mpsc::Sender<android::ImageLoaded>, size: (u32, u32)) -> Self {
        Self {
            out: Vec::new(),
            size,
            top: 0.0,
            low: 0.0,
            covered: false,
            away: false,
            fonts,
            faces: Vec::new(),
            asked_faces: Vec::new(),
            face_line: mpsc::channel(),
            current_url: String::new(),
            page_bg: None,
            page_id: 0,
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
            pick: None,
            bits: Vec::new(),
            spots: Vec::new(),
            pressed: (None, (0.0, 0.0), 0),
            new_images: Vec::new(),
            asking: None,
            reveal: None,
            touched: None,
            content_height: 0.0,
            scroll_y: 0.0,
            loading: false,
            error: None,
            layout_dirty: true,
            paint_dirty: true,
            restore_scroll: None,
            mouse: (-100.0, -100.0),
            jar,
            img_tx,
        }
    }

    /// Se va a cargar otra página: nada de la anterior vale. Da su número y la
    /// medida con la que hay que pedirla.
    pub fn start(&mut self, url: &str) -> (u64, (f32, f32)) {
        self.current_url = url.to_owned();
        // Ninguna otra pestaña puede tener el mismo número.
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        self.page_id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.loading = true;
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
        self.told_size = self.size;
        self.fields.blur();
        self.open = None;
        self.waiting = None;
        self.told = None;
        self.told_boxes.clear();
        self.told_scroll = 0.0;
        self.new_images.clear();
        self.reveal = None;
        self.touched = None;
        self.pick = None;
        self.asking = None;
        self.spots.clear();
        self.held = None;
        self.sent = 0;
        (self.page_id, page_room(self.size, self.top))
    }
    /// La página pedida ha llegado.
    pub fn arrive(&mut self, page: &web::Page, url: &str, open: Option<web::OpenPage>) {
        self.loading = false;
        self.open = open;
        self.current_url = url.to_owned();
        self.apply_page(page, url);
        if !self.away && self.scroll_y == 0.0 { self.fields.autofocus() }
    }

    /// Se aprieta el botón, o el dedo, en un sitio de la página.
    pub fn press(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        self.fields.pressed = None;
        if self.asking.is_some() { return }
        if self.fields.popup.is_some() { return }
        self.pick_from(x, y);
        match self.live_field(x, y).cloned() {
            Some(r) => if let Some(view) = &self.view { self.fields.press(&r, x, y, &view.tree, &self.fonts); }
            None => { self.fields.blur(); }
        }
        // La página sabe que se pulsa cuando se pulsa, no al soltar.
        self.held = self.hit(x, y).and_then(|n| self.handle_of(n)).filter(|_| self.open.is_some());
        if let Some(target) = self.held.clone() {
            self.touched = Some(Instant::now());
            (self.told_mouse, self.held_at) = ((x, y), (x, y));
            self.whisper(web::live::Act::Down { target, at: (x, y - self.top) });
        }
        self.tell_focus();
        self.paint_dirty = true;
    }
    /// Se mueve con el botón apretado: elige texto.
    pub fn drag(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        self.pick_to(x, y);
        if let Some(view) = &self.view { self.paint_dirty |= self.fields.drag(&self.seen, x, y, &view.tree, &self.fonts) }
    }
    /// Empieza a elegir texto, salvo en un campo o donde la página no deja.
    fn pick_from(&mut self, x: f32, y: f32) {
        let again = self.pressed.0.is_some_and(|t| t.elapsed() < Duration::from_millis(450)) && (x - self.pressed.1.0).hypot(y - self.pressed.1.1) < 5.0;
        self.pressed = (Some(Instant::now()), (x, y), if again { self.pressed.2 % 3 + 1 } else { 1 });
        self.pick = None;
        let Some(view) = self.view.as_ref().filter(|_| self.fields_page == self.page_id && !self.layout_dirty) else { return };
        if self.live_field(x, y).is_some() || self.hit(x, y).is_some_and(|n| view.tree.elems[n].style.layout.no_pick) { return }
        self.bits = crate::pick::index(&view.tree.elems, &self.frags, self.root);
        self.pick = crate::pick::Pick::start(&self.spots, &self.bits, &self.frags, &self.fonts, (x, y), self.pressed.2);
    }
    fn pick_to(&mut self, x: f32, y: f32) {
        let Some(p) = self.pick.as_mut().filter(|p| p.dragging) else { return };
        if p.is_empty() && (x - self.pressed.1.0).hypot(y - self.pressed.1.1) < 3.0 { return }
        self.paint_dirty |= p.follow(&self.spots, &self.bits, &self.frags, &self.fonts, (x, y));
        // Al llegar al borde, la página sigue.
        let (top, low) = (self.top + 12.0, self.size.1 as f32 - 12.0);
        if y < top { self.scroll_by((y - top).max(-60.0)) } else if y > low { self.scroll_by((y - low).min(60.0)) }
    }
    pub fn unpick(&mut self) { if self.pick.take().is_some() { self.paint_dirty = true } }
    /// Lo que hay elegido en la página.
    pub fn picked(&self) -> Option<String> {
        let (view, p) = (self.view.as_ref()?, self.pick.as_ref().filter(|p| !p.is_empty())?);
        Some(p.text(&view.tree.elems, &self.bits, &self.frags)).filter(|t| !t.is_empty())
    }
    pub fn over_text(&self, x: f32, y: f32) -> bool {
        self.spots.iter().any(|s| x >= s.area.0 && x <= s.area.2 && y >= s.area.1 && y <= s.area.3)
    }
    fn pick_key(&mut self, key: Key, ctrl: bool, alt: bool, clip: &mut dyn FnMut(Option<String>) -> Option<String>) -> bool {
        match key {
            Key::Char(c) if ctrl && !alt && c.eq_ignore_ascii_case(&'c') => { let Some(t) = self.picked() else { return false }; clip(Some(t)); true }
            Key::Char(c) if ctrl && !alt && c.eq_ignore_ascii_case(&'a') => {
                let Some(view) = &self.view else { return false };
                self.bits = crate::pick::index(&view.tree.elems, &self.frags, self.root);
                self.pick = crate::pick::Pick::all(&self.bits);
                self.paint_dirty = true;
                true
            }
            _ => false,
        }
    }
    /// Se suelta donde ya no vale un clic.
    pub fn let_go(&mut self, x: f32, y: f32) {
        if let Some(f) = &mut self.fields.focus { f.edit.dragging = false }
        if let Some(p) = &mut self.pick { p.dragging = false }
        if let Some(target) = self.held.take() { self.whisper(web::live::Act::Up { target, at: (x, y - self.top) }) }
    }

    pub fn max_scroll(&self) -> f32 {
        (self.content_height - self.size.1 as f32).max(0.0)
    }

    pub fn scroll_by(&mut self, delta: f32) {
        let next = (self.scroll_y + delta).clamp(0.0, self.max_scroll());
        if (next - self.scroll_y).abs() > 0.01 {
            self.scroll_y = next;
            self.paint_dirty = true;
        }
    }

    /// Sube la página si el campo donde se escribe ha quedado fuera, como cuando
    /// sale el teclado de un teléfono. Con lo último pintado.
    pub fn reveal_focus(&mut self) {
        let Some(c) = self.fields.focus.as_ref().map(|f| f.control) else { return };
        let Some(a) = self.seen.iter().find(|r| r.control == c).map(|r| r.area) else { return };
        let (up, low) = (self.top + 8.0, self.size.1 as f32 - 16.0);
        // Uno más alto que el hueco se enseña desde arriba.
        let by = if a.3 > low { (a.3 - low).min(a.1 - up) } else if a.1 < up { a.1 - up } else { 0.0 };
        if by.abs() > 1.0 { self.scroll_by(by) }
    }

    /// Control bajo el ratón; mientras carga otra página ya no valen.
    pub fn live_field(&self, x: f32, y: f32) -> Option<&FieldRect> {
        if self.fields_page != self.page_id { return None }
        let top = self.hit(x, y)?;
        let owner = self.view.as_ref()?.tree.elems.get(top)?.control;
        field_at(&self.seen, x, y).filter(|r| r.control < self.fields.controls.len() && owner == Some(r.control))
    }

    /// Para el registro de inicio de sesión: qué hay donde se ha pulsado, de
    /// arriba abajo. Etiquetas y estilo, nunca lo que dicen.
    fn note_click(&self, x: f32, y: f32) {
        let Some(v) = &self.view else { return };
        let ready = self.fields_page == self.page_id;
        web::live::diary("clic", &format!("página lista: {ready}, abierta: {}, esperando: {}", self.open.is_some(), self.waiting.is_some()));
        for (r, n) in self.hits.iter().rev().filter(|(r, _)| x >= r.0 && x <= r.2 && y >= r.1 && y <= r.3).take(9) {
            let e = &v.tree.elems[*n];
            let g = &e.style.layout;
            let field = e.control.map(|c| { let c = &self.fields.controls[c]; format!(" campo {} apagado {} solo-lectura {}", c.kind, c.disabled, c.readonly) }).unwrap_or_default();
            web::live::diary("clic", &format!("  {} n{} mide {:.0} por {:.0} pos {} z {} opacidad {} encima {}{field}", e.tag, e.handle.len(), r.2 - r.0, r.3 - r.1, g.position, g.z_index, g.opacity, g.top));
        }
    }

    /// Elemento que se ve en ese sitio.
    pub fn hit(&self, x: f32, y: f32) -> Option<usize> {
        if self.fields_page != self.page_id { return None }
        self.hits.iter().rev().find(|(r, _)| x >= r.0 && x <= r.2 && y >= r.1 && y <= r.3).map(|h| h.1)
    }

    pub fn handle_of(&self, n: usize) -> Option<String> {
        self.view.as_ref()?.tree.elems.get(n).map(|e| e.handle.clone()).filter(|h| !h.is_empty())
    }

    pub fn click(&mut self, x: f32, y: f32, pressed: Option<usize>) {
        if let Some(a) = &mut self.asking {
            if a.click(&self.fonts, (self.size.0 as f32, self.size.1 as f32), self.top, x, y) { self.asking = None; self.paint_dirty = true }
            return;
        }
        // Arrastrar para elegir texto no es pulsar lo que haya debajo.
        let from = self.pressed.1;
        if self.pick.as_ref().is_some_and(|p| p.dragging && !p.is_empty()) && (x - from.0).hypot(y - from.1) > 5.0 { return }
        if web::live::watching() { self.note_click(x, y) }
        let Some(n) = self.hit(x, y) else { return };
        let Some(link) = self.view.as_ref().map(|v| v.tree.elems[n].link.clone()) else { return };
        let field = self.live_field(x, y).filter(|r| pressed == Some(r.control)).map(|r| (r.control, r.elem.map(|_| r.area)));
        let after = match field {
            Some((i, area)) => After::Press(i, area.or_else(|| self.seen.iter().find(|r| r.control == i && r.elem.is_some()).map(|r| r.area))),
            None if !link.is_empty() => After::Follow(link),
            None => After::Nothing,
        };
        let Some(target) = self.handle_of(n).filter(|_| self.open.is_some()) else { return self.finish(after) };
        let mut form = None;
        if let After::Press(i, _) = &after {
            let c = self.fields.controls[*i].clone();
            if c.disabled { return }
            // Una lista la abre la ventana; casillas y opciones las cambia la página.
            if c.tag == "select" { self.finish(after.clone()) }
            if c.submits() { form = c.form.and_then(|f| self.fields.form_handle(f)) }
        }
        let after = match after {
            After::Press(i, _) if !self.fields.controls[i].submits() && self.fields.controls[i].kind != "reset" => After::Nothing,
            After::Press(i, area) if form.is_some() => {
                let base = self.current_url.clone();
                let c = &self.fields.controls[i];
                match self.fields.submit(c.form, Some(i), &base) { Outcome::Send(r) => After::Send(form.clone(), Some(c.handle.clone()), r), _ => After::Press(i, area) }
            }
            a => a,
        };
        // Un clic empieza y acaba en el mismo sitio, aunque la página haya cambiado
        // el elemento mientras tanto.
        let far = (x - self.held_at.0).hypot(y - self.held_at.1) > 5.0;
        let held = match self.held.take() { Some(h) if h != target && far => { self.held = Some(h); return } h => h.is_some() };
        self.tell(web::live::Act::Click { target, at: (x, y - self.top), form, held }, after);
    }

    /// Cuenta un suceso a la página y deja pendiente lo de después.
    pub fn tell(&mut self, act: web::live::Act, after: After) {
        if !matches!(act, web::live::Act::Resize(_)) { self.touched = Some(Instant::now()) }
        match self.open.as_mut().and_then(|o| o.send(act)) {
            Some(n) => {
                self.sent = n;
                if !matches!(after, After::Nothing) { self.waiting = Some((n, Instant::now(), after)) }
            }
            None => self.finish(after),
        }
    }

    pub fn finish(&mut self, after: After) {
        match after {
            After::Nothing => {}
            After::Follow(link) => {
                if let Some(id) = self.inside(&link) {
                    if let Some(y) = self.view.as_ref().and_then(|v| layout::top_of(&v.tree, &self.frags, self.root, &id)) {
                        self.scroll_y = y.clamp(0.0, self.max_scroll());
                        self.paint_dirty = true;
                    }
                } else if !link.starts_with("javascript:") {
                    self.follow(&link);
                }
            }
            After::Press(i, area) => {
                let base = self.current_url.clone();
                let done = self.fields.activate(i, area, &base);
                self.settle(done);
            }
            After::Send(form, button, was) => {
                // La página ha podido rellenar algo mientras tanto: vale lo de ahora.
                let base = self.current_url.clone();
                let out = match form {
                    Some(h) => self.fields.form_at(&h).map_or(Outcome::Done, |f| self.fields.submit(Some(f), button.and_then(|b| self.fields.control_at(&b)), &base)),
                    None => Outcome::Send(was),
                };
                self.settle(out)
            }
        }
    }

    /// Sitio de esta misma página al que lleva un enlace con `#`.
    pub fn inside(&self, link: &str) -> Option<String> {
        let (page, id) = link.split_once('#')?;
        let here = self.current_url.split('#').next().unwrap_or("");
        (page.is_empty() || page == here).then(|| String::from_utf8_lossy(&android::percent_decode(id)).into_owned())
    }

    /// Cuando la medida se queda quieta, la página aplica sus reglas de ancho.
    pub fn tell_size(&mut self) {
        let now = self.size;
        if self.size_since.1 != now {
            self.size_since = (Instant::now(), now);
            self.layout_dirty = true;
        }
        if now != self.told_size && self.size_since.0.elapsed() >= Duration::from_millis(80) && self.open.is_some() {
            self.told_size = now;
            self.tell(web::live::Act::Resize(page_room(now, self.top)), After::Nothing);
        }
    }

    /// Lo que la página conviene que sepa, sin esperar respuesta.
    pub fn whisper(&mut self, act: web::live::Act) {
        if let Some(o) = self.open.as_mut() { let _ = o.send(act); }
    }

    pub fn tell_rest(&mut self) {
        if self.open.is_none() || self.loading { return }
        if (self.scroll_y - self.told_scroll).abs() > 0.5 {
            self.told_scroll = self.scroll_y;
            self.whisper(web::live::Act::Scroll(self.scroll_y));
        }
        if self.mouse != self.told_mouse && !self.covered {
            self.told_mouse = self.mouse;
            let (x, y) = self.mouse;
            if let Some(target) = self.hit(x, y).and_then(|n| self.handle_of(n)) { self.whisper(web::live::Act::Hover { target, at: (x, y - self.top), down: self.held.is_some() }) }
        }
        if !self.new_images.is_empty() {
            let list = std::mem::take(&mut self.new_images);
            self.whisper(web::live::Act::Images(list));
        }
    }

    /// Con la página recién colocada, le dice dónde está cada cosa.
    pub fn tell_boxes(&mut self) {
        let Some(view) = self.view.as_ref().filter(|_| self.fields_page == self.page_id) else { return };
        if self.open.is_none() && self.reveal.is_none() { return }
        let list = layout::boxes(&view.tree, &self.frags, self.root);
        if let Some(y) = self.reveal.take().and_then(|h| list.iter().find(|b| b.0 == h).map(|b| b.1[1])) { self.restore_scroll = Some(y.max(0.0)) }
        if self.open.is_some() && list != self.told_boxes {
            self.told_boxes = list;
            let moved = view.tree.elems.iter().filter(|e| e.scroll > 0.0 && !e.handle.is_empty()).map(|e| (e.handle.clone(), e.scroll)).collect();
            self.whisper(web::live::Act::Layout(moved));
        }
    }

    /// Cumple lo que pide la página, si le toca pedirlo.
    pub fn grant(&mut self, wish: web::live::Wish) {
        use web::live::Wish;
        match wish {
            Wish::ScrollTo(y) => { self.restore_scroll = Some(y.max(0.0)); self.paint_dirty = true }
            Wish::Reveal(h) => { self.reveal = Some(h); self.layout_dirty = true }
            Wish::Focus(h) if !self.away => {
                let at = h.and_then(|h| self.fields.controls.iter().position(|c| c.handle == h));
                match at { Some(i) => self.fields.focus_on(i), None => { self.fields.blur(); } }
                self.told = self.fields.focus.as_ref().map(|f| f.control);
                self.paint_dirty = true;
            }
            // Solo se copia por algo que ha hecho la persona, no porque la página quiera.
            Wish::Copy(s) if self.touched.is_some_and(|t| t.elapsed() < Duration::from_secs(5)) => self.out.push(Out::Copy(s)),
            Wish::Window(w) => self.out.push(Out::Window(w)),
            Wish::Ask(q) => { self.asking = Some(crate::dialog::Asking::new(q)); self.paint_dirty = true }
            Wish::Back(n) => self.out.push(Out::Back(n)),
            Wish::Moved(url, step) => self.out.push(Out::Moved(url, step)),
            Wish::Focus(_) | Wish::Copy(_) => {}
        }
    }

    /// Lo que ha cambiado en la página desde la última vez.
    pub fn handle_open(&mut self) {
        self.take_faces();
        self.tell_size();
        self.tell_rest();
        if let Some(wishes) = self.open.as_mut().and_then(|o| o.early.take()) {
            for w in wishes { self.grant(w) }
        }
        while let Some(u) = self.open.as_ref().and_then(|o| o.updates.try_recv().ok()) {
            let ready = u.seq >= self.sent;
            if let Some(page) = &u.page { self.refresh(page, ready) }
            let here = self.page_id;
            for w in u.wishes { self.grant(w) }
            if self.page_id != here { return }
            if let Some(url) = u.effects.navigation {
                self.waiting = None;
                let url = web::resolve_url(&self.current_url, &url);
                if self.inside(&url).is_none() || !url.contains('#') { self.follow(&url); return }
            }
            if let Some(h) = u.effects.submit {
                let base = self.current_url.clone();
                if let Some(f) = self.fields.form_at(&h) {
                    self.waiting = None;
                    let by = u.effects.submitter.and_then(|b| self.fields.control_at(&b));
                    let out = self.fields.submit(Some(f), by, &base);
                    self.settle(out);
                    return;
                }
            }
            if let (Some(ok), Some((n, _, after))) = (u.allowed, self.waiting.clone()) {
                if u.seq >= n {
                    self.waiting = None;
                    if ok { self.finish(after) }
                }
            }
            if u.page.is_some() { self.out.push(Out::Title) }
        }
        // Una página que no contesta no puede dejar muerto un enlace.
        if let Some((_, since, after)) = self.waiting.clone() {
            // Un envío espera más: sin lo que está preparando la página no vale.
            let most = if matches!(after, After::Send(..)) { 20 } else { 3 };
            if since.elapsed() > Duration::from_secs(most) {
                self.waiting = None;
                self.finish(after);
            }
        }
    }

    /// Cambia la página abierta por su versión nueva sin perder el sitio.
    pub fn refresh(&mut self, page: &web::Page, ready: bool) {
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
    pub fn follow(&mut self, href: &str) {
        let ask = android::Ask { url: href.to_owned(), from: self.current_url.clone(), ..Default::default() };
        self.out.push(Out::Go(ask));
    }

    pub fn settle(&mut self, outcome: Outcome) {
        self.paint_dirty = true;
        if let Outcome::Send(r) = outcome {
            let ask = android::Ask { url: r.url, body: r.body, from: self.current_url.clone(), ..Default::default() };
            self.out.push(Out::Go(ask));
        }
    }

    /// Tecla para el campo donde se está escribiendo. `false`: no era suya.
    pub fn field_key(&mut self, key: Key, ctrl: bool, alt: bool, shift: bool, clip: &mut dyn FnMut(Option<String>) -> Option<String>) -> bool {
        if self.covered || self.fields_page != self.page_id { return false }
        if let Some(a) = &mut self.asking {
            if a.key(key, ctrl, shift, clip) { self.asking = None }
            self.paint_dirty = true;
            return true;
        }
        let Some(view) = &self.view else { return false };
        let base = self.current_url.clone();
        let before = self.fields.focus.as_ref().map(|f| (f.control, f.edit.text.clone()));
        let out = self.fields.key(key, ctrl, alt, shift, &view.tree, &self.fonts, &self.seen, &base, clip);
        if out == Outcome::Ignored { return self.pick_key(key, ctrl, alt, clip) }
        let at = before.as_ref().map(|b| b.0);
        let target = at.and_then(|i| self.fields.controls.get(i)).map(|c| c.handle.clone()).filter(|h| !h.is_empty() && self.open.is_some());
        match (out, target, before) {
            // Intro: la página decide antes si se envía.
            (Outcome::Send(r), Some(target), Some((i, _))) => {
                let c = &self.fields.controls[i];
                let form = c.form.and_then(|f| self.fields.form_handle(f));
                let button = c.form.and_then(|f| web::forms::default_button(&self.fields.controls, f)).map(|b| self.fields.controls[b].handle.clone());
                let act = if c.writable() { web::live::Act::Enter { target, button: button.clone(), form: form.clone() } } else { web::live::Act::Click { target, at: (0.0, 0.0), form: form.clone(), held: false } };
                let button = if c.writable() { button } else { Some(c.handle.clone()) };
                self.tell(act, After::Send(form, button, r));
            }
            (Outcome::Done, Some(target), Some((i, old))) => {
                let c = &self.fields.controls[i];
                if c.writable() {
                    if c.value != old { let act = web::live::Act::Type { target, key: key_name(key, shift), value: c.value.clone() }; self.tell(act, After::Nothing) }
                    else if key == Key::Return { self.tell(web::live::Act::Enter { target, button: None, form: None }, After::Nothing) }
                } else if matches!(key, Key::Space | Key::Return) && !c.submits() && c.tag != "select" {
                    // La casilla la cambia la página; aquí ya se ve cambiada.
                    self.tell(web::live::Act::Click { target, at: (0.0, 0.0), form: None, held: false }, After::Nothing);
                } else if c.tag == "select" { self.chosen(i) }
            }
            (out, _, _) => self.settle(out),
        }
        self.paint_dirty = true;
        self.tell_focus();
        if key == Key::Tab { self.reveal() }
        true
    }

    pub fn chosen(&mut self, i: usize) {
        let c = &self.fields.controls[i];
        if let Some(at) = c.choices.iter().position(|o| o.2) {
            let act = web::live::Act::Choose { target: c.handle.clone(), at };
            self.tell(act, After::Nothing);
        }
    }

    /// Avisa a la página de en qué campo se está.
    pub fn tell_focus(&mut self) {
        let now = self.fields.focus.as_ref().map(|f| f.control);
        if now == self.told || self.open.is_none() { return }
        self.told = now;
        let act = match now.and_then(|i| self.fields.controls.get(i)) { Some(c) => web::live::Act::Focus(c.handle.clone()), None => web::live::Act::Blur };
        self.tell(act, After::Nothing);
    }

    /// Rueda sobre una zona que se desplaza por dentro, si le queda recorrido.
    pub fn scroll_inside(&mut self, x: f32, y: f32, by: f32) -> bool {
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
    pub fn reveal(&mut self) {
        let Some(i) = self.fields.focus.as_ref().map(|f| f.control) else { return };
        let Some(r) = self.seen.iter().find(|r| r.control == i && r.elem.is_some()).map(|r| r.area) else { return };
        let (top, bottom) = (self.top + 10.0, self.size.1 as f32 - 20.0);
        if r.1 < top { self.scroll_by(r.1 - top) } else if r.3 > bottom { self.scroll_by(r.3 - bottom) }
    }

    pub fn apply_page(&mut self, page: &web::Page, url: &str) {
        let tree = Tree::from_visuals(&page.visuals, url);
        // Los lienzos cambian mucho: solo se guarda lo que tienen ahora.
        let live: HashSet<&str> = tree.elems.iter().filter(|e| e.tag == "canvas").map(|e| e.url.as_str()).collect();
        let old: Vec<String> = self.images.keys().filter(|k| web::ecma::canvas::is_picture(k) && !live.contains(k.as_str())).cloned().collect();
        for k in &old { self.images.remove(k); self.pixmap_cache.retain(|name, _| !name.ends_with(k.as_str())) }
        for (k, i) in tree.drawings(|k| self.images.contains_key(k)) { self.images.insert(k, i); }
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
    pub fn ask_faces(&mut self) {
        let Some(view) = self.view.as_ref().filter(|_| !self.faces.is_empty()) else { return };
        for f in layout::faces_used(&view.tree, &self.faces) {
            if self.asked_faces.contains(&f) || self.asked_faces.len() >= 60 { continue }
            self.asked_faces.push(f.clone());
            let (tx, id) = (self.face_line.0.clone(), self.page_id);
            std::thread::spawn(move || { let data = android::fetch_font(&f.url); let _ = tx.send((id, f, data)); });
        }
    }

    pub fn take_faces(&mut self) {
        while let Ok((id, face, data)) = self.face_line.1.try_recv() {
            let Some(data) = data.filter(|_| id == self.page_id) else { continue };
            if self.fonts.add(&face, data) { (self.layout_dirty, self.paint_dirty) = (true, true) }
        }
    }

    pub fn handle_image(&mut self, msg: android::ImageLoaded) {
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

    /// Se olvida de lo que no se puede pintar y se queda en blanco.
    pub fn give_up(&mut self) {
        self.view = None;
        self.frags.clear();
        self.root = 0;
        self.pick = None;
        (self.layout_dirty, self.paint_dirty) = (true, true);
    }

    pub fn render_page(&mut self) -> Canvas {
        if self.fields_page == self.page_id || !self.loading {
            if let Some(view) = &mut self.view { view.tree.sync(&self.fields); }
        }

        let (w, h) = self.size;
        let page_canvas = if self.view.is_some() {
            if self.layout_dirty {
                if let Some(view) = &self.view {
                    let (frags, root, _) = compute_layout(
                        &view.tree,
                        &self.fonts,
                        &self.image_dims,
                        page_room((w, h), self.top),
                    );
                    self.frags = frags;
                    self.root = root;
                    self.spots.clear();
                    if self.pick.is_some() { self.bits = crate::pick::index(&view.tree.elems, &self.frags, self.root) }
                }
                self.tell_boxes();
                self.layout_dirty = false;
            }
            if let Some(view) = &mut self.view { view.tree.marked = self.pick.as_ref().map(|p| p.marked(&self.bits, &self.frags)).unwrap_or_default() }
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
                    self.top,
                );
                self.content_height = rendered
                    .content_height
                    .max(view_height(&self.frags, self.root) + self.top)
                    + self.low;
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
                        self.top,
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
                self.spots = rendered.spots;
                self.fields.paint_popup(&mut rendered.canvas, &self.fonts, (w, h), self.mouse);
                if let Some(a) = &self.asking { a.paint(&mut rendered.canvas, &self.fonts, (w as f32, h as f32), self.top, web::ecma::net::origin(&self.current_url).as_deref().unwrap_or("Esta página")) }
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
                let mut y = self.top + 20.0;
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
}

/// Sitio que le queda a la página bajo la barra.
pub fn page_room((w, h): (u32, u32), top: f32) -> (f32, f32) {
    (w as f32, (h as f32 - top).max(50.0))
}

/// Nombre de una tecla como lo espera una página.
pub fn key_name(key: Key, shift: bool) -> String {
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

pub fn view_height(frags: &[Fragment], root: usize) -> f32 {
    frags.get(root).map(|f| f.h).unwrap_or(0.0)
}

pub trait StatusFont {
    fn key_for_status() -> fonts::FontKey;
}

impl StatusFont for FontBook {
    fn key_for_status() -> fonts::FontKey {
        fonts::FontKey::new(18.0, false, false, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// La vista sola, como la usa quien no es el navegador: sin barra ni pestañas.
    #[test]
    fn a_view_works_without_a_browser_around() {
        let (img_tx, _img) = mpsc::channel();
        let mut v = View::new(PathBuf::new(), FontBook::new(), img_tx, (400, 300));
        let url = "https://e.org/dir/";
        let (id, room) = v.start(url);
        assert!(id != 0 && room == (400.0, 300.0));
        let html = "<!doctype html><body style='margin:0'><button id=b style='width:100px;height:40px'>toca</button><input id=i style='display:block;width:100px;height:30px'><a id=l href='/otra' style='display:block;height:30px'>ve</a><p id=o>-</p><div style='height:900px'></div><script>var o=document.getElementById('o');document.getElementById('b').onclick=function(e){o.textContent='toque '+e.clientX+' '+e.clientY;navigator.clipboard.writeText('copiado')};document.getElementById('i').oninput=function(){o.textContent='escrito '+this.value}</script>";
        let (page, open) = web::open_live(html.into(), url.into(), room, Default::default()).unwrap();
        v.arrive(&page, url, open);
        v.render_page();
        let until = |v: &mut View, what: &str| {
            let start = Instant::now();
            while !v.view.as_ref().unwrap().tree.elems.iter().any(|e| e.children.iter().any(|c| matches!(c, layout::Child::Text(t) if t.contains(what)))) {
                assert!(start.elapsed() < Duration::from_secs(10), "no llega: {what}");
                v.handle_open();
                if v.layout_dirty || v.paint_dirty { v.render_page(); }
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let tap = |v: &mut View, x: f32, y: f32| { v.press(x, y); let p = v.fields.pressed.take(); v.click(x, y, p); v.let_go(x, y) };
        tap(&mut v, 20.0, 10.0);
        until(&mut v, "toque 20 10");
        assert!(v.out.iter().any(|o| matches!(o, Out::Copy(s) if s == "copiado")));
        tap(&mut v, 20.0, 50.0);
        for c in "hola".chars() { assert!(v.field_key(Key::Char(c), false, false, false, &mut |_| None)) }
        until(&mut v, "escrito hola");
        v.scroll_by(200.0);
        assert_eq!(v.scroll_y, 200.0);
        v.scroll_by(-500.0);
        v.render_page();
        v.out.clear();
        tap(&mut v, 10.0, 85.0);
        let start = Instant::now();
        while !v.out.iter().any(|o| matches!(o, Out::Go(a) if a.url == "https://e.org/otra")) { v.handle_open(); assert!(start.elapsed() < Duration::from_secs(5)); std::thread::sleep(Duration::from_millis(5)) }
        // Con algo encima, la página no se entera de las teclas.
        v.covered = true;
        assert!(!v.field_key(Key::Char('x'), false, false, false, &mut |_| None));
    }
}
