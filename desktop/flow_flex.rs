// Cajas flexibles y rejilla. Forma parte de `flow.rs`.

/// Alineación de una caja: la suya o, si no dice nada, la de su contenedor.
/// 0 es estirar.
fn choose(own: u8, group: u8) -> u8 { match if own == 0 { group } else { own } { 7 => 0, a => a } }

/// Un hijo de flex o de rejilla: un elemento o un texto suelto.
#[derive(Clone, Copy)]
struct Item { node: Option<usize>, from: usize, to: usize }

impl<'a> Flow<'a> {
    fn items(&self, n: usize) -> Vec<Item> {
        let kids = &self.elems[n].children;
        let mut out = Vec::new();
        let mut at = 0;
        while at < kids.len() {
            match &kids[at] {
                Child::Elem(c) => {
                    if !self.elems[*c].gone() && !self.elems[*c].absolute() { out.push(Item { node: Some(*c), from: at, to: at + 1 }) }
                    at += 1;
                }
                Child::Text(_) => {
                    let from = at;
                    while at < kids.len() && matches!(kids[at], Child::Text(_)) { at += 1 }
                    if kids[from..at].iter().any(|c| matches!(c, Child::Text(t) if !blank(t))) { out.push(Item { node: None, from, to: at }) }
                }
            }
        }
        out.sort_by_key(|i| i.node.map_or(0, |c| self.elems[c].style.layout.order));
        out
    }

    fn item_sizes(&mut self, n: usize, i: Item) -> (f32, f32) {
        match i.node {
            Some(c) => self.outer_sizes(c),
            None => { let elems = self.elems; self.flow_sizes(n, &elems[n].children[i.from..i.to]) }
        }
    }

    /// Coloca un hijo; `w` y `h`, con margen.
    fn item(&mut self, n: usize, i: Item, room: f32, tall: Option<f32>, w: Option<f32>, h: Option<f32>, shrink: bool) -> usize {
        match i.node {
            Some(c) => {
                let e = self.edges(c, room);
                let want = Want { w: w.map(|w| (w - e.m[1] - e.m[3]).max(0.0)), h: h.map(|h| (h - e.m[0] - e.m[2]).max(0.0)), shrink };
                self.lay(c, room, tall, want, None)
            }
            None => {
                let elems = self.elems;
                let kids = &elems[n].children[i.from..i.to];
                let w = w.unwrap_or_else(|| { let (lo, hi) = self.flow_sizes(n, kids); hi.min(room.max(lo)) });
                let f = self.push(Fragment { node: n, anon: true, w, cw: w, ..Fragment::default() });
                let (h, _) = self.flow(f, n, kids, w, None, &mut Floats::default(), (0.0, 0.0), false);
                (self.frags[f].h, self.frags[f].ch) = (h, h);
                f
            }
        }
    }

    fn flex_sizes(&mut self, n: usize) -> (f32, f32) {
        let (column, wrap, gap) = { let g = &self.elems[n].style.layout; (g.column, g.wrap, g.gap) };
        let items = self.items(n);
        let (mut lo, mut hi) = (0.0f32, 0.0f32);
        for i in &items {
            let s = self.item_sizes(n, *i);
            // `flex-basis` manda sobre el ancho al sumar.
            let s = match i.node.map(|c| &self.elems[c].style.layout) {
                Some(g) if !column => (if g.overflow_hidden { 0.0 } else { s.0 }, g.basis.filter(|b| *b > 0.0).map_or(s.1, |b| b.max(s.0))),
                _ => s,
            };
            if column || wrap { lo = lo.max(s.0) } else { lo += s.0 }
            if column { hi = hi.max(s.1) } else { hi += s.1 }
        }
        let gaps = gap * items.len().saturating_sub(1) as f32;
        if column { (lo, hi) } else if wrap { (lo, hi + gaps) } else { (lo + gaps, hi + gaps) }
    }

    fn holders(&mut self, mark: usize, n: usize) {
        let elems = self.elems;
        for c in &elems[n].children {
            if let Child::Elem(c) = c {
                if elems[*c].absolute() && !elems[*c].gone() {
                    let f = self.push(Fragment { node: *c, holder: true, ..Fragment::default() });
                    self.put(mark, f, 0.0, 0.0);
                }
            }
        }
    }

