//! Pinta las capas de un fondo o de una máscara: imágenes y degradados.
use crate::paint::{to_premultiplied_pixmap, Canvas, Round};
use crate::web::css_paint::{Backdrop, Fit, Picture, Shade, Way};
use image::RgbaImage;
use std::collections::HashMap;
use tiny_skia::{Color, GradientStop, LinearGradient, Pixmap, Point, RadialGradient, Shader, SpreadMode, Transform};

type Area = (f32, f32, f32, f32);

pub fn paint_backdrop(b: &Backdrop, area: Area, round: Round, images: &HashMap<String, RgbaImage>, cache: &mut HashMap<String, Pixmap>, canvas: &mut Canvas) {
    let (x, y, w, h) = area;
    if w <= 0.0 || h <= 0.0 || !canvas.intersects(x, y, w, h) { return }
    canvas.push_clip(x, y, w, h, round);
    // La primera escrita queda encima.
    for (i, p) in b.images.iter().enumerate().rev() {
        let own = match p {
            Picture::Empty => continue,
            Picture::Url(u) => match images.get(u) { Some(i) if i.width() > 0 && i.height() > 0 => Some((i.width() as f32, i.height() as f32)), _ => continue },
            Picture::Shade(_) => None,
        };
        let (tw, th) = tile(b.fit(i), own, (w, h));
        if tw < 0.5 || th < 0.5 { continue }
        let (sx, sy) = b.spot(i);
        let (ox, oy) = (sx.0 + (w - tw) * sx.1 / 100.0, sy.0 + (h - th) * sy.1 / 100.0);
        // Primera copia a la izquierda del borde y cuántas hacen falta.
        let span = |o: f32, size: f32, side: f32, again: bool| if again { let first = o - (o / size).ceil() * size; (first, (((side - first) / size).ceil() as i32).clamp(1, 2000)) } else { (o, 1) };
        let again = b.repeat(i);
        let ((x0, nx), (y0, ny)) = (span(ox, tw, w, again.0), span(oy, th, h, again.1));
        // Un degradado que solo se ve una vez se pinta directamente.
        let one = (nx == 1 || x0 + tw >= w && x0 <= 0.0) && (ny == 1 || y0 + th >= h && y0 <= 0.0);
        let key = match p {
            Picture::Url(u) => u.clone(),
            Picture::Shade(s) if one && !matches!(s.way, Way::Fan(..)) => { if let Some(sh) = shader(s, (x + x0, y + y0, tw, th)) { canvas.fill_shader((x + x0, y + y0, tw, th), sh) } continue }
            Picture::Shade(s) => {
                let (pw, ph) = (tw.round().max(1.0) as u32, th.round().max(1.0) as u32);
                if pw as u64 * ph as u64 > 16_000_000 { continue }
                let key = format!("{pw}x{ph} {s:?}");
                if !cache.contains_key(&key) {
                    let Some(pm) = drawn(s, pw, ph) else { continue };
                    if cache.len() >= 600 { cache.clear() }
                    cache.insert(key.clone(), pm);
                }
                format!("{s:?}")
            }
            Picture::Empty => continue,
        };
        for j in 0..ny { for i in 0..nx {
            let (px, py) = (x + x0 + i as f32 * tw, y + y0 + j as f32 * th);
            if canvas.intersects(px, py, tw, th) { canvas.draw_image(cache, images, &key, px, py, tw, th, 0.0); }
        } }
    }
    canvas.pop_clip();
}

/// Lo que mide una copia. Un degradado no tiene medida propia: llena la caja.
fn tile(fit: Fit, own: Option<(f32, f32)>, (w, h): (f32, f32)) -> (f32, f32) {
    let Some((iw, ih)) = own else {
        return match fit { Fit::Sides(a, b) => (a.map_or(w, |a| a.0 + w * a.1 / 100.0), b.map_or(h, |b| b.0 + h * b.1 / 100.0)), _ => (w, h) };
    };
    match fit {
        Fit::Own => (iw, ih),
        Fit::Cover => { let k = (w / iw).max(h / ih); (iw * k, ih * k) }
        Fit::Contain => { let k = (w / iw).min(h / ih); (iw * k, ih * k) }
        Fit::Sides(a, b) => match (a.map(|a| a.0 + w * a.1 / 100.0), b.map(|b| b.0 + h * b.1 / 100.0)) {
            (Some(a), Some(b)) => (a, b),
            (Some(a), None) => (a, a * ih / iw),
            (None, Some(b)) => (b * iw / ih, b),
            _ => (iw, ih),
        },
    }
}

fn tone(c: u32) -> Color { Color::from_rgba8((c >> 16) as u8, (c >> 8) as u8, c as u8, (c >> 24) as u8) }

/// Los colores entre 0 y 1, y qué trozo del recorrido ocupan de verdad.
fn stops(s: &Shade, len: f32) -> (Vec<(f32, Color)>, f32, f32) {
    let list = s.along(len);
    let (a, z) = (list[0].0, list[list.len() - 1].0);
    let wide = (z - a).max(1e-5);
    let mut out = Vec::new();
    for (i, (t, c)) in list.iter().enumerate() {
        let t = (t - a) / wide;
        // Lo transparente no tiene color: toma el de al lado para no ensuciar.
        if c >> 24 == 0 {
            let near = |j: Option<usize>| j.and_then(|j| list.get(j)).filter(|c| c.1 >> 24 != 0).map(|c| c.1 & 0xff_ffff);
            let (left, right) = (near(i.checked_sub(1)), near(Some(i + 1)));
            if let Some(c) = left { out.push((t, tone(c))) }
            if let Some(c) = right.or(if left.is_none() { Some(*c) } else { None }) { out.push((t, tone(c))) }
        } else { out.push((t, tone(*c))) }
    }
    (out, a, a + wide)
}

