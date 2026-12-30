//! Con qué se pinta el fondo de una caja: imágenes y degradados en capas, y las
//! máscaras, que son lo mismo usado para recortar. También las esquinas.
use super::css_box::css_url;
use super::css_values::{color, split};
use super::Style;
use std::sync::Arc;

/// Una medida con su parte en píxeles y su parte en %.
pub(crate) type Mix = (f32, f32);

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Picture { Empty, Url(String), Shade(Arc<Shade>) }

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(crate) enum Fit { #[default] Own, Cover, Contain, Sides(Option<Mix>, Option<Mix>) }

/// Capas de un fondo. Las listas cortas se repiten, como dice CSS.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Backdrop {
    pub images: Vec<Picture>,
    pub fits: Vec<Fit>,
    pub spots: Vec<(Mix, Mix)>,
    pub repeats: Vec<(bool, bool)>,
    /// Recortado con la forma del texto.
    pub text: bool,
}

impl Backdrop {
    pub fn is_empty(&self) -> bool { self.images.iter().all(|i| *i == Picture::Empty) }
    pub fn urls(&self) -> impl Iterator<Item = &str> { self.images.iter().filter_map(|i| if let Picture::Url(u) = i { Some(u.as_str()) } else { None }) }
    pub fn fit(&self, i: usize) -> Fit { if self.fits.is_empty() { Fit::Own } else { self.fits[i % self.fits.len()] } }
    pub fn spot(&self, i: usize) -> (Mix, Mix) { if self.spots.is_empty() { ((0., 0.), (0., 0.)) } else { self.spots[i % self.spots.len()] } }
    pub fn repeat(&self, i: usize) -> (bool, bool) { if self.repeats.is_empty() { (true, true) } else { self.repeats[i % self.repeats.len()] } }
    /// Hay direcciones que aún dependen de la página.
    pub fn loose(&self) -> bool { self.urls().any(|u| !u.starts_with("data:") && !u.starts_with("http")) }
    pub fn resolve(&mut self, f: impl Fn(&str) -> String) {
        for i in &mut self.images { if let Picture::Url(u) = i { if !u.starts_with("data:") { *u = f(u) } } }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Way {
    /// Grados; 0 es hacia arriba.
    Line(f32),
    /// Hacia una esquina: derecha y abajo, en 1 o -1.
    Corner(f32, f32),
    /// Redondo: círculo, hasta dónde llega (0 esquina lejana, 1 lado lejano,
    /// 2 esquina cercana, 3 lado cercano) o cuánto mide, y dónde está.
    Round(bool, u8, Option<(Mix, Mix)>, (Mix, Mix)),
    /// En abanico: desde qué ángulo y dónde está.
    Fan(f32, (Mix, Mix)),
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Shade { pub way: Way, pub stops: Vec<(Option<Mix>, u32)>, pub again: bool }

impl Shade {
    /// Un color que lo representa.
    pub fn middle(&self) -> u32 {
        let n = self.stops.len().max(1) as u32;
        let k = |s: u32| self.stops.iter().map(|c| c.1 >> s & 255).sum::<u32>() / n;
        k(24) << 24 | k(16) << 16 | k(8) << 8 | k(0)
    }
    /// Los colores con su sitio, de 0 a 1 sobre `len` píxeles.
    pub fn along(&self, len: f32) -> Vec<(f32, u32)> {
        let mut at: Vec<Option<f32>> = self.stops.iter().map(|s| s.0.map(|(px, pct)| pct / 100. + if len > 0. { px / len } else { 0. })).collect();
        let last = at.len() - 1;
        at[0].get_or_insert(0.);
        at[last].get_or_insert(1.);
        let mut top = f32::MIN;
        for v in at.iter_mut().flatten() { top = top.max(*v); *v = top }
        let mut i = 0;
        while i < last {
            let next = (i + 1..=last).find(|j| at[*j].is_some()).unwrap_or(last);
            let (a, b) = (at[i].unwrap_or(0.), at[next].unwrap_or(1.));
            for j in i + 1..next { at[j] = Some(a + (b - a) * (j - i) as f32 / (next - i) as f32) }
            i = next;
        }
        at.into_iter().map(|v| v.unwrap_or(0.)).zip(self.stops.iter().map(|s| s.1)).collect()
    }
}

fn angle(v: &str) -> Option<f32> {
    let n = |s: &str| v.strip_suffix(s).and_then(|n| n.trim().parse::<f32>().ok());
    n("deg").or(n("grad").map(|n| n * 0.9)).or(n("rad").map(f32::to_degrees)).or(n("turn").map(|n| n * 360.)).or((v == "0").then_some(0.)).filter(|n| n.is_finite())
}

/// Lee valores con las medidas de un elemento.
struct Reader<'a> { style: &'a Style, d: f32, urls: Vec<String> }

impl Reader<'_> {
    fn mix(&self, v: &str) -> Option<Mix> {
        if let Some(p) = v.strip_suffix('%').and_then(|n| n.parse::<f32>().ok()) { return Some((0., p)) }
        if v.contains('%') { if let Some((p, px)) = self.style.share(v, self.d) { return Some((px, p)) } }
        self.style.px(v, self.style.size, self.d, 0.).map(|n| (n, 0.))
    }
    fn word<'b>(v: &'b str) -> Vec<&'b str> { split(v, ' ').into_iter().map(str::trim).filter(|w| !w.is_empty()).collect() }