    fn flex(&mut self, mark: usize, n: usize, width: f32, height: Option<f32>) -> f32 {
        self.holders(mark, n);
        let items = self.items(n);
        if items.is_empty() { return 0.0; }
        if self.elems[n].style.layout.column { self.flex_column(mark, n, items, width, height) } else { self.flex_row(mark, n, items, width, height) }
    }

    fn flex_row(&mut self, mark: usize, n: usize, items: Vec<Item>, width: f32, height: Option<f32>) -> f32 {
        let elems = self.elems;
        let g = &elems[n].style.layout;
        struct Part { item: Item, base: f32, least: f32, most: f32, size: f32, grow: f32, shrink: f32 }
        let mut parts: Vec<Part> = Vec::with_capacity(items.len());
        for item in items {
            let (lo, hi) = self.item_sizes(n, item);
            let Some(c) = item.node else {
                parts.push(Part { item, base: hi, least: lo, most: f32::MAX, size: hi, grow: 0.0, shrink: 1.0 });
                continue;
            };
            let s = &elems[c].style;
            let cg = &s.layout;
            let e = self.edges(c, width);
            let extra = e.across() + e.m[1] + e.m[3];
            let outer = |w: f32| if cg.border_box { w.max(e.across()) + e.m[1] + e.m[3] } else { w + extra };
            let asked = self.asked_width(c, Some(width), &e).map(|w| w + extra);
            let base = cg.basis_pct.map(|p| outer(width * p / 100.0 + cg.off.basis)).or(cg.basis.map(outer)).or(asked).unwrap_or(hi);
            let most = cg.max_pct.map(|p| outer(width * p / 100.0 + cg.off.max)).or(cg.max_width.map(outer)).unwrap_or(f32::MAX);
            let floor = cg.min_pct.map(|p| width * p / 100.0 + cg.off.min).or((cg.min_width > 0.0).then_some(cg.min_width)).map(outer);
            // Sin mínimo escrito, nadie encoge por debajo de su contenido.
            let least = floor.unwrap_or(if cg.overflow_hidden || cg.min_set { extra } else { lo.min(asked.unwrap_or(f32::MAX)) }).min(most);
            parts.push(Part { item, base, least, most, size: base.min(most).max(least), grow: cg.flex_grow.max(0.0), shrink: cg.flex_shrink.max(0.0) });
        }
        // Reparto en líneas.
        let mut rows: Vec<std::ops::Range<usize>> = Vec::new();
        let (mut from, mut used) = (0, 0.0);
        for i in 0..parts.len() {
            let w = parts[i].size;
            if g.wrap && i > from && used + g.gap + w > width + 0.5 { rows.push(from..i); (from, used) = (i, 0.0) }
            used += if i > from { g.gap } else { 0.0 } + w;
        }
        rows.push(from..parts.len());
        for row in &rows {
            let line = &mut parts[row.clone()];
            let gaps = g.gap * (line.len() - 1) as f32;
            let growing = line.iter().map(|p| p.size).sum::<f32>() + gaps < width;
            let mut fixed: Vec<bool> = line.iter().map(|p| if growing { p.grow == 0.0 || p.base > p.size } else { p.shrink == 0.0 || p.base < p.size }).collect();
            // Quien choca con su límite se queda ahí y el resto se reparte otra vez.
            for _ in 0..line.len() + 1 {
                let left = width - gaps - line.iter().zip(&fixed).map(|(p, f)| if *f { p.size } else { p.base }).sum::<f32>();
                let factor = |p: &Part| if growing { p.grow } else { p.shrink * p.base };
                let total: f32 = line.iter().zip(&fixed).filter(|(_, f)| !**f).map(|(p, _)| factor(p)).sum();
                if total <= 0.0 { break; }
                // Factores que suman menos de 1 no llenan todo el hueco.
                let left = if growing && total < 1.0 { left * total } else { left };
                let mut excess = 0.0;
                let mut wants = Vec::with_capacity(line.len());
                for (p, f) in line.iter().zip(&fixed) {
                    let want = if *f { p.size } else { p.base + left * factor(p) / total };
                    let held = want.min(p.most).max(p.least);
                    if !*f { excess += held - want }
                    wants.push((want, held));
                }
                let mut done = true;
                for ((p, f), (want, held)) in line.iter_mut().zip(&mut fixed).zip(wants) {
                    if *f { continue; }
                    p.size = held;
                    if excess > 0.01 && held > want + 0.01 || excess < -0.01 && held < want - 0.01 { (*f, done) = (true, false) }
                }
                if done { break; }
            }
        }
        if g.reverse { for r in &rows { parts[r.clone()].reverse() } }
        let mut y = 0.0;
        let mut placed: Vec<(Vec<usize>, f32, f32)> = Vec::new();
        for row in &rows {
            let mut frags = Vec::new();
            let mut tall = 0.0f32;
            for p in &parts[row.clone()] {
                let f = self.item(n, p.item, width, height, Some(p.size), None, false);
                tall = tall.max(self.frags[f].h);
                frags.push(f);
            }
            placed.push((frags, y, tall));
            y += tall + g.row_gap;
        }
        let content = y - g.row_gap;
        // El alto sobrante es para las líneas.
        if let Some(h) = height {
            if placed.len() == 1 { placed[0].2 = if g.wrap && !matches!(g.align_content, 0 | 7) { placed[0].2 } else { h } }
            let free = h - placed.iter().map(|r| r.2).sum::<f32>() - g.row_gap * (placed.len() - 1) as f32;
            if free > 0.0 {
                let (first, between) = spread(g.align_content, free, placed.len());
                let each = if matches!(g.align_content, 0 | 7) && placed.len() > 1 { free / placed.len() as f32 } else { 0.0 };
                for (i, r) in placed.iter_mut().enumerate() { r.1 += first + (between + each) * i as f32; r.2 += each }
            }
        }
        let mut bottom = content;
        for (frags, top, tall) in placed {
            let used: f32 = frags.iter().map(|f| self.frags[*f].w).sum::<f32>() + g.gap * (frags.len() - 1) as f32;
            let free = width - used;
            let auto = |s: &Self, f: usize| if s.frags[f].anon { [false; 4] } else { s.elems[s.frags[f].node].style.layout.auto_margin };
            let autos: usize = frags.iter().map(|f| { let a = auto(self, *f); a[1] as usize + a[3] as usize }).sum();
            let code = if g.reverse { match g.justify { 0 | 6 => 2, 2 => 0, c => c } } else { g.justify };
            let (first, between) = if autos > 0 { (0.0, 0.0) } else { spread(code, if matches!(code, 1 | 2) { free } else { free.max(0.0) }, frags.len()) };
            let share = if autos > 0 { free.max(0.0) / autos as f32 } else { 0.0 };
            let mut x = first;
            // La base común, si se alinea por el texto.
            for f in frags {
                let a = auto(self, f);
                if a[3] { x += share }
                let own = (!self.frags[f].anon).then(|| &elems[self.frags[f].node].style);
                let align = own.map_or(0, |s| s.layout.align_self);
                let align = choose(align, g.items);
                let h = self.frags[f].h;
                let dy = if a[0] && a[2] { (tall - h) / 2.0 } else if a[0] { tall - h } else {
                    match align {
                        1 => (tall - h) / 2.0,
                        2 => tall - h,
                        0 => {
                            if own.is_some_and(|s| s.height.is_none() && s.layout.height_pct.is_none()) && !self.rigid(self.frags[f].node) { self.stretch(f, tall) }
                            0.0
                        }
                        _ => 0.0,
                    }
                };
                let w = self.frags[f].w;
                self.put(mark, f, x, top + dy);
                x += w + if a[1] { share } else { 0.0 } + g.gap + between;
            }
            bottom = bottom.max(top + tall);
        }
        if height.is_some() { bottom } else { content }
    }