fn shader(s: &Shade, (x, y, w, h): Area) -> Option<Shader<'static>> {
    let mode = if s.again { SpreadMode::Repeat } else { SpreadMode::Pad };
    match s.way {
        Way::Line(_) | Way::Corner(..) => {
            let (dx, dy) = match s.way {
                Way::Line(a) => { let (sin, cos) = a.to_radians().sin_cos(); (sin, -cos) }
                Way::Corner(sx, sy) => { let l = w.hypot(h).max(0.001); (h * sx / l, w * sy / l) }
                _ => return None,
            };
            let len = (w * dx).abs() + (h * dy).abs();
            let (list, a, z) = stops(s, len);
            let (cx, cy) = (x + w / 2.0, y + h / 2.0);
            let at = |t: f32| Point::from_xy(cx + dx * len * (t - 0.5), cy + dy * len * (t - 0.5));
            LinearGradient::new(at(a), at(z), ready(&list), mode, Transform::identity())
        }
        Way::Round(circle, reach, size, (px, py)) => {
            let (cx, cy) = (px.0 + w * px.1 / 100.0, py.0 + h * py.1 / 100.0);
            let (l, r, t, b) = (cx.abs(), (w - cx).abs(), cy.abs(), (h - cy).abs());
            let (rx, ry) = match size {
                Some((a, b)) => { let rx = a.0 + w * a.1 / 100.0; (rx, if circle { rx } else { b.0 + h * b.1 / 100.0 }) }
                None => {
                    let (sx, sy) = if reach < 2 { (l.max(r), t.max(b)) } else { (l.min(r), t.min(b)) };
                    match (circle, reach) {
                        (true, 0 | 2) => { let d = sx.hypot(sy); (d, d) }
                        (true, 1) => (sx.max(sy), sx.max(sy)),
                        (true, _) => (sx.min(sy), sx.min(sy)),
                        // La elipse que pasa por la esquina, con la forma de la de los lados.
                        (false, 0 | 2) => (sx * std::f32::consts::SQRT_2, sy * std::f32::consts::SQRT_2),
                        _ => (sx, sy),
                    }
                }
            };
            let (rx, ry) = (rx.max(0.01), ry.max(0.01));
            let (mut list, a, z) = stops(s, rx);
            // Se empieza a contar en el centro.
            if a > 0.0 && !s.again { for g in &mut list { g.0 = (a + g.0 * (z - a)) / z } let c = list[0].1; list.insert(0, (0.0, c)) }
            RadialGradient::new(Point::from_xy(0.0, 0.0), Point::from_xy(0.0, 0.0), z.max(0.001), ready(&list), mode, Transform::from_row(rx, 0.0, 0.0, ry, x + cx, y + cy))
        }
        Way::Fan(..) => None,
    }
}

fn ready(list: &[(f32, Color)]) -> Vec<GradientStop> { list.iter().map(|g| GradientStop::new(g.0, g.1)).collect() }

/// Un degradado como imagen, para repetirlo o para los que van en abanico.
fn drawn(s: &Shade, w: u32, h: u32) -> Option<Pixmap> {
    let Way::Fan(from, (px, py)) = s.way else {
        let mut c = Canvas::blank(w, h);
        c.fill_shader((0.0, 0.0, w as f32, h as f32), shader(s, (0.0, 0.0, w as f32, h as f32))?);
        return Some(c.pixmap);
    };
    let list = s.along(360.0);
    let (cx, cy) = (px.0 + w as f32 * px.1 / 100.0, py.0 + h as f32 * py.1 / 100.0);
    let (a, z) = (list[0].0, list[list.len() - 1].0);
    let look = |t: f32| -> [f32; 4] {
        let t = if s.again && z > a { a + (t - a).rem_euclid(z - a) } else { t };
        let i = list.iter().position(|g| g.0 > t).unwrap_or(list.len());
        let split = |c: u32| [(c >> 16 & 255) as f32, (c >> 8 & 255) as f32, (c & 255) as f32, (c >> 24) as f32];
        if i == 0 { return split(list[0].1) }
        if i == list.len() { return split(list[i - 1].1) }
        let (p, q) = (list[i - 1], list[i]);
        let k = (t - p.0) / (q.0 - p.0).max(1e-6);
        let (a, b) = (split(p.1), split(q.1));
        [0, 1, 2, 3].map(|i| a[i] + (b[i] - a[i]) * k)
    };
    let img = RgbaImage::from_fn(w, h, |x, y| {
        // Cuatro muestras por punto: los cortes entre colores quedan limpios.
        let mut sum = [0.0f32; 4];
        for (ox, oy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
            let (dx, dy) = (x as f32 + ox - cx, y as f32 + oy - cy);
            let c = look(((dx.atan2(-dy).to_degrees() - from) / 360.0).rem_euclid(1.0));
            for i in 0..4 { sum[i] += c[i] * if i < 3 { c[3] } else { 1.0 } }
        }
        let a = sum[3].max(0.001);
        image::Rgba([(sum[0] / a) as u8, (sum[1] / a) as u8, (sum[2] / a) as u8, (sum[3] / 4.0).round() as u8])
    });
    to_premultiplied_pixmap(&img)
}