    /// `left`, `10px 50%`, `right 10px bottom 0`…
    fn spot(&self, words: &[&str]) -> Option<(Mix, Mix)> {
        let side = |w: &str| Some(match w { "left" => (0u8, 0.), "right" => (0, 100.), "top" => (1, 0.), "bottom" => (1, 100.), "center" => (2, 50.), _ => return None });
        let mut got: Vec<(u8, Mix)> = Vec::new();
        let mut i = 0;
        while i < words.len() && got.len() < 2 {
            if let Some((axis, pct)) = side(words[i]) {
                let far = if words.len() > 2 && axis != 2 { words.get(i + 1).and_then(|w| self.mix(w)) } else { None };
                got.push((axis, match far { Some((px, p)) if pct == 100. => { i += 1; (-px, 100. - p) } Some(m) => { i += 1; m } None => (0., pct) }));
            } else { got.push((2, self.mix(words[i])?)) }
            i += 1;
        }
        Some(match got[..] {
            [] => return None,
            [(1, y)] => ((0., 50.), y),
            [(_, x)] => (x, (0., 50.)),
            [a, b, ..] => if a.0 == 1 || b.0 == 0 { (b.1, a.1) } else { (a.1, b.1) },
        })
    }
    fn fit(&self, words: &[&str]) -> Option<Fit> {
        match words { ["cover", ..] => return Some(Fit::Cover), ["contain", ..] => return Some(Fit::Contain), _ => {} }
        let one = |w: Option<&&str>| match w { None | Some(&"auto") => Some(None), Some(w) => self.mix(w).filter(|m| m.0 >= 0. || m.1 != 0.).map(Some) };
        let (a, b) = (one(words.first())?, one(words.get(1))?);
        Some(if a.is_none() && b.is_none() { Fit::Own } else { Fit::Sides(a, b) })
    }
    fn repeat(words: &[&str]) -> Option<(bool, bool)> {
        let one = |w: &str| match w { "no-repeat" => Some(false), "repeat" | "round" | "space" => Some(true), _ => None };
        match words { ["repeat-x"] => Some((true, false)), ["repeat-y"] => Some((false, true)), [a] => one(a).map(|a| (a, a)), [a, b] => Some((one(a)?, one(b)?)), _ => None }
    }
    fn picture(&self, w: &str) -> Option<Picture> {
        if w == "none" { return Some(Picture::Empty) }
        if let Some(at) = w.find("url(") { let n: usize = w[at + 4..].split(')').next()?.parse().ok()?; return Some(self.urls.get(n).filter(|u| !u.is_empty()).map_or(Picture::Empty, |u| Picture::Url(u.clone()))) }
        let name = w.split('(').next()?;
        name.ends_with("-gradient").then(|| self.shade(w).map_or(Picture::Empty, |s| Picture::Shade(Arc::new(s))))
    }
    fn shade(&self, w: &str) -> Option<Shade> {
        let (name, body) = w.split_once('(')?;
        let body = body.strip_suffix(')')?;
        let old = name.starts_with("-webkit-") || name.starts_with("-moz-") || name.starts_with("-o-");
        let name = name.trim_start_matches("-webkit-").trim_start_matches("-moz-").trim_start_matches("-o-");
        let (again, name) = name.strip_prefix("repeating-").map_or((false, name), |n| (true, n));
        let parts: Vec<Vec<&str>> = split(body, ',').into_iter().map(Self::word).collect();
        let first = parts.first()?;
        let tinted = first.iter().any(|w| color(w).is_some());
        // `in oklch` y compañía: el camino entre colores, que aquí es siempre recto.
        let lead: Vec<&str> = if tinted { vec![] } else { let end = first.iter().position(|w| *w == "in").unwrap_or(first.len()); first[..end].to_vec() };
        let at = |lead: &[&str]| lead.iter().position(|w| *w == "at").and_then(|i| self.spot(&lead[i + 1..])).unwrap_or(((0., 50.), (0., 50.)));
        let way = match name {
            "linear-gradient" => {
                let to = |w: &str| lead.contains(&w);
                let (x, y) = (to("right") as i8 - to("left") as i8, to("bottom") as i8 - to("top") as i8);
                // La forma antigua decía de dónde sale y no adónde va.
                let (x, y) = if old { (-x, -y) } else { (x, y) };
                match (x, y) {
                    (0, 0) => Way::Line(lead.first().and_then(|w| angle(w)).map_or(180., |a| if old { 90. - a } else { a })),
                    (0, y) => Way::Line(if y > 0 { 180. } else { 0. }),
                    (x, 0) => Way::Line(if x > 0 { 90. } else { 270. }),
                    (x, y) => Way::Corner(x as f32, y as f32),
                }
            }
            "radial-gradient" => {
                let end = lead.iter().position(|w| *w == "at").unwrap_or(lead.len());
                let sizes: Vec<Mix> = lead[..end].iter().filter_map(|w| self.mix(w)).collect();
                let reach = lead[..end].iter().find_map(|w| Some(match *w { "farthest-corner" | "cover" => 0, "farthest-side" => 1, "closest-corner" => 2, "closest-side" | "contain" => 3, _ => return None })).unwrap_or(0);
                Way::Round(lead[..end].contains(&"circle") || sizes.len() == 1, reach, sizes.first().map(|a| (*a, *sizes.get(1).unwrap_or(a))), at(&lead))
            }
            "conic-gradient" => Way::Fan(lead.iter().position(|w| *w == "from").and_then(|i| angle(lead.get(i + 1)?)).unwrap_or(0.), at(&lead)),
            _ => return None,
        };
        let mut stops: Vec<(Option<Mix>, u32)> = Vec::new();
        for p in &parts[usize::from(!tinted && first.iter().all(|w| color(w).is_none()))..] {
            let Some(c) = p.iter().find_map(|w| color(w)) else { continue };
            let spots: Vec<Mix> = p.iter().filter(|w| color(w).is_none()).filter_map(|w| if matches!(way, Way::Fan(..)) { angle(w).map(|a| (0., a / 3.6)).or_else(|| self.mix(w)) } else { self.mix(w) }).collect();
            if spots.is_empty() { stops.push((None, c)) }
            for s in spots.iter().take(2) { stops.push((Some(*s), c)) }
        }
        if stops.is_empty() { return None }
        if stops.len() == 1 { stops.push(stops[0]) }
        Some(Shade { way, stops, again })
    }
}