    fn flex_column(&mut self, mark: usize, n: usize, mut items: Vec<Item>, width: f32, height: Option<f32>) -> f32 {
        let elems = self.elems;
        let g = &elems[n].style.layout;
        if g.reverse { items.reverse() }
        let mut frags = Vec::with_capacity(items.len());
        for i in &items {
            let own = i.node.map(|c| &elems[c].style);
            let align = own.map_or(0, |s| s.layout.align_self);
            let align = choose(align, g.items);
            let auto = own.is_some_and(|s| s.layout.auto_margin[1] || s.layout.auto_margin[3]);
            let wide = align == 0 && !auto;
            let e = i.node.map(|c| self.edges(c, width));
            let base = own.and_then(|s| s.layout.basis_pct.and_then(|p| Some(height? * p / 100.0 + s.layout.off.basis)).or(s.layout.basis.filter(|b| *b > 0.0)));
            let base = base.map(|b| b + e.as_ref().map_or(0.0, |e| e.m[0] + e.m[2]));
            // Un campo o un botón también llenan el ancho, hasta su máximo.
            let filled = i.node.is_none_or(|c| self.control(c) && self.elems[c].style.width.is_none() && self.elems[c].style.layout.width_pct.is_none());
            let most = own.and_then(|s| s.layout.max_pct.map(|p| width * p / 100.0 + s.layout.off.max).or(s.layout.max_width)).unwrap_or(f32::MAX);
            frags.push(self.item(n, *i, width, height, (filled && wide).then_some(width.min(most)), base, !wide));
        }
        let gaps = g.row_gap * frags.len().saturating_sub(1) as f32;
        let sum = |s: &Self| frags.iter().map(|f| s.frags[*f].h).sum::<f32>() + gaps;
        let content = sum(self);
        let tall = height.unwrap_or_else(|| { let e = self.edges(n, width); self.hold_height(n, &e, content) });
        let grow: Vec<f32> = items.iter().map(|i| i.node.map_or(0.0, |c| elems[c].style.layout.flex_grow.max(0.0))).collect();
        let total: f32 = grow.iter().sum();
        if tall > content && total > 0.0 {
            for (f, g) in frags.iter().zip(&grow).filter(|(_, g)| **g > 0.0) {
                let h = self.frags[*f].h + (tall - content) * g / total.max(1.0);
                self.stretch(*f, h);
            }
        } else if tall < content && height.is_some() {
            // Solo encogen las que recortan lo que no les cabe.
            let soft: Vec<usize> = frags.iter().zip(&items).filter(|(_, i)| i.node.is_some_and(|c| elems[c].style.layout.overflow_hidden && elems[c].style.layout.flex_shrink > 0.0)).map(|(f, _)| *f).collect();
            let have: f32 = soft.iter().map(|f| self.frags[*f].h).sum();
            for f in soft { let h = self.frags[f].h; self.stretch(f, (h - (content - tall) * h / have.max(1.0)).max(0.0)) }
        }
        let free = tall - sum(self);
        let auto = |f: usize, s: &Self| if s.frags[f].anon { [false; 4] } else { s.elems[s.frags[f].node].style.layout.auto_margin };
        let autos: usize = frags.iter().map(|f| { let a = auto(*f, self); a[0] as usize + a[2] as usize }).sum();
        let (first, between) = if autos > 0 { (0.0, 0.0) } else { spread(g.justify, if matches!(g.justify, 1 | 2) { free } else { free.max(0.0) }, frags.len()) };
        let share = if autos > 0 { free.max(0.0) / autos as f32 } else { 0.0 };
        let mut y = first;
        for f in frags {
            let a = auto(f, self);
            if a[0] { y += share }
            let slack = width - self.frags[f].w;
            let align = if self.frags[f].anon { 0 } else { elems[self.frags[f].node].style.layout.align_self };
            let align = choose(align, g.items);
            let x = match (a[3], a[1], align) { (true, true, _) | (false, false, 1) => slack / 2.0, (true, false, _) | (false, false, 2) => slack, _ => 0.0 };
            let h = self.frags[f].h;
            self.put(mark, f, x, y);
            y += h + if a[2] { share } else { 0.0 } + g.row_gap + between;
        }
        content.max(if height.is_some() { tall } else { 0.0 })
    }

