//! Box properties shared by the VM and desktop. Keep relative dimensions
//! separate until the host measures the containing block.
use super::{
    css_grid::{self, Line, Tracks},
    css_values::{color, length, split},
    Align, Display, Element, Float, Style,
};
/// La dirección de `url(…)` que empieza en `at`, sin comillas ni escapes, y
/// dónde acaba. Entre comillas puede llevar paréntesis.
pub(crate) fn css_url(s: &str, at: usize) -> Option<(String, usize)> {
    let rest = s.get(at + 4..)?;
    let skip = rest.len() - rest.trim_start().len();
    let quote = rest[skip..].chars().next().filter(|c| matches!(c, '"' | '\''));
    let from = skip + quote.map_or(0, char::len_utf8);
    let (mut out, mut end) = (String::new(), None);
    let mut it = rest[from..].char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if quote.map_or(c == ')', |q| c == q) { end = Some(from + i + c.len_utf8()); break }
        if c != '\\' { out.push(c); continue }
        let mut hex = String::new();
        while hex.len() < 6 { match it.next_if(|x| x.1.is_ascii_hexdigit()) { Some(h) => hex.push(h.1), None => break } }
        if hex.is_empty() { out.extend(it.next().map(|x| x.1)) } else { it.next_if(|x| x.1.is_ascii_whitespace()); out.extend(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32)) }
    }
    let end = end?;
    let end = if quote.is_some() { end + rest[end..].find(')')? + 1 } else { end };
    Some((if quote.is_some() { out } else { out.trim_end().to_owned() }, at + 4 + end))
}
static FAMILIES: std::sync::Mutex<Vec<std::sync::Arc<[String]>>> = std::sync::Mutex::new(Vec::new());
/// Número de una lista como `"Google Sans", arial`: así viaja con cada estilo.
pub(crate) fn family(list: &str) -> u16 {
    let names: Vec<String> = split(list, ',').iter().map(|n| family_name(n)).filter(|n| !n.is_empty()).collect();
    let Ok(mut all) = FAMILIES.lock() else { return 0 };
    if let Some(i) = all.iter().position(|f| f[..] == names[..]) { return i as u16 + 1 }
    if names.is_empty() || all.len() >= 60_000 { return 0 }
    all.push(names.into());
    all.len() as u16
}
pub(crate) fn family_name(n: &str) -> String { n.trim().trim_matches(['"', '\'']).split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase() }
pub(crate) fn families(id: u16) -> std::sync::Arc<[String]> { FAMILIES.lock().ok().and_then(|f| f.get((id as usize).wrapping_sub(1)).cloned()).unwrap_or_else(|| Vec::new().into()) }

/// Lo que `calc(50% - 16px)` suma en puntos a cada medida en tanto por ciento.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Offsets { pub width: f32, pub height: f32, pub max: f32, pub min: f32, pub basis: f32, pub inset: [f32; 4], pub margin: [f32; 4], pub pad: [f32; 4] }