impl Style {
    /// El texto sin las direcciones, en minúsculas y con los colores puestos; y
    /// las direcciones aparte, que distinguen mayúsculas.
    fn calm(&self, v: &str) -> (String, Vec<String>) {
        let (mut out, mut urls, mut at) = (String::new(), Vec::new(), 0);
        let low = v.to_ascii_lowercase();
        while let Some(i) = low[at..].find("url(").map(|i| i + at) {
            let Some((url, end)) = css_url(v, i) else { break };
            out += &low[at..i];
            out += &format!("url({})", urls.len());
            urls.push(url);
            at = end;
        }
        out += &low[at..];
        while let Some(at) = out.find("light-dark(") {
            let open = at + "light-dark".len();
            let Some(close) = super::matching_paren(&out, open + 1) else { break };
            let first = split(&out[open + 1..close], ',').first().map(|p| p.trim().to_owned()).unwrap_or_default();
            out.replace_range(at..=close, &first);
        }
        if out.contains("currentcolor") { out = out.replace("currentcolor", &format!("#{:06x}{:02x}", self.color & 0xffffff, self.color >> 24)) }
        (out.split_whitespace().collect::<Vec<_>>().join(" "), urls)
    }

    /// `background…` y `mask…`. Dice si era cosa suya.
    pub(super) fn backdrop(&mut self, k: &str, v: &str, d: f32) -> bool {
        let k = k.trim_start_matches("-webkit-");
        let (mask, what) = match k.strip_prefix("background") { Some(w) => (false, w), None => match k.strip_prefix("mask") { Some(w) => (true, w), None => return false } };
        if what == "-color" { return false }
        let (text, urls) = self.calm(v);
        let read = Reader { style: self, d, urls };
        let layers: Vec<Vec<&str>> = split(&text, ',').into_iter().map(Reader::word).collect();
        let old = if mask { &self.layout.mask } else { &self.layout.bg };
        let mut b = old.clone();
        let mut fill = self.background;
        fn all<T>(l: &[Vec<&str>], f: impl Fn(&[&str]) -> Option<T>) -> Option<Vec<T>> { l.iter().map(|w| f(w)).collect() }
        match what {
            "-image" => if let Some(l) = all(&layers, |w| w.first().and_then(|w| read.picture(w))) { b.images = l },
            "-size" => if let Some(l) = all(&layers, |w| read.fit(w)) { b.fits = l },
            "-position" => if let Some(l) = all(&layers, |w| read.spot(w)) { b.spots = l },
            "-position-x" | "-position-y" => {
                let x = what.ends_with('x');
                let Some(l) = all(&layers, |w| match w { ["left" | "top"] => Some((0., 0.)), ["right" | "bottom"] => Some((0., 100.)), ["center"] => Some((0., 50.)), [w] => read.mix(w), _ => None }) else { return true };
                let n = l.len().max(b.spots.len());
                b.spots = (0..n).map(|i| { let old = b.spot(i); let new = l[i % l.len()]; if x { (new, old.1) } else { (old.0, new) } }).collect();
            }
            "-repeat" => if let Some(l) = all(&layers, Reader::repeat) { b.repeats = l },
            "-clip" => b.text = text == "text",
            "" => {
                b = Backdrop::default();
                fill = None;
                for l in &layers {
                    let joined = l.join(" ");
                    let sides = split(&joined, '/');
                    let mut rest = Reader::word(sides[0]);
                    let (mut image, mut fit, mut spot, mut again) = (Picture::Empty, Fit::Own, ((0., 0.), (0., 0.)), (true, true));
                    if let Some(s) = sides.get(1) {
                        let w = Reader::word(s);
                        let n = w.iter().take(2).take_while(|w| matches!(**w, "cover" | "contain" | "auto") || read.mix(w).is_some()).count();
                        fit = read.fit(&w[..n]).unwrap_or_default();
                        rest.extend(&w[n..]);
                    }
                    let mut place = Vec::new();
                    let mut reps = Vec::new();
                    for w in rest {
                        if let Some(p) = read.picture(w) { image = p } else if Reader::repeat(&[w]).is_some() { reps.push(w) }
                        else if w == "text" { b.text = true }
                        else if matches!(w, "scroll" | "fixed" | "local") || w.ends_with("-box") {}
                        else if let Some(c) = color(w) { fill = Some(c) } else { place.push(w) }
                    }
                    if let Some(s) = read.spot(&place) { spot = s }
                    if let Some(r) = Reader::repeat(&reps) { again = r }
                    b.images.push(image);
                    b.fits.push(fit);
                    b.spots.push(spot);
                    b.repeats.push(again);
                }
                if b.is_empty() { b.images.clear() }
            }
            _ => return true,
        }
        if mask { self.layout.mask = b } else { self.layout.bg = b; self.background = fill }
        true
    }