    // ---- rejilla ----

    fn grid_sizes(&mut self, n: usize) -> (f32, f32) {
        let plan = self.plan(n, None);
        let gap = self.elems[n].style.layout.gap * plan.columns.len().saturating_sub(1) as f32;
        let mut need = Vec::new();
        for (i, c) in plan.cells.iter() { let s = self.item_sizes(n, *i); need.push((c[0], c[1], s.0, s.1)) }
        let least = resolve(&plan.columns, Some(0.0), self.elems[n].style.layout.gap, &need, false);
        let most = resolve(&plan.columns, None, self.elems[n].style.layout.gap, &need, false);
        (least.iter().sum::<f32>() + gap, most.iter().sum::<f32>() + gap)
    }

    /// Número de pistas y casilla de cada hijo: columna, ancho, fila y alto.
    fn plan(&self, n: usize, width: Option<f32>) -> Plan {
        let g = &self.elems[n].style.layout;
        let (mut columns, names, fit) = expand(&g.columns, width, g.gap);
        let (mut rows, row_names, _) = expand(&g.rows, None, g.row_gap);
        let areas = &g.areas;
        let wide = areas.iter().map(Vec::len).max().unwrap_or(0);
        let auto_c = if g.auto_columns.list.is_empty() { vec![Track::Auto] } else { g.auto_columns.list.clone() };
        let auto_r = if g.auto_rows.list.is_empty() { vec![Track::Auto] } else { g.auto_rows.list.clone() };
        let more = |t: &mut Vec<Track>, to: usize, auto: &[Track], own: usize| while t.len() < to.min(MOST_TRACKS) { let k = t.len() - own.min(t.len()); t.push(auto[k % auto.len()].clone()) };
        let (own_c, own_r) = (columns.len(), rows.len());
        more(&mut columns, wide.max(1), &auto_c, own_c);
        more(&mut rows, areas.len(), &auto_r, own_r);
        let explicit = (columns.len(), rows.len());
        let area = |name: &str, end: bool, row: bool| -> Option<i32> {
            let hit = |r: &Vec<String>, c: usize| r.get(c).is_some_and(|a| a == name);
            let found: Vec<usize> = if row { (0..areas.len()).filter(|r| areas[*r].iter().any(|a| a == name)).collect() } else { (0..wide).filter(|c| areas.iter().any(|r| hit(r, *c))).collect() };
            Some(if end { *found.last()? as i32 + 1 } else { *found.first()? as i32 })
        };
        // Una línea contando desde 0; las negativas, desde el final.
        let number = |l: &Line, end: bool, row: bool| -> Option<i32> {
            let count = if row { explicit.1 } else { explicit.0 } as i32;
            match l {
                Line::At(v) => Some(if *v > 0 { v - 1 } else { (count + 1 + v).max(0) }),
                Line::Name(name) => {
                    let list = if row { &row_names } else { &names };
                    let find = |k: &str| list.iter().find(|(m, _)| m == k).map(|(_, i)| *i as i32);
                    area(name, end, row).or_else(|| find(name)).or_else(|| find(&format!("{name}-{}", if end { "end" } else { "start" })))
                }
                _ => None,
            }
        };
        let place = |a: &Line, b: &Line, row: bool| -> (Option<usize>, usize) {
            let span = |l: &Line| if let Line::Span(s) = l { Some(*s) } else { None };
            match (number(a, false, row), number(b, true, row)) {
                (Some(x), Some(y)) if y != x => (Some(x.min(y).max(0) as usize), (x - y).unsigned_abs() as usize),
                (Some(x), _) => (Some(x.max(0) as usize), span(b).unwrap_or(1)),
                (None, Some(y)) => { let s = span(a).unwrap_or(1); (Some((y - s as i32).max(0) as usize), s) }
                _ => (None, span(a).or(span(b)).unwrap_or(1)),
            }
        };
        let mut taken: std::collections::HashSet<(usize, usize)> = Default::default();
        let mut cells: Vec<(Item, [usize; 4])> = Vec::new();
        let mut later = Vec::new();
        let all = self.items(n);
        let mark = |t: &mut std::collections::HashSet<(usize, usize)>, c: [usize; 4]| for x in c[0]..c[0] + c[1] { for y in c[2]..c[2] + c[3] { t.insert((x, y)); } };
        let wanted: Vec<_> = all.iter().map(|i| match i.node {
            Some(c) => { let l = &self.elems[c].style.layout.cell; (place(&l[0], &l[1], false), place(&l[2], &l[3], true)) }
            None => ((None, 1), (None, 1)),
        }).collect();
        for (k, ((c, cs), (r, rs))) in wanted.iter().enumerate() {
            match (c, r) {
                (Some(c), Some(r)) => { let at = [(*c).min(999), (*cs).min(200), (*r).min(999), (*rs).min(200)]; mark(&mut taken, at); cells.push((all[k], at)) }
                _ => later.push(k),
            }
        }
        let across = wanted.iter().map(|((c, s), _)| c.map_or(*s, |c| c + s)).max().unwrap_or(1).max(explicit.0).min(1000);
        let down = wanted.iter().map(|(_, (r, s))| r.map_or(*s, |r| r + s)).max().unwrap_or(1).max(explicit.1).min(1000);
        let (mut cx, mut cy) = (0usize, 0usize);
        for k in later {
            let ((c, cs), (r, rs)) = wanted[k];
            let (cs, rs) = (cs.min(across.max(1)), rs.min(200));
            let free = |x: usize, y: usize| (x..x + cs).all(|x| (y..y + rs).all(|y| !taken.contains(&(x, y))));
            let mut at = (cx, cy);
            for _ in 0..200_000 {
                if g.flow_column {
                    if let Some(r) = r { if at.1 != r { if at.1 > r { at.0 += 1 } at.1 = r } }
                    if at.1 + rs > down.max(rs) { at = (at.0 + 1, 0); continue; }
                    if c.is_none_or(|c| c == at.0) && free(at.0, at.1) { break; }
                    if r.is_some() { at.0 += 1 } else { at.1 += 1 }
                } else {
                    if let Some(c) = c { if at.0 != c { if at.0 > c { at.1 += 1 } at.0 = c } }
                    if at.0 + cs > across.max(cs) { at = (0, at.1 + 1); continue; }
                    if r.is_none_or(|r| r == at.1) && free(at.0, at.1) { break; }
                    if c.is_some() { at.1 += 1 } else { at.0 += 1 }
                }
                if at.0 > 999 || at.1 > 9999 { break; }
            }
            (cx, cy) = at;
            let spot = [at.0, cs, at.1, rs];
            mark(&mut taken, spot);
            cells.push((all[k], spot));
        }
        let (own_c, own_r) = (columns.len(), rows.len());
        more(&mut columns, cells.iter().map(|(_, c)| c[0] + c[1]).max().unwrap_or(0), &auto_c, own_c);
        more(&mut rows, cells.iter().map(|(_, c)| c[2] + c[3]).max().unwrap_or(0), &auto_r, own_r);
        if let Some(range) = fit {
            // auto-fit: las columnas que nadie usa no ocupan.
            for i in range { if !cells.iter().any(|(_, c)| c[0] <= i && i < c[0] + c[1]) { columns[i] = Track::Px(0.0) } }
        }
        Plan { columns, rows, cells }
    }

