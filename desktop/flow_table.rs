// Tablas y cajas posicionadas. Forma parte de `flow.rs`.

struct TableCell { node: usize, column: usize, span: usize, row: usize, tall: usize }
struct Table {
    /// Mínimo, preferido y, si lo pide alguna celda, ancho fijo o en %.
    columns: Vec<(f32, f32, Option<f32>, Option<f32>)>,
    rows: Vec<usize>,
    cells: Vec<TableCell>,
    captions: Vec<usize>,
    spacing: f32,
}

impl<'a> Flow<'a> {
    fn table_rows(&self, n: usize, rows: &mut Vec<usize>, captions: &mut Vec<usize>, depth: usize) {
        for c in &self.elems[n].children {
            let Child::Elem(c) = c else { continue };
            let e = &self.elems[*c];
            if e.gone() || e.absolute() { continue; }
            if e.style.display == Display::Row { rows.push(*c) }
            else if e.tag == "caption" { captions.push(*c) }
            else if depth < 4 && matches!(e.tag.as_str(), "tbody" | "thead" | "tfoot" | "form") { self.table_rows(*c, rows, captions, depth + 1) }
        }
    }

    fn table(&mut self, n: usize) -> Table {
        let g = &self.elems[n].style.layout;
        let spacing = if g.collapse { 0.0 } else { g.spacing.unwrap_or(if self.elems[n].tag == "table" { 2.0 } else { 0.0 }) };
        let (mut rows, mut captions) = (Vec::new(), Vec::new());
        self.table_rows(n, &mut rows, &mut captions, 0);
        // Celdas sueltas: la tabla hace de su única fila.
        let loose = rows.is_empty() && self.elems[n].children.iter().any(|c| matches!(c, Child::Elem(c) if self.elems[*c].style.display == Display::Cell && !self.elems[*c].gone()));
        if loose { rows.push(n) }
        rows.truncate(20_000);
        let mut cells: Vec<TableCell> = Vec::new();
        // Filas que aún tapan cada columna las celdas de arriba.
        let mut busy: Vec<usize> = Vec::new();
        for (r, row) in rows.iter().enumerate() {
            let mut column = 0;
            for c in &self.elems[*row].children {
                let Child::Elem(c) = c else { continue };
                if self.elems[*c].gone() || self.elems[*c].absolute() || loose && self.elems[*c].style.display != Display::Cell { continue; }
                while busy.get(column).is_some_and(|b| *b > 0) { column += 1 }
                let (span, tall) = self.elems[*c].style.layout.span;
                let (span, tall) = (span.min(200), tall.min(rows.len() - r));
                if busy.len() < column + span { busy.resize(column + span, 0) }
                for b in &mut busy[column..column + span] { *b = tall }
                cells.push(TableCell { node: *c, column, span, row: r, tall });
                column += span;
            }
            for b in &mut busy { *b = b.saturating_sub(1) }
        }
        let count = cells.iter().map(|c| c.column + c.span).max().unwrap_or(0);
        let mut columns = vec![(0.0f32, 0.0f32, None, None); count];
        let mut order: Vec<usize> = (0..cells.len()).collect();
        order.sort_by_key(|i| cells[*i].span);
        for i in order {
            let (node, from, span) = (cells[i].node, cells[i].column, cells[i].span);
            let (lo, hi) = self.outer_sizes(node);
            let style = &self.elems[node].style;
            if span == 1 {
                let c = &mut columns[from];
                (c.0, c.1) = (c.0.max(lo), c.1.max(hi));
                if style.width.is_some() { c.2 = Some(c.2.unwrap_or(0.0f32).max(hi)) }
                if let Some(p) = style.layout.width_pct { c.3 = Some(c.3.unwrap_or(0.0f32).max(p)) }
                continue;
            }
            // Lo que falta se reparte según lo que ya pedía cada columna.
            let part = &mut columns[from..from + span];
            let gaps = spacing * (span - 1) as f32;
            let weight: f32 = part.iter().map(|c| c.1 + 1.0).sum();
            let (more, much) = (lo - gaps - part.iter().map(|c| c.0).sum::<f32>(), hi - gaps - part.iter().map(|c| c.1).sum::<f32>());
            for c in part {
                let share = (c.1 + 1.0) / weight;
                if more > 0.0 { c.0 += more * share }
                if much > 0.0 { c.1 += much * share }
                c.1 = c.1.max(c.0);
            }
        }
        Table { columns, rows, cells, captions, spacing }
    }