    /// `border-radius` y cada una de sus esquinas.
    pub(super) fn corners(&mut self, k: &str, v: &str, d: f32) -> bool {
        let Some(which) = k.strip_prefix("border-").and_then(|k| k.strip_suffix("radius")) else { return false };
        let read = Reader { style: self, d, urls: vec![] };
        let low = v.to_ascii_lowercase();
        let halves: Vec<Vec<Mix>> = split(&low, '/').into_iter().map(|h| Reader::word(h).into_iter().filter_map(|w| read.mix(w)).filter(|m| m.0 >= 0. && m.1 >= 0.).collect()).collect();
        let Some(x) = halves.first().filter(|x| !x.is_empty()) else { return true };
        let y = halves.get(1).filter(|y| !y.is_empty()).unwrap_or(x);
        let one = match which { "" => None, "top-left-" | "start-start-" => Some(0), "top-right-" | "start-end-" => Some(1), "bottom-right-" | "end-end-" => Some(2), "bottom-left-" | "end-start-" => Some(3), _ => return true };
        match one {
            Some(i) => self.layout.corners[i] = (x[0], *x.get(1).unwrap_or(&x[0])),
            None => { let at = |l: &[Mix], i: usize| *l.get(i).or(l.get(i.wrapping_sub(2))).unwrap_or(&l[0]); for i in 0..4 { self.layout.corners[i] = (at(x, i), at(y, i)) } }
        }
        true
    }

