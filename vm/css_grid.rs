//! Pistas y líneas de `display: grid`. Las longitudes llegan ya en píxeles.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Track {
    Px(f32),
    Pct(f32),
    Fr(f32),
    Auto,
    Min,
    Max,
    /// Mínimo y máximo de `minmax()` y `fit-content()`.
    Range(Box<Track>, Box<Track>),
}

/// `repeat(auto-fill | auto-fit, …)`: cuántas caben lo sabe quien mide.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Tracks {
    pub list: Vec<Track>,
    /// Dónde va la repetición, qué repite y si las vacías desaparecen.
    pub repeat: Option<(usize, Vec<Track>, bool)>,
    /// `[nombre]` y el número de línea, contando desde 0.
    pub names: Vec<(String, usize)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum Line {
    #[default]
    Auto,
    At(i32),
    Span(usize),
    Name(String),
}

const MOST: usize = 200;

fn track(v: &str, px: &dyn Fn(&str) -> Option<f32>) -> Option<Track> {
    let v = v.trim();
    if let Some(args) = v.strip_prefix("minmax(").and_then(|r| r.strip_suffix(')')) {
        let parts = super::css_values::split(args, ',');
        let [a, b] = parts.as_slice() else { return None };
        return Some(Track::Range(Box::new(track(a, px)?), Box::new(track(b, px)?)));
    }
    if let Some(arg) = v.strip_prefix("fit-content(").and_then(|r| r.strip_suffix(')')) {
        return Some(Track::Range(Box::new(Track::Auto), Box::new(track(arg, px)?)));
    }
    Some(match v {
        "auto" => Track::Auto,
        "min-content" => Track::Min,
        "max-content" => Track::Max,
        _ => {
            if let Some(n) = v.strip_suffix("fr").and_then(|n| n.trim().parse::<f32>().ok()) {
                Track::Fr(n.max(0.))
            } else if let Some(n) = v.strip_suffix('%').and_then(|n| n.trim().parse::<f32>().ok()) {
                Track::Pct(n)
            } else {
                Track::Px(px(v).filter(|n| *n >= 0.)?)
            }
        }
    })
}

/// `grid-template-columns/rows` y `grid-auto-*`.
pub(crate) fn tracks(v: &str, px: &dyn Fn(&str) -> Option<f32>) -> Tracks {
    let mut out = Tracks::default();
    if matches!(v.trim(), "none" | "subgrid" | "") {
        return out;
    }
    fill(v, px, &mut out);
    out
}

fn fill(v: &str, px: &dyn Fn(&str) -> Option<f32>, out: &mut Tracks) {
    // Los nombres llevan espacios dentro de los corchetes: se separan antes.
    let spaced = v.replace('[', " [").replace(']', "] ");
    let mut names = false;
    for part in super::css_values::split(&spaced, ' ') {
        let mut part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some(rest) = part.strip_prefix('[') {
            names = true;
            part = rest;
        }
        if names {
            if let Some(end) = part.strip_suffix(']') {
                part = end;
                names = false;
            }
            for name in part.split_whitespace() {
                out.names.push((name.to_owned(), out.list.len()));
            }
            continue;
        }
        if let Some(args) = part.strip_prefix("repeat(").and_then(|r| r.strip_suffix(')')) {
            let Some((count, what)) = args.split_once(',') else { continue };
            let mut inner = Tracks::default();
            fill(what, px, &mut inner);
            if let Ok(n) = count.trim().parse::<usize>() {
                for _ in 0..n {
                    if out.list.len() + inner.list.len() > MOST {
                        break;
                    }
                    for (name, at) in &inner.names {
                        out.names.push((name.clone(), out.list.len() + at));
                    }
                    out.list.extend(inner.list.iter().cloned());
                }
            } else if !inner.list.is_empty() {
                out.repeat = Some((out.list.len(), inner.list, count.trim() == "auto-fit"));
            }
            continue;
        }
        if let Some(t) = track(part, px).filter(|_| out.list.len() < MOST) {
            out.list.push(t);
        }
    }
}

/// `grid-column`, `grid-row` o una de sus mitades.
pub(crate) fn line(v: &str) -> Line {
    let v = v.trim();
    if v == "auto" || v.is_empty() {
        return Line::Auto;
    }
    if let Some(n) = v.strip_prefix("span").map(str::trim).filter(|r| r.len() < v.len() - 4) {
        return n.parse::<usize>().map_or(Line::Auto, |n| Line::Span(n.clamp(1, MOST)));
    }
    match v.parse::<i32>() {
        Ok(0) => Line::Auto,
        Ok(n) => Line::At(n.clamp(-(MOST as i32), MOST as i32)),
        Err(_) => Line::Name(v.to_owned()),
    }
}

/// `grid-template-areas`: una fila de nombres por cada cadena.
pub(crate) fn areas(v: &str) -> Vec<Vec<String>> {
    v.split(['"', '\''])
        .enumerate()
        .filter(|(i, _)| i % 2 == 1)
        .map(|(_, row)| row.split_whitespace().map(str::to_owned).collect::<Vec<_>>())
        .filter(|r| !r.is_empty())
        .take(MOST)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(v: &str) -> Option<f32> { v.strip_suffix("px")?.parse().ok() }

    #[test]
    fn templates() {
        let t = tracks("[full-start] 20px repeat(2, 1fr [mid]) minmax(100px, auto) [full-end]", &px);
        assert_eq!(t.list, [Track::Px(20.), Track::Fr(1.), Track::Fr(1.), Track::Range(Box::new(Track::Px(100.)), Box::new(Track::Auto))]);
        assert_eq!(t.names, [("full-start".into(), 0), ("mid".into(), 2), ("mid".into(), 3), ("full-end".into(), 4)]);
        let t = tracks("10px repeat(auto-fit, minmax(80px, 1fr))", &px);
        assert_eq!(t.repeat, Some((1, vec![Track::Range(Box::new(Track::Px(80.)), Box::new(Track::Fr(1.)))], true)));
        assert!(tracks("none", &px).list.is_empty());
    }

    #[test]
    fn lines_and_areas() {
        assert_eq!([line("span 3"), line("-1"), line("auto"), line("main")], [Line::Span(3), Line::At(-1), Line::Auto, Line::Name("main".into())]);
        assert_eq!(areas("\"a b\" 'c c'"), [["a", "b"], ["c", "c"]]);
    }
}