    fn grid(&mut self, mark: usize, n: usize, width: f32, height: Option<f32>) -> f32 {
        self.holders(mark, n);
        let elems = self.elems;
        let g = &elems[n].style.layout;
        let plan = self.plan(n, Some(width));
        if plan.cells.is_empty() { return 0.0; }
        let mut need = Vec::with_capacity(plan.cells.len());
        for (i, c) in &plan.cells {
            let mut s = self.item_sizes(n, *i);
            // Con `min-width` escrito, o si lo de dentro se desplaza, la columna
            // puede ser más estrecha que su contenido.
            if let Some(k) = i.node {
                let (e, own) = (self.edges(k, 0.0), &elems[k].style);
                if (own.layout.min_set || own.layout.overflow_hidden) && own.layout.by[1] == 0 && own.width.is_none() { s.0 = s.0.min(e.m[1] + e.m[3] + own.layout.min_width.max(e.across())) }
            }
            need.push((c[0], c[1], s.0, s.1))
        }
        let columns = resolve(&plan.columns, Some(width), g.gap, &need, matches!(g.justify, 0 | 7));
        let area = |t: &[f32], from: usize, count: usize, gap: f32| t[from..from + count].iter().sum::<f32>() + gap * (count - 1) as f32;
        let mut frags = Vec::with_capacity(plan.cells.len());
        need.clear();
        for (i, c) in &plan.cells {
            let room = area(&columns, c[0], c[1], g.gap);
            let own = i.node.map(|c| &elems[c].style);
            let js = own.map_or(0, |s| s.layout.justify_self);
            let js = choose(js, g.justify_items);
            let auto = own.is_some_and(|s| s.width.is_some() || s.layout.width_pct.is_some() || s.layout.by[0] != 0 || s.layout.auto_margin[1] || s.layout.auto_margin[3]) || i.node.is_some_and(|c| self.rigid(c));
            let full = js == 0 && !auto;
            // El máximo escrito también vale para una caja estirada.
            let most = own.and_then(|s| s.layout.max_pct.map(|p| room * p / 100.0 + s.layout.off.max).or(s.layout.max_width)).is_none_or(|m| m >= room);
            let f = self.item(n, *i, room, None, (full && most).then_some(room), None, !(full && !most));
            need.push((c[2], c[3], self.frags[f].h, self.frags[f].h));
            frags.push(f);
        }
        let rows = resolve(&plan.rows, height, g.row_gap, &need, matches!(g.align_content, 0 | 7) && height.is_some());
        let starts = |t: &[f32], gap: f32, code: u8, free: f32| -> Vec<f32> {
            let (mut at, between) = spread(code, free, t.len());
            t.iter().map(|w| { let x = at; at += w + gap + between; x }).collect()
        };
        let total = |t: &[f32], gap: f32| t.iter().sum::<f32>() + gap * t.len().saturating_sub(1) as f32;
        let xs = starts(&columns, g.gap, g.justify, (width - total(&columns, g.gap)).max(0.0));
        let used = total(&rows, g.row_gap);
        let ys = starts(&rows, g.row_gap, g.align_content, height.map_or(0.0, |h| (h - used).max(0.0)));
        for ((i, c), mut f) in plan.cells.iter().zip(frags) {
            let (w, h) = (area(&columns, c[0], c[1], g.gap), area(&rows, c[2], c[3], g.row_gap));
            let own = i.node.map(|c| &elems[c].style);
            // Un alto en % es de su hueco, que no se sabía hasta ahora.
            if own.is_some_and(|s| s.layout.height_pct.is_some()) { let wide = self.frags[f].w; f = self.item(n, *i, w, Some(h), Some(wide), None, false) }
            let js = choose(own.map_or(0, |s| s.layout.justify_self), g.justify_items);
            let al = choose(own.map_or(0, |s| s.layout.align_self), g.items);
            let a = own.map_or([false; 4], |s| s.layout.auto_margin);
            if al == 0 && !a[0] && !a[2] && own.is_some_and(|s| s.height.is_none() && s.layout.height_pct.is_none()) && !self.rigid(self.frags[f].node) { self.stretch(f, h) }
            let (sx, sy) = (w - self.frags[f].w, h - self.frags[f].h);
            let along = |free: f32, code: u8, before: bool, after: bool| match (before, after, code) { (true, true, _) | (false, false, 1) => free / 2.0, (true, false, _) | (false, false, 2) => free, _ => 0.0 };
            self.put(mark, f, xs[c[0]] + along(sx, js, a[3], a[1]), ys[c[2]] + along(sy, al, a[0], a[2]));
        }
        // Con un alto dado, el contenido ya está repartido en él.
        height.map_or(used, |h| h.max(used))
    }
}