    /// Bordes: ancho, forma y color de cada lado.
    pub(super) fn edges(&mut self, k: &str, v: &str, d: f32) -> bool {
        let Some(rest) = k.strip_prefix("border") else { return false };
        let (rest, what) = [("-width", 1), ("-style", 2), ("-color", 3)].iter().find_map(|(s, n)| rest.strip_suffix(s).map(|r| (r, *n))).unwrap_or((rest, 0));
        let sides: &[usize] = match rest { "" => &[0, 1, 2, 3], "-top" | "-block-start" => &[0], "-right" | "-inline-end" => &[1], "-bottom" | "-block-end" => &[2], "-left" | "-inline-start" => &[3], "-block" => &[0, 2], "-inline" => &[3, 1], _ => return false };
        let low = v.to_ascii_lowercase();
        let words = Reader::word(&low);
        let wide = |w: &str| match w { "thin" => Some(d), "medium" => Some(3. * d), "thick" => Some(5. * d), _ => self.px(w, self.size, d, 0.).filter(|n| *n >= 0.) };
        let form = |w: &str| Some(match w { "none" | "hidden" => 0u8, "solid" | "inset" | "outset" | "groove" | "ridge" => 1, "dashed" => 2, "dotted" => 3, "double" => 4, _ => return None });
        let tone = |w: &str| if w == "currentcolor" { Some(None) } else { color(w).map(Some) };
        // De uno a cuatro valores, repartidos por los lados.
        fn share<T: Copy>(l: &[T], i: usize, all: usize) -> Option<T> { if all == 4 { l.get(i).or(l.get(i.wrapping_sub(2))).or(l.first()).copied() } else { l.get(i).or(l.first()).copied() } }
        match what {
            1 => { let Some(l) = words.iter().map(|w| wide(w)).collect::<Option<Vec<_>>>() else { return true }; for (i, s) in sides.iter().enumerate() { if let Some(n) = share(&l, i, sides.len()) { self.border_widths[*s] = n } } }
            2 => { let Some(l) = words.iter().map(|w| form(w)).collect::<Option<Vec<_>>>() else { return true }; for (i, s) in sides.iter().enumerate() { if let Some(n) = share(&l, i, sides.len()) { self.border_styles[*s] = n } } }
            3 => { let Some(l) = words.iter().map(|w| tone(w)).collect::<Option<Vec<_>>>() else { return true }; for (i, s) in sides.iter().enumerate() { if let Some(n) = share(&l, i, sides.len()) { self.border_colors[*s] = n } } }
            _ => {
                let (mut n, mut f, mut c) = (3. * d, 0, None);
                for w in &words { if let Some(x) = form(w) { f = x } else if let Some(x) = wide(w) { n = x } else if let Some(x) = tone(w) { c = x } else { return true } }
                for s in sides { (self.border_widths[*s], self.border_styles[*s], self.border_colors[*s]) = (n, f, c) }
            }
        }
        true
    }
    /// Color de un borde; sin decir nada, el de la letra.
    pub(crate) fn border_tone(&self, i: usize) -> u32 { self.border_colors[i].unwrap_or(self.color) }
    /// Ancho que ocupa cada borde.
    pub(crate) fn border_room(&self, i: usize) -> f32 { if self.border_styles[i] == 0 { 0. } else { self.border_widths[i].max(0.) } }
}