#[derive(Clone, Debug)]
pub(crate) struct Geometry {
    pub off: Offsets,
    pub width_pct: Option<f32>,
    pub height_pct: Option<f32>,
    pub min_width: f32,
    /// `min-width` escrito, aunque sea 0: deja encoger del todo.
    pub min_set: bool,
    /// `width` y `min-width` según el contenido: 0 no, 1 lo menos, 2 lo más, 3 lo que quepa.
    pub by: [u8; 2],
    pub min_height: f32,
    pub nowrap: bool,
    pub max_width: Option<f32>,
    pub max_pct: Option<f32>,
    /// Esquinas desde arriba a la izquierda: ancho y alto de cada curva.
    pub corners: [(super::css_paint::Mix, super::css_paint::Mix); 4],
    pub bg: super::css_paint::Backdrop,
    pub mask: super::css_paint::Backdrop,
    pub line: Option<f32>,
    /// `line-height` sin unidad: se hereda la proporción, no los puntos.
    pub line_part: Option<f32>,
    pub border_box: bool,
    pub auto_margin: [bool; 4],
    pub column: bool,
    pub gap: f32,
    pub justify: u8,
    pub items: u8,
    pub valign: u8,
    pub fill: Option<u32>,
    pub italic: bool,
    pub pre: bool,
    /// Además de respetar lo escrito: 1, corta las líneas largas (`pre-wrap`);
    /// 2, junta los espacios y solo respeta los saltos (`pre-line`).
    pub pre_kind: u8,
    /// Lo que no cabe acaba en puntos suspensivos.
    pub dots: bool,
    /// 0 static, 1 relative, 2 absolute, 3 fixed, 4 sticky.
    pub position: u8,
    /// top, right, bottom, left en px de dispositivo (None = auto).
    pub inset: [Option<f32>; 4],
    pub inset_pct: [Option<f32>; 4],
    pub opacity: f32,
    pub hidden: bool,
    /// En la capa de encima: `showModal` o un `popover` abierto.
    pub top: bool,
    pub overflow_hidden: bool,
    /// Lo que no cabe se ve desplazando la caja por dentro.
    pub scrolls: bool,
    /// Los clics la atraviesan (se hereda).
    pub untouchable: bool,
    /// Pide el cursor de mano (se hereda).
    pub pointer: bool,
    pub max_height: Option<f32>,
    pub flex_grow: f32,
    pub flex_shrink: f32,
    pub align_self: u8,
    pub order: i32,
    pub z_index: i32,
    /// Tiene número propio: sus capas de dentro no se mezclan con las de fuera.
    pub z_set: bool,
    /// Hijo de una caja flexible o de una rejilla: su `z-index` vale aunque no
    /// tenga posición.
    pub lifted: bool,
    /// dx, dy, blur, color de la primera sombra.
    pub shadow: Option<(f32, f32, f32, u32)>,
    /// Todas las sombras de fuera: dx, dy, borroso, lo que crece y color.
    pub shadows: Vec<(f32, f32, f32, f32, u32)>,
    /// Las que van por dentro del borde (`inset`).
    pub insets: Vec<(f32, f32, f32, f32, u32)>,
    /// Letras que caben en un campo si nadie dice su ancho.
    pub letters: f32,
    /// translate en px y en % del propio tamaño.
    pub translate: (f32, f32),
    pub translate_pct: (f32, f32),
    /// rotate en grados y origen como fracción del propio tamaño.
    pub rotate: f32,
    pub scale: (f32, f32),
    pub origin: (f32, f32),
    /// Lo que el origen lleva en píxeles.
    pub origin_px: (f32, f32),
    /// `appearance: none`: sin los adornos de un control.
    pub bare: bool,
    /// `width: fit-content` de serie: lo que mida su contenido.
    pub shrinks: bool,
    /// Nombre de su animación y si deja puesto el final.
    pub motion: (Option<String>, bool),
    /// `user-select: none`: su texto no se elige con el ratón.
    pub no_pick: bool,
    /// Recortada del todo (`clip: rect(0 0 0 0)`): está, pero no se ve.
    pub clipped: [bool; 2],
    pub wrap: bool,
    pub min_pct: Option<f32>,
    /// text-transform heredado: 0 none, 1 uppercase, 2 lowercase, 3 capitalize.
    pub text_transform: u8,
    /// Letra de ancho fijo; se hereda.
    pub mono: bool,
    /// Lista de familias pedida; ver `families`. 0: ninguna.
    pub family: u16,
    /// Grosor pedido con número; 0, el que diga `bold`.
    pub weight: u16,
    /// `letter-spacing`.
    pub letter: f32,
    /// 0 nada, 1 disco, 2 círculo, 3 cuadrado, 4 números, 5 letras, 6 romanos.
    pub list_style: u8,
    pub list_item: bool,
    /// `display: contents`: no tiene caja, sus hijos son de su padre.
    pub contents: bool,
    /// Atributo `align`: también mueve las cajas estrechas de dentro.
    pub moves: bool,
    pub pad_pct: [Option<f32>; 4],
    pub margin_pct: [Option<f32>; 4],
    pub row_gap: f32,
    pub reverse: bool,
    pub basis: Option<f32>,
    pub basis_pct: Option<f32>,
    pub align_content: u8,
    pub justify_items: u8,
    pub justify_self: u8,
    /// clear: 1 izquierda, 2 derecha, 3 ambos.
    pub clear: u8,
    pub break_word: bool,
    pub columns: Tracks,
    pub rows: Tracks,
    pub auto_columns: Tracks,
    pub auto_rows: Tracks,
    pub flow_column: bool,
    pub areas: Vec<Vec<String>>,
    /// Principio y fin en columnas, y principio y fin en filas.
    pub cell: [Line; 4],
    pub span: (usize, usize),
    pub spacing: Option<f32>,
    pub collapse: bool,
    pub ratio: Option<f32>,
    /// object-fit: 0 estirar, 1 contain, 2 cover, 3 none, 4 scale-down.
    pub object_fit: u8,
}
impl Default for Geometry {
    fn default() -> Self {
        Self {
            width_pct: None, height_pct: None, min_width: 0., min_set: false, by: [0; 2], min_height: 0.,
            nowrap: false, max_width: None, max_pct: None, corners: [((0., 0.), (0., 0.)); 4], bg: Default::default(), mask: Default::default(),
            line: None, line_part: None, border_box: false, auto_margin: [false; 4],
            column: false, gap: 0., justify: 0, items: 0, valign: 0,
            fill: None, italic: false, pre: false, position: 0,
            inset: [None; 4], inset_pct: [None; 4], opacity: 1.,
            hidden: false, top: false, lifted: false, overflow_hidden: false, scrolls: false, untouchable: false, pointer: false, max_height: None,
            flex_grow: 0., flex_shrink: 1., align_self: 0, order: 0,
            z_index: 0, z_set: false, shadow: None, translate: (0., 0.),
            translate_pct: (0., 0.), weight: 0, letter: 0., rotate: 0., scale: (1., 1.), shadows: Vec::new(), insets: Vec::new(), letters: 20., origin: (0.5, 0.5), origin_px: (0., 0.), bare: false, shrinks: false, motion: (None, false), no_pick: false, clipped: [false; 2], wrap: false, min_pct: None, 
            text_transform: 0,
            family: 0, mono: false, list_style: 1, list_item: false, contents: false, moves: false,
            pre_kind: 0, dots: false, off: Offsets::default(), pad_pct: [None; 4], margin_pct: [None; 4], row_gap: 0., reverse: false,
            basis: None, basis_pct: None, align_content: 0, justify_items: 0, justify_self: 0,
            clear: 0, break_word: false, columns: Tracks::default(), rows: Tracks::default(),
            auto_columns: Tracks::default(), auto_rows: Tracks::default(), flow_column: false,
            areas: Vec::new(), cell: Default::default(), span: (1, 1), spacing: None, collapse: false,
            ratio: None,
            object_fit: 0,
        }
    }
}
fn quad<T: Copy>(v: &[T]) -> Option<[T; 4]> {
    match v {
        [a] => Some([*a; 4]),
        [a, b] => Some([*a, *b, *a, *b]),
        [a, b, c] => Some([*a, *b, *c, *b]),
        [a, b, c, d] => Some([*a, *b, *c, *d]),
        _ => None,
    }
}
fn placement(v: &str) -> u8 {
    match v {
        "center" | "middle" => 1,
        "right" | "end" | "flex-end" | "self-end" | "bottom" => 2,
        "left" | "start" | "flex-start" | "self-start" | "top" | "baseline" => 6,
        "space-between" => 3,
        "space-evenly" => 4,
        "space-around" => 5,
        "stretch" => 7,
        _ => 0,
    }
}
fn pct(v: &str) -> Option<f32> {
    v.strip_suffix('%')?
        .parse::<f32>()
        .ok()
        .filter(|n| n.is_finite() && *n >= 0.)
}
fn vertical(v: &str) -> u8 {
    match v {
        "middle" | "center" => 1,
        "bottom" | "text-bottom" => 2,
        "top" | "text-top" => 6,
        "super" => 7,
        "sub" => 8,
        _ => 0,
    }
}
/// inset/translate percentages may be negative (centering overlays).
fn pct_signed(v: &str) -> Option<f32> {
    v.strip_suffix('%')?
        .parse::<f32>()
        .ok()
        .filter(|n| n.is_finite())
}
impl Style {
    pub(super) fn initial_box(&mut self, el: &Element, d: f32) {
        let t = el.tag.as_str();
        let g = &mut self.layout;
        if el.attr("hidden").is_some() || (t == "dialog" && el.attr("open").is_none()) {
            self.display = Display::None;
            self.display_none = true;
        }
        if el.attr("popover").is_some() && t != "dialog" {
            if el.attr(super::MODAL).is_none() { (self.display, self.display_none) = (Display::None, true) }
            else {
                g.position = 3;
                g.inset = [Some(0.); 4];
                g.auto_margin = [true; 4];
                g.shrinks = true;
                self.padding = [self.size * 0.25; 4];
                (self.border_styles, self.border_widths) = ([1; 4], [3. * d; 4]);
                (self.background, self.color) = (Some(0xffff_ffff), 0xff00_0000);
                (g.overflow_hidden, g.scrolls) = (true, true);
                if self.display == Display::Inline { self.display = Display::Block }
            }
        }
        match t {
            "dialog" => {
                // Suelto, sin empujar a nadie; con `showModal`, en medio de la ventana.
                let above = el.attr(super::MODAL).and_then(|n| n.parse::<i32>().ok());
                g.position = if above.is_some() { 3 } else { 2 };
                (g.inset[1], g.inset[3]) = (Some(0.), Some(0.));
                g.auto_margin = [above.is_some(), true, above.is_some(), true];
                g.shrinks = true;
                self.padding = [self.size; 4];
                (self.border_styles, self.border_widths) = ([1; 4], [3. * d; 4]);
                (self.background, self.color) = (Some(0xffff_ffff), 0xff00_0000);
                if let Some(n) = above {
                    (g.inset[0], g.inset[2]) = (Some(0.), Some(0.));
                    (g.z_index, g.z_set) = (i32::MAX - 1000 + n, true);
                    g.max_height = Some((self.viewport.1 * d - 38. * d).max(0.));
                    (g.overflow_hidden, g.scrolls) = (true, true);
                }
            }
            "center" => (self.align, g.moves) = (Align::Center, true),
            "body" => self.margin = [8. * d; 4],
            "p" | "ul" | "ol" | "pre" | "blockquote" => {
                self.margin = [self.size, 0., self.size, 0.];
                if matches!(t, "ol" | "ul" | "blockquote") {
                    self.padding[3] = 40. * d
                }
                g.pre |= t == "pre";
                g.mono |= t == "pre";
                if t == "ul" { g.list_style = 1 }
                if t == "ol" { g.list_style = 4 }
                if t == "blockquote" { (self.margin, self.padding[3]) = ([self.size, 40. * d, self.size, 40. * d], 0.) }
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.margin = [self.size * 0.67, 0., self.size * 0.67, 0.]
            }
            "dl" => self.margin = [self.size, 0., self.size, 0.],
            "dd" => self.margin[3] = 40. * d,
            "figure" => self.margin = [self.size, 40. * d, self.size, 40. * d],
            "fieldset" => {
                self.padding = [6. * d, 12. * d, 10. * d, 12. * d];
                (self.border_styles, self.border_widths, self.border_colors) = ([1; 4], [2. * d; 4], [Some(0xffc0c0c0); 4]);
            }
            "li" => g.list_item = true,
            "i" | "em" | "cite" | "var" | "dfn" | "address" => g.italic = true,
            "code" | "kbd" | "samp" | "tt" => g.mono = true,
            "small" => self.size *= 0.83,
            "big" => self.size *= 1.2,
            "sub" | "sup" => {
                self.size *= 0.83;
                g.valign = if t == "sub" { 8 } else { 7 };
            }
            "mark" => {
                self.background = Some(0xffffff00);
                self.color = 0xff000000
            }
            "hr" => {
                self.height = Some(d);
                self.background = Some(0xffcbd1d9);
                self.margin = [8. * d, 0., 8. * d, 0.]
            }
            "input" | "button" | "textarea" | "select" => {
                let kind = el.attr("type").unwrap_or("").to_ascii_lowercase();
                let btn = t == "button" || matches!(kind.as_str(), "submit" | "button" | "reset");
                self.display = Display::InlineBlock;
                g.line_part = None;
                g.no_pick = true;
                // La letra de los controles no es la de la página.
                (self.size, self.bold, self.color) = (40. / 3. * d, false, 0xff000000);
                (g.weight, g.letter, g.italic, g.mono, g.family, g.line, g.text_transform) = (0, 0., false, false, 0, None, 0);
                self.align = if btn { Align::Center } else { Align::Left };
                if t == "input" && matches!(kind.as_str(), "checkbox" | "radio") {
                    self.margin = if kind == "radio" { [3. * d, 3. * d, 0., 5. * d] } else { [3. * d, 3. * d, 3. * d, 4. * d] };
                } else if t == "input" && kind == "range" {
                    self.margin = [2. * d; 4];
                } else {
                    self.background = Some(if btn { 0xffefefef } else { 0xffffffff });
                    (self.border_styles, self.border_widths, self.border_colors) = ([1; 4], [d; 4], [Some(0xff767676); 4]);
                    // Botón 1px 6px, campo 1px 2px.
                    self.padding = if btn { [2. * d, 7. * d, 2. * d, 7. * d] } else { [2. * d, 3. * d, 2. * d, 3. * d] };
                    if btn || t == "select" { g.corners = [((3. * d, 0.), (3. * d, 0.)); 4] }
                    if el.attr("disabled").is_some() { (self.color, self.border_colors) = (0x4d10_1010, [Some(0x4d76_7676); 4]) }
                    g.border_box = btn || kind == "search";
                    if !btn && t != "select" {
                        let cols = el.attr("size").or_else(|| el.attr("cols")).and_then(|n| n.parse::<u16>().ok()).unwrap_or(20);
                        g.letters = cols as f32;
                    }
                }
            }
            "svg" => { self.display = Display::InlineBlock; g.overflow_hidden = true }
            "img" => self.display = Display::InlineBlock,
            "table" => self.display = Display::Table,
            "tr" => self.display = Display::Row,
            "th" | "td" => {
                self.display = Display::Cell;
                self.padding = [d; 4];
                if t == "th" {
                    (self.bold, g.weight) = (true, 0);
                }
            }
            _ => {}
        }
        if let Some(a) = el.attr("align").filter(|_| t != "table" && t != "img") {
            g.moves = true;
            self.align = match a.to_ascii_lowercase().as_str() {
                "center" => Align::Center,
                "left" => Align::Left,
                "right" => Align::Right,
                _ => self.align,
            };
        }
        if let Some(v) = el.attr("valign") {
            g.valign = vertical(&v.to_ascii_lowercase());
        } else if matches!(t, "td" | "th") {
            g.valign = 1;
        }
        if matches!(t, "td" | "th") {
            let span = |k| el.attr(k).and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(1).clamp(1, 1000);
            g.span = (span("colspan"), span("rowspan"));
            g.nowrap |= el.attr("nowrap").is_some();
        }
        if matches!(t, "table" | "img") {
            // En ellas `align` es dónde van, no cómo alinean su texto.
            match el.attr("align").map(str::to_ascii_lowercase).as_deref() {
                Some("center") => (g.auto_margin[1], g.auto_margin[3]) = (true, true),
                Some("right") => self.float = Float::Right,
                Some("left") => self.float = Float::Left,
                _ => {}
            }
        }
        if t == "table" {
            g.spacing = el.attr("cellspacing").and_then(|v| v.trim().parse::<f32>().ok()).map(|n| n.max(0.) * d);
            if el.attr("border").is_some_and(|b| b != "0") {
                (self.border_styles, self.border_widths, self.border_colors) = ([1; 4], [d; 4], [Some(0xff808080); 4]);
            }
        }
        if let Some(bg) = el.attr("bgcolor").and_then(color) {
            self.background = Some(bg);
        }
        g.fill = el.attr("fill").and_then(color).or(g.fill);
        for (attr, px, percent) in [
            ("width", &mut self.width, &mut g.width_pct),
            ("height", &mut self.height, &mut g.height_pct),
        ] {
            if let Some(v) = el.attr(attr) {
                // «24», «24px» y «24.5» son lo mismo; en un dibujo valen más medidas.
                let v = v.trim();
                let digits = v.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(v.len());
                let whole = v[..digits].parse::<f32>().ok().filter(|_| !v.ends_with('%'));
                let own = if t == "svg" && digits < v.len() && !v.ends_with('%') { length(v, self.size / d, self.root, 0., self.viewport).filter(|n| *n >= 0.) } else { whole };
                if let Some(n) = own {
                    *px = Some(n * d);
                } else if let Some(n) = pct(v) {
                    *percent = Some(n);
                    *px = None;
                }
            }
        }
    }