/// Tantas como puede ocupar la última celda.
const MOST_TRACKS: usize = 10_300;
struct Plan { columns: Vec<Track>, rows: Vec<Track>, cells: Vec<(Item, [usize; 4])> }

/// Escribe las repeticiones automáticas que caben en `width`.
#[allow(clippy::type_complexity)]
fn expand(t: &Tracks, width: Option<f32>, gap: f32) -> (Vec<Track>, Vec<(String, usize)>, Option<std::ops::Range<usize>>) {
    let mut list = t.list.clone();
    let mut names = t.names.clone();
    let Some((at, what, fit)) = &t.repeat else { return (list, names, None) };
    fn floor(t: &Track, width: f32) -> f32 {
        match t { Track::Px(v) => *v, Track::Pct(p) => width * p / 100.0, Track::Range(a, b) => floor(a, width).max(if matches!(**a, Track::Px(_) | Track::Pct(_)) { 0.0 } else { floor(b, width) }), _ => 0.0 }
    }
    let times = width.map_or(1, |w| {
        let rest: f32 = list.iter().map(|t| floor(t, w) + gap).sum();
        let one: f32 = what.iter().map(|t| floor(t, w) + gap).sum();
        if one <= gap * what.len() as f32 { 1 } else { (((w + gap - rest) / one).floor() as usize).clamp(1, 200) }
    });
    for k in 0..times { for (j, t) in what.iter().enumerate() { list.insert(at + k * what.len() + j, t.clone()) } }
    let added = times * what.len();
    for (_, i) in &mut names { if *i > *at { *i += added } }
    (list, names, fit.then(|| *at..at + added))
}