    fn lay_table(&mut self, mark: usize, n: usize, width: f32, height: Option<f32>) -> f32 {
        let elems = self.elems;
        let t = self.table(n);
        let mut y = 0.0;
        for c in &t.captions {
            let f = self.lay(*c, width, None, Want::default(), None);
            self.put(mark, f, 0.0, y);
            y += self.frags[f].h;
        }
        if t.rows.is_empty() {
            // `display: table` sin filas: un bloque que mide lo justo.
            let (h, low) = self.flow(mark, n, &elems[n].children, width, None, &mut Floats::default(), (0.0, 0.0), false);
            return y + h + size(low);
        }
        let gap = t.spacing;
        let room = (width - gap * (t.columns.len() as f32 + 1.0)).max(0.0);
        // Cada columna parte de su mínimo; el resto, primero a quien pide
        // medida, luego hasta lo que prefiere y al final a partes.
        let mut ws: Vec<f32> = t.columns.iter().map(|c| c.0).collect();
        let mut free = room - ws.iter().sum::<f32>();
        let mut give = |ws: &mut Vec<f32>, target: &dyn Fn(usize) -> Option<f32>| {
            let lack: Vec<f32> = (0..ws.len()).map(|i| target(i).map_or(0.0, |t| (t - ws[i]).max(0.0))).collect();
            let total: f32 = lack.iter().sum();
            if total <= 0.0 || free <= 0.0 { return; }
            let part = (free / total).min(1.0);
            for (w, l) in ws.iter_mut().zip(&lack) { *w += l * part }
            free -= total * part;
        };
        give(&mut ws, &|i| t.columns[i].3.map(|p| room * p / 100.0));
        give(&mut ws, &|i| t.columns[i].2);
        give(&mut ws, &|i| Some(t.columns[i].1));
        if free > 0.01 {
            let open: Vec<usize> = (0..ws.len()).filter(|i| t.columns[*i].2.is_none() && t.columns[*i].3.is_none()).collect();
            let open = if open.is_empty() { (0..ws.len()).collect() } else { open };
            let total: f32 = open.iter().map(|i| t.columns[*i].1 + 1.0).sum();
            for i in open { ws[i] += free * (t.columns[i].1 + 1.0) / total }
        }
        let mut xs = Vec::with_capacity(ws.len());
        let mut x = gap;
        for w in &ws { xs.push(x); x += w + gap }
        let wide = |c: &TableCell| ws[c.column..c.column + c.span].iter().sum::<f32>() + gap * (c.span - 1) as f32;
        let mut tall: Vec<f32> = t.rows.iter().map(|r| if *r == n { 0.0 } else { elems[*r].style.height.unwrap_or(0.0) }).collect();
        let frags: Vec<usize> = t.cells.iter().map(|c| self.lay(c.node, wide(c), None, Want { w: Some(wide(c)), ..Want::default() }, None)).collect();
        for (c, f) in t.cells.iter().zip(&frags).filter(|(c, _)| c.tall == 1) { tall[c.row] = tall[c.row].max(self.frags[*f].h) }
        for (c, f) in t.cells.iter().zip(&frags).filter(|(c, _)| c.tall > 1) {
            let have = tall[c.row..c.row + c.tall].iter().sum::<f32>() + gap * (c.tall - 1) as f32;
            if self.frags[*f].h > have { tall[c.row + c.tall - 1] += self.frags[*f].h - have }
        }
        // Lo que le sobra a una tabla con alto propio se reparte entre sus filas.
        let spare = height.map_or(0.0, |h| h - y - tall.iter().sum::<f32>() - gap * (tall.len() as f32 + 1.0));
        if spare > 0.0 { let sum = tall.iter().sum::<f32>() + tall.len() as f32; for h in &mut tall { *h += spare * (*h + 1.0) / sum } }
        let mut row_frags = Vec::with_capacity(t.rows.len());
        for (r, node) in t.rows.iter().enumerate() {
            y += gap;
            let inner = (width - 2.0 * gap).max(0.0);
            let f = self.push(Fragment { node: *node, w: inner, h: tall[r], cw: inner, ch: tall[r], anon: *node == n, ..Fragment::default() });
            self.put(mark, f, gap, y);
            row_frags.push(f);
            y += tall[r];
        }
        for (c, f) in t.cells.iter().zip(frags) {
            let h = tall[c.row..c.row + c.tall].iter().sum::<f32>() + gap * (c.tall - 1) as f32;
            let code = match (elems[c.node].style.layout.valign, elems[t.rows[c.row]].style.layout.valign) { (1, r @ (2 | 6)) => r, (v, _) => v };
            let extra = (h - self.frags[f].h).max(0.0);
            self.frags[f].h += extra;
            self.frags[f].ch += extra;
            let push = match code { 1 => extra / 2.0, 2 => extra, _ => 0.0 };
            if push > 0.0 { for k in self.frags[f].children.clone() { self.frags[k].y += push } }
            self.put(row_frags[c.row], f, xs[c.column] - gap, 0.0);
        }
        y + gap
    }

    // ---- posicionadas ----