    pub(super) fn px(&self, v: &str, em: f32, d: f32, relative: f32) -> Option<f32> {
        length(v, em / d, self.root, relative / d, self.viewport)
            .map(|p| (p * d).clamp(-100000., 100000.))
    }
    /// Un tanto por ciento, solo o con puntos en un `calc`: cuánto de cada.
    pub(super) fn share(&self, v: &str, d: f32) -> Option<(f32, f32)> {
        if let Some(p) = pct_signed(v) { return Some((p, 0.)) }
        if !v.contains('%') || !v.contains('(') { return None }
        let at = |r: f32| self.px(v, self.size, d, r);
        let (a, b, c) = (at(0.)?, at(1000.)?, at(2000.)?);
        // Con `min` o `max` no es una recta: se deja a quien lo mide entero.
        ((c - 2. * b + a).abs() < 0.05 && (b - a).abs() > 0.001).then_some(((b - a) / 10., a))
    }
    fn line_height(&mut self, v: &str, d: f32) {
        let ok = |n: &f32| n.is_finite() && *n >= 0.;
        self.layout.line_part = v.parse::<f32>().ok().filter(ok);
        self.layout.line = self.layout.line_part.map(|n| n * self.size).or_else(|| self.px(v, self.size, d, self.size)).filter(ok);
    }
    /// `inherit`, `initial` y parecidas. Cierto si ya queda resuelta.
    pub(super) fn keyword(&mut self, k: &str, v: &str, parent: &Style) -> bool {
        let same = v.eq_ignore_ascii_case("inherit");
        // Las que se heredan solas vuelven a lo del padre también con `unset`.
        let flows = matches!(k, "color" | "font-size" | "font-weight" | "font-style" | "font" | "font-family" | "line-height" | "letter-spacing" | "text-align" | "text-transform" | "white-space" | "visibility" | "user-select" | "-webkit-user-select" | "-moz-user-select" | "pointer-events" | "cursor" | "list-style" | "list-style-type" | "fill");
        let from = if same || flows && matches!(v, "unset" | "revert" | "revert-layer") { parent.clone() }
            else if matches!(v, "initial" | "unset" | "revert" | "revert-layer") { Style { size: self.size, viewport: self.viewport, ..Style::default() } }
            else { return false };
        let (g, f) = (&mut self.layout, &from.layout);
        match k {
            "color" => self.color = from.color,
            "fill" => g.fill = f.fill,
            "font-size" => self.size = from.size,
            "font-weight" => (self.bold, g.weight) = (from.bold, f.weight),
            "letter-spacing" => g.letter = f.letter,
            "font-style" => g.italic = f.italic,
            "font-family" => (g.mono, g.family) = (f.mono, f.family),
            "font" => (self.size, self.bold, g.italic, g.mono, g.family, g.line) = (from.size, from.bold, f.italic, f.mono, f.family, f.line),
            "line-height" => (g.line, g.line_part) = (f.line, f.line_part),
            "text-align" => (self.align, g.moves) = (from.align, f.moves),
            "text-transform" => g.text_transform = f.text_transform,
            "text-decoration" | "text-decoration-line" => (self.underline, self.strike) = (from.underline, from.strike),
            "white-space" => (g.pre, g.pre_kind, g.nowrap) = (f.pre, f.pre_kind, f.nowrap),
            "visibility" => g.hidden = f.hidden,
            "list-style" | "list-style-type" => g.list_style = f.list_style,
            "background" | "background-color" => {
                self.background = from.background;
                if k == "background" { g.bg = f.bg.clone() }
            }
            "background-image" => g.bg.images = f.bg.images.clone(),
            "mask" | "mask-image" | "-webkit-mask" | "-webkit-mask-image" => g.mask = f.mask.clone(),
            "display" => (self.display, self.display_none) = (from.display, from.display_none),
            "width" => (self.width, g.width_pct, g.off.width, g.by[0]) = (from.width, f.width_pct, f.off.width, f.by[0]),
            "height" => (self.height, g.height_pct, g.off.height) = (from.height, f.height_pct, f.off.height),
            "max-width" => (g.max_width, g.max_pct) = (f.max_width, f.max_pct),
            "max-height" => g.max_height = f.max_height,
            "min-width" => (g.min_width, g.min_pct, g.min_set, g.by[1]) = (f.min_width, f.min_pct, f.min_set, f.by[1]),
            "min-height" => g.min_height = f.min_height,
            "margin" => (self.margin, g.margin_pct, g.auto_margin) = (from.margin, f.margin_pct, f.auto_margin),
            "padding" => (self.padding, g.pad_pct) = (from.padding, f.pad_pct),
            "border" => (self.border_styles, self.border_widths, self.border_colors) = (from.border_styles, from.border_widths, from.border_colors),
            "border-width" => self.border_widths = from.border_widths,
            "border-style" => self.border_styles = from.border_styles,
            "border-color" => self.border_colors = from.border_colors,
            "border-top" | "border-right" | "border-bottom" | "border-left" => { let i = match k { "border-top" => 0, "border-right" => 1, "border-bottom" => 2, _ => 3 }; (self.border_styles[i], self.border_widths[i], self.border_colors[i]) = (from.border_styles[i], from.border_widths[i], from.border_colors[i]) }
            "border-radius" => g.corners = f.corners,
            "position" => g.position = f.position,
            "float" => self.float = from.float,
            "opacity" => g.opacity = f.opacity,
            "overflow" => (g.overflow_hidden, g.scrolls) = (f.overflow_hidden, f.scrolls),
            "appearance" | "-webkit-appearance" | "-moz-appearance" => g.bare = f.bare,
            "user-select" | "-webkit-user-select" | "-moz-user-select" => g.no_pick = f.no_pick,
            "clip" => g.clipped[0] = f.clipped[0],
            "clip-path" => g.clipped[1] = f.clipped[1],
            "pointer-events" => g.untouchable = f.untouchable,
            "cursor" => g.pointer = f.pointer,
            "vertical-align" => g.valign = f.valign,
            "box-sizing" => g.border_box = f.border_box,
            "flex" => (g.flex_grow, g.flex_shrink, g.basis, g.basis_pct) = (f.flex_grow, f.flex_shrink, f.basis, f.basis_pct),
            "flex-grow" => g.flex_grow = f.flex_grow,
            "flex-shrink" => g.flex_shrink = f.flex_shrink,
            "flex-basis" => (g.basis, g.basis_pct) = (f.basis, f.basis_pct),
            "flex-wrap" => g.wrap = f.wrap,
            "flex-direction" => (g.column, g.reverse) = (f.column, f.reverse),
            "flex-flow" => (g.column, g.reverse, g.wrap) = (f.column, f.reverse, f.wrap),
            "order" => g.order = f.order,
            "align-items" => g.items = f.items,
            "align-self" => g.align_self = f.align_self,
            "align-content" => g.align_content = f.align_content,
            "justify-content" => g.justify = f.justify,
            "justify-items" => g.justify_items = f.justify_items,
            "justify-self" => g.justify_self = f.justify_self,
            "gap" | "grid-gap" => (g.gap, g.row_gap) = (f.gap, f.row_gap),
            "column-gap" | "grid-column-gap" => g.gap = f.gap,
            "row-gap" | "grid-row-gap" => g.row_gap = f.row_gap,
            "z-index" => (g.z_index, g.z_set) = (f.z_index, f.z_set),
            "top" | "right" | "bottom" | "left" => { let i = match k.rsplit('-').next() { Some("top") => 0, Some("right") => 1, Some("bottom") => 2, _ => 3 }; (g.inset[i], g.inset_pct[i], g.off.inset[i]) = (f.inset[i], f.inset_pct[i], f.off.inset[i]) }
            "inset" => (g.inset, g.inset_pct, g.off.inset) = (f.inset, f.inset_pct, f.off.inset),
            "margin-top" | "margin-right" | "margin-bottom" | "margin-left" => { let i = match k.rsplit('-').next() { Some("top") => 0, Some("right") => 1, Some("bottom") => 2, _ => 3 }; (self.margin[i], g.margin_pct[i], g.auto_margin[i]) = (from.margin[i], f.margin_pct[i], f.auto_margin[i]) }
            "padding-top" | "padding-right" | "padding-bottom" | "padding-left" => { let i = match k.rsplit('-').next() { Some("top") => 0, Some("right") => 1, Some("bottom") => 2, _ => 3 }; (self.padding[i], g.pad_pct[i]) = (from.padding[i], f.pad_pct[i]) }
            "transform" => (g.translate, g.translate_pct, g.rotate, g.scale) = (f.translate, f.translate_pct, f.rotate, f.scale),
            "box-shadow" => (g.shadow, g.shadows, g.insets) = (f.shadow, f.shadows.clone(), f.insets.clone()),
            "text-overflow" => g.dots = f.dots,
            "object-fit" => g.object_fit = f.object_fit,
            "aspect-ratio" => g.ratio = f.ratio,
            "clear" => g.clear = f.clear,
            "grid-template-columns" => g.columns = f.columns.clone(),
            "grid-template-rows" => g.rows = f.rows.clone(),
            "grid-column" => (g.cell[0], g.cell[1]) = (f.cell[0].clone(), f.cell[1].clone()),
            "grid-row" => (g.cell[2], g.cell[3]) = (f.cell[2].clone(), f.cell[3].clone()),
            "grid-area" => g.cell = f.cell.clone(),
            _ => {}
        }
        true
    }