/// Tamaño de cada pista. `need`: desde qué pista, cuántas, y su mínimo y
/// preferido. `room` es `None` cuando manda el contenido.
fn resolve(tracks: &[Track], room: Option<f32>, gap: f32, need: &[(usize, usize, f32, f32)], fill: bool) -> Vec<f32> {
    #[derive(Clone, Copy, PartialEq)]
    enum Top { Fixed, Least, Most, Share(f32) }
    let pct = |p: f32| room.map(|r| r * p / 100.0);
    let mut out: Vec<(f32, f32, Top, bool)> = tracks.iter().map(|t| { // base, límite, tope, base por contenido
        let one = |t: &Track| match t {
            Track::Px(v) => (*v, Top::Fixed, false),
            Track::Pct(p) => pct(*p).map_or((0.0, Top::Most, true), |v| (v, Top::Fixed, false)),
            Track::Fr(f) => (0.0, Top::Share(*f), true),
            Track::Min => (0.0, Top::Least, true),
            _ => (0.0, Top::Most, true),
        };
        match t {
            Track::Range(a, b) => {
                let (low, _, soft) = one(a);
                let (high, top, _) = one(b);
                (low, if top == Top::Fixed { high.max(low) } else { low }, top, soft)
            }
            t => { let (v, top, soft) = one(t); (v, v, top, soft) }
        }
    }).collect();
    let mut order: Vec<&(usize, usize, f32, f32)> = need.iter().collect();
    order.sort_by_key(|n| n.1);
    for &&(from, count, lo, hi) in &order {
        let to = (from + count).min(out.len());
        if from >= to { continue; }
        let gaps = gap * (to - from - 1) as f32;
        let part = &mut out[from..to];
        let shares = part.iter().any(|t| matches!(t.2, Top::Share(_)));
        // Una caja de varias columnas con alguna `fr` no ensancha las demás.
        if count > 1 && shares && room.is_some() { continue; }
        let least = lo - gaps - part.iter().map(|t| t.0).sum::<f32>();
        let soft = part.iter().filter(|t| t.3).count();
        if least > 0.0 && soft > 0 { for t in part.iter_mut().filter(|t| t.3) { t.0 += least / soft as f32 } }
        for t in part.iter_mut() { t.1 = t.1.max(t.0) }
        let most = hi - gaps - part.iter().map(|t| t.1).sum::<f32>();
        let open = part.iter().filter(|t| t.2 == Top::Most || matches!(t.2, Top::Share(_)) && room.is_none()).count();
        if most > 0.0 && open > 0 { for t in part.iter_mut().filter(|t| t.2 == Top::Most || matches!(t.2, Top::Share(_)) && room.is_none()) { t.1 += most / open as f32 } }
    }
    let Some(room) = room else { return out.iter().map(|t| t.1.max(t.0)).collect() };
    let gaps = gap * out.len().saturating_sub(1) as f32;
    let mut free = room - gaps - out.iter().map(|t| t.0).sum::<f32>();
    // Primero, cada pista hasta lo que prefiere.
    for _ in 0..out.len() {
        let open: Vec<usize> = (0..out.len()).filter(|i| !matches!(out[*i].2, Top::Share(_)) && out[*i].1 > out[*i].0 + 0.01).collect();
        if open.is_empty() || free <= 0.01 { break; }
        let each = free / open.len() as f32;
        for i in open { let add = each.min(out[i].1 - out[i].0); out[i].0 += add; free -= add }
    }
    // Lo que sobra es de las `fr`; la que necesita más, se queda con ello.
    let mut held = vec![false; out.len()];
    loop {
        let share = |t: &(f32, f32, Top, bool)| if let Top::Share(f) = t.2 { f } else { 0.0 };
        let total: f32 = out.iter().zip(&held).filter(|(_, h)| !**h).map(|(t, _)| share(t)).sum();
        if total <= 0.0 { break; }
        let rest = room - gaps - out.iter().zip(&held).filter(|(t, h)| **h || share(t) == 0.0).map(|(t, _)| t.0).sum::<f32>();
        let one = rest.max(0.0) / total.max(1.0);
        let over: Vec<usize> = (0..out.len()).filter(|i| !held[*i] && share(&out[*i]) > 0.0 && out[*i].0 > one * share(&out[*i]) + 0.01).collect();
        if over.is_empty() {
            for (t, h) in out.iter_mut().zip(&held) { if !*h && share(t) > 0.0 { t.0 = one * share(t) } }
            free = 0.0;
            break;
        }
        for i in over { held[i] = true }
    }
    if fill && free > 0.01 && !out.iter().any(|t| matches!(t.2, Top::Share(_))) {
        // Solo las `auto` se reparten lo que sobra.
        let loose: Vec<usize> = tracks.iter().enumerate().filter(|(_, t)| matches!(t, Track::Auto) || matches!(t, Track::Range(_, b) if matches!(**b, Track::Auto))).map(|t| t.0).collect();
        for i in &loose { out[*i].0 += free / loose.len() as f32 }
    }
    out.iter().map(|t| t.0).collect()
}