    /// Coloca las cajas posicionadas, cada una dentro de la caja con posición
    /// más cercana que la contiene.
    fn settle(&mut self, root: usize) {
        let view = (0.0, 0.0, self.viewport.0, self.viewport.1.max(1.0));
        let page = (0.0, 0.0, self.viewport.0, self.viewport.1.max(self.frags[root].h));
        self.settle_in(root, 0.0, 0.0, (view, page.3), 0);
    }

    fn settle_in(&mut self, f: usize, x: f32, y: f32, (inside, page): ((f32, f32, f32, f32), f32), depth: usize) {
        if depth > DEEPEST { return; }
        let (left, top, w, h, m, n) = { let b = &self.frags[f]; (b.left, b.top, b.w, b.h, b.m, b.node) };
        // Esquina del contenido y caja de relleno, en coordenadas de la página.
        let (cx, cy) = (x + left, y + top);
        let mut inside = inside;
        if !self.frags[f].anon && self.frags[f].text.is_none() {
            let e = &self.elems[n];
            if e.style.layout.position != 0 || e.style.layout.translate != (0.0, 0.0) || e.style.layout.translate_pct != (0.0, 0.0) {
                let b = e.bws();
                inside = (x + m[3] + b[3], y + m[0] + b[0], (w - m[1] - m[3] - b[1] - b[3]).max(0.0), (h - m[0] - m[2] - b[0] - b[2]).max(0.0));
            }
        }
        let mut k = 0;
        while k < self.frags[f].children.len() {
            let mut c = self.frags[f].children[k];
            if self.frags[c].holder {
                let (sx, sy) = (cx + self.frags[c].x, cy + self.frags[c].y);
                // Lo de la capa de encima cuenta desde la página, no desde quien lo lleva.
                let within = if self.elems[self.frags[c].node].style.layout.top { (0.0, 0.0, self.viewport.0, self.viewport.1.max(1.0)) } else { inside };
                let (new, px, py) = self.position(self.frags[c].node, within, (sx, sy));
                (self.frags[new].x, self.frags[new].y) = (fin(px - cx), fin(py - cy));
                self.frags[f].children[k] = new;
                c = new;
            }
            let (kx, ky) = (cx + self.frags[c].x, cy + self.frags[c].y);
            self.settle_in(c, kx, ky, (inside, page), depth + 1);
            k += 1;
        }
    }

    fn position(&mut self, n: usize, inside: (f32, f32, f32, f32), still: (f32, f32)) -> (usize, f32, f32) {
        let elems = self.elems;
        let g = &elems[n].style.layout;
        let (x, y, w, h) = if g.position == 3 { (0.0, 0.0, self.viewport.0, self.viewport.1) } else { inside };
        let side = |i: usize| g.inset[i].or(g.inset_pct[i].map(|p| if i % 2 == 0 { h } else { w } * p / 100.0 + g.off.inset[i]));
        let (top, right, bottom, left) = (side(0), side(1), side(2), side(3));
        let e = self.edges(n, w);
        let margins = (e.m[1] + e.m[3], e.m[0] + e.m[2]);
        let auto_w = elems[n].style.width.is_none() && g.width_pct.is_none() && !self.replaced(n);
        let auto_h = elems[n].style.height.is_none() && g.height_pct.is_none() && !self.replaced(n) && g.ratio.is_none();
        let mut want = Want { shrink: true, ..Want::default() };
        if let (Some(l), Some(r), true) = (left, right, auto_w && !g.shrinks && g.by[0] == 0) {
            let v = (w - l - r - margins.0).max(0.0);
            want.w = Some(self.hold_width(n, w, &e, (v - e.across()).max(0.0)) + e.across());
        }
        if let (Some(t), Some(b), true) = (top, bottom, auto_h && !g.shrinks) { want.h = Some((h - t - b - margins.1).max(0.0)) }
        // Sin medida, cabe en lo que queda hasta el borde.
        let room = match (left, right) { (Some(l), None) => w - l, (None, Some(r)) => w - r, (None, None) if g.position != 3 => (x + w - still.0).max(0.0), _ => w };
        let lo = if auto_w { self.outer_sizes(n).0 } else { 0.0 };
        let f = self.lay(n, if auto_w { room.max(lo) } else { w }, Some(h), want, None);
        let (fw, fh) = (self.frags[f].w, self.frags[f].h);
        let auto = g.auto_margin;
        let px = match (left, right) {
            (Some(l), Some(r)) if auto[1] && auto[3] => x + l + (w - l - r - fw).max(0.0) / 2.0,
            (Some(l), Some(r)) if auto[3] => x + w - r - fw + 0.0 * l,
            (Some(l), _) => x + l,
            (None, Some(r)) => x + w - r - fw,
            _ => still.0,
        };
        let py = match (top, bottom) {
            (Some(t), Some(b)) if auto[0] && auto[2] => y + t + (h - t - b - fh).max(0.0) / 2.0,
            (Some(t), _) => y + t,
            (None, Some(b)) => y + h - b - fh,
            _ => still.1,
        };
        (f, px, py)
    }
}