    pub(super) fn property(&mut self, k: &str, v: &str, d: f32, parent: f32) {
        // La URL de background-image conserva mayúsculas: las rutas
        // son sensibles a ellas (Speedometer3.0/resources/gauge@2x.png).
        let original = v;
        if self.backdrop(k, v, d) || self.corners(k, v, d) || self.edges(k, v, d) { return }
        let mut s = v.to_ascii_lowercase();
        // De los dos colores, el de día.
        while let Some(at) = s.find("light-dark(") {
            let open = at + "light-dark".len();
            let Some(close) = super::matching_paren(&s, open + 1) else { break };
            let first = split(&s[open + 1..close], ',').first().map(|p| p.trim().to_owned()).unwrap_or_default();
            s.replace_range(at..=close, &first);
        }
        if k != "color" && s.contains("currentcolor") {
            let c = self.color;
            s = s.replace("currentcolor", &format!("#{:06x}{:02x}", c & 0xffffff, c >> 24));
        }
        let v = s.as_str();
        let words = || {
            split(v, ' ')
                .into_iter()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        };
        let px = |p: &str| self.px(p, self.size, d, self.viewport.0 * d);
        let positive = |p: &str| px(p).filter(|n| *n >= 0.);
        // Las propiedades lógicas, escribiendo de izquierda a derecha.
        let k = match k {
            "margin-inline-start" => "margin-left",
            "margin-inline-end" => "margin-right",
            "margin-block-start" => "margin-top",
            "margin-block-end" => "margin-bottom",
            "padding-inline-start" => "padding-left",
            "padding-inline-end" => "padding-right",
            "padding-block-start" => "padding-top",
            "padding-block-end" => "padding-bottom",
            "inline-size" => "width",
            "block-size" => "height",
            "max-inline-size" => "max-width",
            "min-inline-size" => "min-width",
            "min-block-size" => "min-height",
            "max-block-size" => "max-height",
            _ => k,
        };
        match k {
            "margin-inline" | "margin-block" | "padding-inline" | "padding-block" => {
                let parts: Vec<&str> = words().take(2).collect();
                let Some(first) = parts.first().copied() else { return };
                let last = parts.last().copied().unwrap_or(first);
                let (a, b) = if k.ends_with("inline") { ("left", "right") } else { ("top", "bottom") };
                let kind = if k.starts_with("margin") { "margin" } else { "padding" };
                self.property(&format!("{kind}-{a}"), first, d, parent);
                self.property(&format!("{kind}-{b}"), last, d, parent);
            }
            "font-family" => {
                self.layout.mono = ["monospace", "mono", "courier", "consolas", "menlo"].iter().any(|f| v.contains(f))
                    && !v.starts_with("system-ui");
                self.layout.family = family(v);
            }
            "list-style" | "list-style-type" => {
                for w in words() {
                    self.layout.list_style = match w {
                        "none" => 0,
                        "disc" => 1,
                        "circle" => 2,
                        "square" => 3,
                        "decimal" | "decimal-leading-zero" => 4,
                        "lower-alpha" | "lower-latin" | "upper-alpha" | "upper-latin" => 5,
                        "lower-roman" | "upper-roman" => 6,
                        _ => continue,
                    };
                }
            }
            "clear" => {
                self.layout.clear = match v {
                    "left" | "inline-start" => 1,
                    "right" | "inline-end" => 2,
                    "both" => 3,
                    _ => 0,
                }
            }
            "overflow-wrap" | "word-wrap" | "word-break" => {
                self.layout.break_word = matches!(v, "break-word" | "anywhere" | "break-all")
            }
            "flex-basis" => {
                let ((rel, off), fixed) = (self.share(v, d).map_or((None, 0.), |s| (Some(s.0), s.1)), positive(v));
                self.layout.off.basis = off;
                self.layout.basis = if rel.is_some() { None } else { fixed };
                self.layout.basis_pct = rel;
            }
            "align-content" => self.layout.align_content = placement(v),
            "justify-self" => self.layout.justify_self = placement(v),
            "place-items" | "place-content" | "place-self" => {
                let parts: Vec<&str> = words().take(2).collect();
                let (Some(a), Some(b)) = (parts.first(), parts.last()) else { return };
                let (a, b) = (placement(a), placement(b));
                match k {
                    "place-items" => (self.layout.items, self.layout.justify_items) = (a, b),
                    "place-self" => (self.layout.align_self, self.layout.justify_self) = (a, b),
                    _ => (self.layout.align_content, self.layout.justify) = (a, b),
                }
            }
            "grid-template-columns" => self.layout.columns = css_grid::tracks(v, &px),
            "grid-template-rows" => self.layout.rows = css_grid::tracks(v, &px),
            "grid-auto-columns" => self.layout.auto_columns = css_grid::tracks(v, &px),
            "grid-auto-rows" => self.layout.auto_rows = css_grid::tracks(v, &px),
            "grid-auto-flow" => self.layout.flow_column = v.contains("column"),
            "grid-template-areas" => self.layout.areas = css_grid::areas(v),
            "grid-template" | "grid" => {
                let areas = css_grid::areas(v);
                let (rows, columns) = split(v, '/').split_first().map(|(a, b)| (a.to_string(), b.first().map(|s| s.to_string()))).unwrap_or_default();
                let columns = columns.map(|c| css_grid::tracks(&c, &px));
                // Con zonas, el alto de cada fila va detrás de sus nombres.
                let plain: String = rows.split(['"', '\'']).enumerate().filter(|(i, _)| i % 2 == 0).map(|(_, s)| s).collect::<Vec<_>>().join(" ");
                self.layout.rows = css_grid::tracks(&plain, &px);
                if let Some(c) = columns { self.layout.columns = c }
                self.layout.areas = areas;
            }
            "grid-column" | "grid-row" => {
                let at = if k == "grid-column" { 0 } else { 2 };
                let mut parts = v.split('/').map(css_grid::line);
                let first = parts.next().unwrap_or_default();
                // Un nombre solo es la zona entera.
                let last = parts.next().unwrap_or(if matches!(first, Line::Name(_)) { first.clone() } else { Line::Auto });
                (self.layout.cell[at], self.layout.cell[at + 1]) = (first, last);
            }
            "grid-column-start" => self.layout.cell[0] = css_grid::line(v),
            "grid-column-end" => self.layout.cell[1] = css_grid::line(v),
            "grid-row-start" => self.layout.cell[2] = css_grid::line(v),
            "grid-row-end" => self.layout.cell[3] = css_grid::line(v),
            "grid-area" => {
                let parts: Vec<Line> = original.split('/').map(css_grid::line).collect();
                let get = |i: usize, or: usize| parts.get(i).or(parts.get(or).filter(|l| matches!(l, Line::Name(_)))).cloned().unwrap_or_default();
                self.layout.cell = [get(1, 0), get(3, if parts.len() > 1 { 1 } else { 0 }), get(0, 0), get(2, 0)];
            }
            "border-spacing" => self.layout.spacing = words().find_map(positive),
            "border-collapse" => self.layout.collapse = v == "collapse",
            "aspect-ratio" => {
                let n: Vec<f32> = v.split('/').filter_map(|n| n.trim().trim_start_matches("auto").trim().parse().ok()).collect();
                self.layout.ratio = match n.as_slice() {
                    [a] if *a > 0. => Some(*a),
                    [a, b] if *a > 0. && *b > 0. => Some(a / b),
                    _ => None,
                }
            }
            "object-fit" => {
                self.layout.object_fit = match v {
                    "contain" => 1,
                    "cover" => 2,
                    "none" => 3,
                    "scale-down" => 4,
                    _ => 0,
                }
            }
            "color" => {
                if let Some(c) = color(v) {
                    self.color = c
                }
            }
            "fill" => {
                self.layout.fill = if v == "currentcolor" {
                    Some(self.color)
                } else {
                    color(v)
                }
            }
            "background-color" => if let Some(c) = color(v) { self.background = Some(c) },
            "font-size" => {
                if let Some(n) = self.px(v, parent, d, parent).filter(|n| *n >= 0.) {
                    self.size = n
                }
            }
            "font-style" => self.layout.italic = matches!(v, "italic" | "oblique"),
            "line-height" => self.line_height(v, d),
            "font-weight" => {
                self.layout.weight = v.parse::<f32>().ok().filter(|w| (1. ..=1000.).contains(w)).map_or(0, |w| w as u16);
                self.bold = matches!(v, "bold" | "bolder") || self.layout.weight >= 600
            }
            "letter-spacing" => self.layout.letter = if v == "normal" { 0. } else { px(v).unwrap_or(self.layout.letter) },
            "font" => {
                let mut weight = 0;
                let mut bold = false;
                let mut italic = false;
                for part in words() {
                    let (sz, line) = part.split_once('/').unwrap_or((part, "normal"));
                    if let Some(n) = self.px(sz, parent, d, parent).filter(|n| *n >= 0.) {
                        self.size = n;
                        self.bold = bold;
                        self.layout.weight = weight;
                        self.layout.italic = italic;
                        self.line_height(line, d);
                        // Detrás de la medida va la familia.
                        if let Some(at) = v.find(part) { let rest = v[at + part.len()..].trim(); if !rest.is_empty() { self.property("font-family", rest, d, parent) } }
                        break;
                    }
                    if let Ok(w) = part.parse::<u16>() { weight = w }
                    bold |= part == "bold" || weight >= 600;
                    italic |= matches!(part, "italic" | "oblique");
                }
            }
            "white-space" => {
                self.layout.pre = matches!(v, "pre" | "pre-wrap" | "break-spaces" | "pre-line");
                self.layout.pre_kind = match v { "pre-wrap" | "break-spaces" => 1, "pre-line" => 2, _ => 0 };
                self.layout.nowrap = v == "nowrap";
            }
            "text-decoration" | "text-decoration-line" => {
                self.underline = v.contains("underline");
                self.strike = v.contains("line-through");
            }
            "text-overflow" => self.layout.dots = v.contains("ellipsis"),
            "text-transform" => {
                self.layout.text_transform = match v {
                    "uppercase" => 1,
                    "lowercase" => 2,
                    "capitalize" => 3,
                    _ => 0,
                }
            }
            "text-align" => {
                self.layout.moves = v.starts_with("-webkit-") || v.starts_with("-moz-");
                self.align = match v {
                    "center" | "-webkit-center" | "-moz-center" => Align::Center,
                    "right" | "end" | "-webkit-right" => Align::Right,
                    "justify" => Align::Justify,
                    _ => Align::Left,
                }
            }
            "display" => {
                self.display = match v {
                    "none" => Display::None,
                    "block" | "list-item" | "flow-root" | "table-row-group" | "table-caption" => Display::Block,
                    "grid" => Display::Grid,
                    "inline-grid" => Display::InlineGrid,
                    "inline-block" => Display::InlineBlock,
                    "inline-flex" => Display::InlineFlex,
                    "flex" => Display::Flex,
                    "table" | "inline-table" => Display::Table,
                    "table-row" => Display::Row,
                    "table-cell" => Display::Cell,
                    "inline" | "contents" => Display::Inline,
                    _ => return,
                };
                self.layout.list_item = v == "list-item";
                self.layout.contents = v == "contents";
                self.display_none = self.display == Display::None;
            }
            "float" => {
                self.float = match v {
                    "left" => Float::Left,
                    "right" => Float::Right,
                    _ => Float::None,
                }
            }
            "box-sizing" => self.layout.border_box = v == "border-box",
            "align-items" => self.layout.items = placement(v),
            "justify-content" => self.layout.justify = placement(v),
            "vertical-align" => self.layout.valign = vertical(v),
            "flex-direction" => {
                self.layout.column = v.starts_with("column");
                self.layout.reverse = v.ends_with("reverse");
            }
            "gap" | "column-gap" | "row-gap" | "grid-gap" | "grid-column-gap" | "grid-row-gap" => {
                let n: Vec<f32> = words().map(|w| positive(w).unwrap_or(0.)).take(2).collect();
                let (Some(first), Some(last)) = (n.first().copied(), n.last().copied()) else { return };
                if !k.contains("row") { self.layout.gap = last }
                if !k.contains("column") { self.layout.row_gap = first }
            }
            "margin" | "padding" | "margin-top" | "margin-left" | "margin-right"
            | "margin-bottom" | "padding-top" | "padding-left" | "padding-right"
            | "padding-bottom" => {
                let margin = k.starts_with("margin");
                let Some(values) = quad(&words().take(5).collect::<Vec<_>>()) else {
                    return;
                };
                let side = k.split_once('-').map(|(_, side)| match side {
                    "top" => 0,
                    "right" => 1,
                    "bottom" => 2,
                    _ => 3,
                });
                let mut sizes = [0.; 4];
                let shares: [Option<(f32, f32)>; 4] = std::array::from_fn(|i| self.share(values[i], d));
                for (i, p) in values.iter().enumerate() {
                    // El porcentaje es del ancho de quien la contiene: lo sabe quien mide.
                    if margin && *p == "auto" || shares[i].is_some() {
                        continue;
                    }
                    let Some(n) = px(p).filter(|n| margin || *n >= 0.) else {
                        return;
                    };
                    sizes[i] = n;
                }
                for i in 0..4 {
                    if side.is_some_and(|s| s != i) {
                        continue;
                    }
                    if margin {
                        self.margin[i] = sizes[i];
                        self.layout.auto_margin[i] = values[i] == "auto";
                        (self.layout.margin_pct[i], self.layout.off.margin[i]) = shares[i].map_or((None, 0.), |s| (Some(s.0), s.1));
                    } else {
                        self.padding[i] = sizes[i];
                        (self.layout.pad_pct[i], self.layout.off.pad[i]) = shares[i].map_or((None, 0.), |s| (Some(s.0), s.1));
                    }
                }
            }
            "position" => {
                self.layout.position = match v {
                    "relative" => 1,
                    "absolute" => 2,
                    "fixed" => 3,
                    "sticky" => 4,
                    _ => 0,
                }
            }
            "top" | "right" | "bottom" | "left" | "inset" | "inset-block-start"
            | "inset-block-end" | "inset-inline-start" | "inset-inline-end" => {
                let sides: &[usize] = match k {
                    "top" | "inset-block-start" => &[0],
                    "right" | "inset-inline-end" => &[1],
                    "bottom" | "inset-block-end" => &[2],
                    "left" | "inset-inline-start" => &[3],
                    _ => &[0, 1, 2, 3],
                };
                let values: Vec<&str> = words().take(4).collect();
                let quad_v = if sides.len() == 4 {
                    quad(&values)
                } else {
                    values.first().map(|a| [*a; 4])
                };
                if let Some(values) = quad_v {
                    for &i in sides {
                        let rel = if i % 2 == 0 { self.viewport.1 * d } else { self.viewport.0 * d };
                        let s = self.share(values[i], d);
                        (self.layout.inset_pct[i], self.layout.off.inset[i]) = (s.map(|s| s.0), s.map_or(0., |s| s.1));
                        // Percentages resolve against the containing
                        // block in the painters; storing them also as
                        // viewport px placed overlays off-box.
                        self.layout.inset[i] = if values[i] == "auto"
                            || self.layout.inset_pct[i].is_some()
                        {
                            None
                        } else {
                            self.px(values[i], self.size, d, rel)
                        };
                    }
                }
            }
            "opacity" => {
                if let Ok(n) = v.parse::<f32>() {
                    self.layout.opacity = n.clamp(0., 1.);
                }
            }
            "visibility" => self.layout.hidden = matches!(v, "hidden" | "collapse"),
            "overflow" | "overflow-x" | "overflow-y" => {
                let (x, y) = v.split_once(' ').unwrap_or((v, v));
                self.layout.overflow_hidden = matches!(x, "hidden" | "clip" | "auto" | "scroll");
                if k != "overflow-x" { self.layout.scrolls = matches!(y.trim(), "auto" | "scroll") }
            }
            "appearance" | "-webkit-appearance" | "-moz-appearance" => self.layout.bare = v == "none",
            "user-select" | "-webkit-user-select" | "-moz-user-select" => self.layout.no_pick = v == "none",
            "animation" | "-webkit-animation" | "animation-name" | "-webkit-animation-name" | "animation-fill-mode" | "-webkit-animation-fill-mode" => {
                let list: Vec<&str> = split(original, ',').first().map_or(vec![], |l| split(l, ' ')).into_iter().map(str::trim).filter(|w| !w.is_empty()).collect();
                let stays = list.iter().any(|w| matches!(*w, "forwards" | "both")) && !list.contains(&"infinite");
                if k.ends_with("mode") { self.layout.motion.1 = stays } else {
                    // De la forma corta, el nombre es lo que no es otra cosa.
                    self.layout.motion.0 = list.iter().find(|w| !w.contains('(') && !w.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '.' | '-' | '+') && !w.starts_with("--")) && !matches!(**w, "none" | "forwards" | "both" | "backwards" | "infinite" | "ease" | "linear" | "ease-in" | "ease-out" | "ease-in-out" | "step-start" | "step-end" | "normal" | "reverse" | "alternate" | "alternate-reverse" | "running" | "paused")).map(|w| w.trim_matches(['"', '\'']).to_owned());
                    if !k.ends_with("name") { self.layout.motion.1 = stays }
                }
            }
            "clip" => self.layout.clipped[0] = v.strip_prefix("rect(").and_then(|v| v.strip_suffix(')')).is_some_and(|v| {
                let n: Vec<f32> = v.split([' ', ',']).filter(|w| !w.is_empty()).filter_map(|w| w.trim_end_matches("px").parse().ok()).collect();
                n.len() == 4 && (n[2] <= n[0] || n[1] <= n[3])
            }),
            "clip-path" => self.layout.clipped[1] = v.strip_prefix("inset(").and_then(|v| v.strip_suffix(')')).is_some_and(|v| {
                let n: Vec<f32> = v.split_whitespace().map_while(|w| w.strip_suffix('%')?.parse().ok()).collect();
                let at = |i: usize| n.get(i).or(n.get(i % 2)).or(n.first()).copied().unwrap_or(0.);
                at(0) + at(2) >= 100. || at(1) + at(3) >= 100.
            }) || v.get(..7).is_some_and(|h| h.eq_ignore_ascii_case("circle(")) && v[7..].trim_start().trim_end_matches(')').split_whitespace().next().is_some_and(|r| r.trim_end_matches(|c: char| c == '%' || c.is_ascii_alphabetic()).parse() == Ok(0f32)),
            "pointer-events" => self.layout.untouchable = v == "none",
            "cursor" => self.layout.pointer = v.contains("pointer"),
            "flex-wrap" => self.layout.wrap = v.starts_with("wrap"),
            "flex-flow" => {
                self.layout.column = v.contains("column");
                self.layout.reverse = v.contains("reverse");
                self.layout.wrap = v.contains("wrap") && !v.contains("nowrap");
            }
            "flex-grow" => self.layout.flex_grow = v.parse().unwrap_or(0.),
            "flex-shrink" => self.layout.flex_shrink = v.parse().unwrap_or(1.),
            "flex" => {
                let parts: Vec<&str> = words().collect();
                // Con un número delante, la base es 0 si no se dice otra.
                let base = parts.iter().rfind(|p| p.parse::<f32>().is_err() || parts.len() == 3 && **p == parts[2]);
                let mut off = 0.;
                let (fixed, rel) = match base {
                    Some(b) if matches!(*b, "auto" | "none" | "initial" | "content") => (None, None),
                    Some(b) => { let s = self.share(b, d); off = s.map_or(0., |s| s.1); (positive(b).filter(|_| s.is_none()), s.map(|s| s.0)) }
                    None => (Some(0.), None),
                };
                let sizes: Vec<String> = parts.iter().map(|p| p.to_string()).collect();
                let parts: Vec<&str> = sizes.iter().map(String::as_str).collect();
                (self.layout.basis, self.layout.basis_pct, self.layout.off.basis) = (fixed, rel, off);
                match parts.as_slice() {
                    ["initial"] => { self.layout.flex_grow = 0.; self.layout.flex_shrink = 1.; }
                    ["none"] => { self.layout.flex_grow = 0.; self.layout.flex_shrink = 0.; }
                    ["auto"] => { self.layout.flex_grow = 1.; self.layout.flex_shrink = 1.; }
                    [g, ..] => {
                        // `flex: 200px` crece; solo falta el factor.
                        self.layout.flex_grow = g.parse().unwrap_or(1.);
                        self.layout.flex_shrink = parts.get(1).and_then(|x| x.parse().ok()).unwrap_or(1.);
                    }
                    _ => {}
                }
            }
            "align-self" => self.layout.align_self = placement(v),
            "justify-items" => self.layout.justify_items = placement(v),
            "order" => self.layout.order = v.parse().unwrap_or(0),
            "z-index" => { let n = v.parse::<f64>().ok().map(|n| n.clamp(-2147483648., 2147483647.) as i32); (self.layout.z_index, self.layout.z_set) = (n.unwrap_or(0), n.is_some()) }
            "box-shadow" => {
                let (mut list, mut inner) = (Vec::new(), Vec::new());
                for one in split(v, ',') {
                    let parts: Vec<&str> = split(one, ' ').into_iter().map(str::trim).filter(|w| !w.is_empty()).collect();
                    let nums: Vec<f32> = parts.iter().filter_map(|w| if *w == "0" { Some(0.) } else { positive(w).or_else(|| px(w)) }).collect();
                    let col = parts.iter().find_map(|w| color(w)).unwrap_or(self.color);
                    if nums.len() >= 2 && col >> 24 != 0 { if parts.contains(&"inset") { &mut inner } else { &mut list }.push((nums[0], nums[1], nums.get(2).copied().unwrap_or(0.).max(0.), nums.get(3).copied().unwrap_or(0.), col)) }
                }
                self.layout.shadows = list;
                self.layout.insets = inner;
                self.layout.shadow = self.layout.shadows.first().map(|s| (s.0, s.1, s.2, s.4));
            }
            "transform" => {
                // Solo translate/translateX/translateY: lo que usa el
                // layout de portadas (centrados y desplazamientos).
                let mut rest = v;
                { let g = &mut self.layout; (g.translate, g.translate_pct, g.rotate, g.scale) = ((0., 0.), (0., 0.), 0., (1., 1.)) }
                while let Some(open) = rest.find('(') {
                    let name = rest[..open].trim().rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '-').next().unwrap_or("");
                    let Some(close) = super::matching_paren(rest, open + 1).map(|c| c - open) else { break };
                    let args = &rest[open + 1..open + close];
                    let vals: Vec<&str> = split(args, ',').into_iter().map(str::trim).collect();
                    let set = |g: &mut Geometry, axis: usize, val: &str, size: f32, vp: (f32, f32)| {
                        if let Some(p) = pct_signed(val) {
                            if axis == 0 { g.translate_pct.0 = p; } else { g.translate_pct.1 = p; }
                        } else if let Some(n) = length(val, size / d, 16., vp.0, vp) {
                            let n = n * d;
                            if axis == 0 { g.translate.0 = n; } else { g.translate.1 = n; }
                        }
                    };
                    match name {
                        "translate" | "translate3d" => {
                            if let Some(a) = vals.first() { set(&mut self.layout, 0, a, self.size, self.viewport); }
                            if let Some(a) = vals.get(1) { set(&mut self.layout, 1, a, self.size, self.viewport); }
                        }
                        "translatex" => if let Some(a) = vals.first() { set(&mut self.layout, 0, a, self.size, self.viewport); },
                        "translatey" => if let Some(a) = vals.first() { set(&mut self.layout, 1, a, self.size, self.viewport); },
                        "scale" | "scalex" | "scaley" | "scale3d" => {
                            let n: Vec<f32> = vals.iter().filter_map(|v| v.strip_suffix('%').map_or_else(|| v.parse().ok(), |p| p.parse::<f32>().ok().map(|p| p / 100.))).filter(|n: &f32| n.is_finite()).collect();
                            if let Some(a) = n.first().copied() { let k = &mut self.layout.scale; match name { "scalex" => k.0 *= a, "scaley" => k.1 *= a, _ => *k = (k.0 * a, k.1 * n.get(1).copied().unwrap_or(a)) } }
                        }
                        "rotate" | "rotatez" => {
                            if let Some(a) = vals.first() {
                                let a = a.trim();
                                let deg = if let Some(n) = a.strip_suffix("deg") {
                                    n.parse::<f32>().ok()
                                } else if let Some(n) = a.strip_suffix("rad") {
                                    n.parse::<f32>().ok().map(|r| r.to_degrees())
                                } else if let Some(n) = a.strip_suffix("turn") {
                                    n.parse::<f32>().ok().map(|t| t * 360.)
                                } else {
                                    a.parse::<f32>().ok()
                                };
                                if let Some(deg) = deg.filter(|n| n.is_finite()) {
                                    self.layout.rotate = deg;
                                }
                            }
                        }
                        _ => {}
                    }
                    rest = &rest[open + close + 1..];
                }
            }
            "transform-origin" => {
                // Fracciones del propio tamaño: left/center/right,
                // top/center/bottom o porcentajes.
                let parts: Vec<&str> = words().collect();
                // En píxeles, o en lo que se pase a píxeles, se suma aparte.
                let far = |w: Option<&&str>, s: &Self| w.filter(|w| !w.ends_with('%')).and_then(|w| length(w, s.size / d, 16., s.viewport.0, s.viewport)).map(|n| n * d);
                let px = (far(parts.first(), self), far(parts.get(1), self));
                self.layout.origin_px = (px.0.unwrap_or(0.), px.1.unwrap_or(0.));
                if px.0.is_some() { self.layout.origin.0 = 0. }
                if px.1.is_some() { self.layout.origin.1 = 0. }
                let frac = |w: &str, axis: usize| -> Option<f32> {
                    match w {
                        "left" | "top" => Some(0.),
                        "center" => Some(0.5),
                        "right" | "bottom" => Some(1.),
                        _ => w.strip_suffix('%')
                            .and_then(|n| n.parse::<f32>().ok())
                            .map(|n| n / 100.)
                            .or_else(|| {
                                let _ = axis;
                                None
                            }),
                    }
                };
                match parts.as_slice() {
                    [a] => {
                        if matches!(*a, "top" | "bottom") {
                            if let Some(y) = frac(a, 1) { self.layout.origin.1 = y; }
                        } else if let Some(x) = frac(a, 0) {
                            self.layout.origin.0 = x;
                        }
                    }
                    [a, b, ..] => {
                        if matches!(*a, "top" | "bottom") {
                            if let Some(y) = frac(a, 1) { self.layout.origin.1 = y; }
                            if let Some(x) = frac(b, 0) { self.layout.origin.0 = x; }
                        } else {
                            if let Some(x) = frac(a, 0) { self.layout.origin.0 = x; }
                            if let Some(y) = frac(b, 1) { self.layout.origin.1 = y; }
                        }
                    }
                    _ => {}
                }
            }
            "width" | "height" | "max-width" | "min-width" | "min-height" | "max-height" => {
                let vertical = matches!(k, "height" | "min-height" | "max-height");
                let n = if vertical {
                    self.px(v, self.size, d, self.viewport.1 * d).filter(|n| *n >= 0.)
                } else {
                    positive(v)
                };
                let (rel, off) = self.share(v, d).filter(|s| v.contains('(') || s.0 >= 0.).map_or((None, 0.), |s| (Some(s.0), s.1));
                if n.is_none()
                    && rel.is_none()
                    && !matches!(v, "auto" | "none" | "fit-content" | "max-content" | "min-content" | "-moz-fit-content" | "-webkit-fit-content" | "-webkit-max-content" | "-moz-max-content")
                {
                    return;
                }
                let fixed = if rel.is_none() { n } else { None };
                // Lo que pida su contenido: lo menos, lo más o lo que quepa.
                let by = if v.ends_with("min-content") { 1 } else if v.ends_with("max-content") { 2 } else if v.ends_with("fit-content") { 3 } else { 0 };
                match k {
                    "width" => {
                        self.layout.by[0] = by;
                        self.width = fixed;
                        (self.layout.width_pct, self.layout.off.width) = (rel, off);
                    }
                    "height" => {
                        self.height = fixed;
                        (self.layout.height_pct, self.layout.off.height) = (rel, off);
                    }
                    "max-width" => {
                        self.layout.max_width = fixed;
                        (self.layout.max_pct, self.layout.off.max) = (rel, off);
                    }
                    "min-width" => {
                        self.layout.min_width = n.unwrap_or(0.);
                        self.layout.by[1] = by;
                        self.layout.min_set = v != "auto" && by == 0;
                        (self.layout.min_pct, self.layout.off.min) = (rel, off);
                    }
                    "max-height" => {
                        self.layout.max_height = if let Some(p) = rel {
                            Some(self.viewport.1 * d * p / 100. + off)
                        } else {
                            n
                        }
                    }
                    _ => {
                        self.layout.min_height = if let Some(p) = rel {
                            self.viewport.1 * d * p / 100. + off
                        } else {
                            n.unwrap_or(0.)
                        }
                    }
                }
            }
            _ => {}
        }
    }
}
