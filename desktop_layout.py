"""Flow layout for ASTEROID's styled visual tree using native font metrics."""
import re
import tkinter as tk
from tkinter import font as tkfont, ttk


def decode(token):
    return bytes.fromhex(token).decode("utf8").replace("\0", "\ufffd")


def numbers(token):
    return tuple(max(-100000, min(100000, float(s))) for s in token.split(","))


def blend(color, background):
    alpha = int(color[:2], 16) / 255
    if not alpha:
        return background
    if alpha == 1:
        return "#" + color[2:]
    return "#" + "".join("%02x" % round(int(color[i+1:i+3], 16)*alpha +
                                       int(background[i:i+2], 16)*(1-alpha)) for i in (1, 3, 5))


class Node:
    """One element. Collapsible whitespace stays in the tree until line breaking."""
    def __init__(self, p=None):
        self.children = []
        self.choices = []
        if p is None:
            self.tag, self.display, self.flt, self.align = "#document", "Block", "None", "Left"
            self.url = self.label = self.kind = ""
            self.size, self.line, self.gap = 16, -1, 0
            self.margin = self.padding = (0, 0, 0, 0)
            self.fg, self.bg = "ff000000", "00000000"
            self.w = self.h = self.wp = self.hp = self.maxw = self.maxp = -1
            self.auto_l = self.auto_r = self.bold = self.italic = self.pre = False
            self.strike = self.under = self.column = self.border_box = False
            self.minw = self.bw = self.radius = self.items = self.justify = self.valign = 0
            self.bws = (0, 0, 0, 0)
            self.minh = 0
            self.nowrap = False
            self.position = 0
            self.inset = self.inset_pct = (-99999,)*4
            self.opacity, self.hidden, self.overflow = 1, False, False
            self.maxh, self.grow, self.shrink = -99999, 0, 1
            self.align_self = self.order = self.z = 0
            self.shadow = (0, 0, 0)
            self.shadow_color = "00000000"
            self.translate = self.translate_pct = (0, 0)
            self.wrap, self.min_pct = False, -99999
            self.bg_image = ""
            self.media = ""
            return
        self.tag = decode(p[1])
        self.display, self.flt, self.align = p[2:5]
        self.size = max(0, min(400, float(p[5])))
        (self.bold, self.under, self.strike, self.italic, self.pre, self.border_box,
         self.column, self.auto_l, self.auto_r, self.nowrap) = (b == "1" for b in p[6])
        self.fg, self.bg, self.stroke, self.fill = p[7:11]
        self.margin, self.padding = numbers(p[11]), numbers(p[12])
        (self.w, self.h, self.wp, self.hp, self.minw, self.maxw, self.maxp,
         self.radius, self.line, self.bw, self.gap, self.minh) = numbers(p[13])
        self.justify, self.items, self.valign = map(int, p[14:17])
        self.url, self.label, self.kind = map(decode, p[17:20])
        self.form, self.name, self.value = int(p[20]), decode(p[21]), decode(p[22])
        self.view = numbers(p[23])
        self.paths = []
        for poly in p[24].split(";"):
            if not poly:
                continue
            fill, _, coords = poly.partition(":")
            group = [numbers(part) for part in (coords or poly).split("|") if part]
            self.paths.append((fill if coords else None, group))
        extra = numbers(p[25]) if len(p) > 25 and p[25] else (0,)*27
        (self.position, *rest) = extra
        self.inset, self.inset_pct = tuple(rest[0:4]), tuple(rest[4:8])
        (self.opacity, hidden, overflow, self.maxh, self.grow, self.shrink,
         self.align_self, self.order, self.z) = rest[8:17]
        self.hidden, self.overflow = hidden == 1, overflow == 1
        self.shadow = tuple(rest[17:20])
        self.translate, self.translate_pct = tuple(rest[20:22]), tuple(rest[22:24])
        self.wrap = len(rest) > 24 and rest[24] == 1
        self.min_pct = rest[25] if len(rest) > 25 else -99999
        # Borde por lado [top, right, bottom, left] si el motor lo
        # serializa: border-width:12px 0 no estrecha el contenido.
        self.bws = tuple(rest[26:30]) if len(rest) > 29 else (self.bw,)*4
        self.shadow_color = p[26] if len(p) > 26 else "00000000"
        self.bg_image = decode(p[27]) if len(p) > 27 and p[27] else ""
        # <video>/<audio> source (poster stays in url, flags in kind,
        # declared duration in value, blocked reason in name).
        self.media = decode(p[28]) if len(p) > 28 and p[28] else ""

    @property
    def block(self):
        return self.display in ("Block", "Flex", "Grid", "Row", "Table", "Cell")

    @property
    def gone(self):
        return self.hidden or self.opacity == 0

    @property
    def absolute(self):
        return self.position in (2, 3)


class Tree:
    def __init__(self):
        self.root = Node()
        self.parents = [self.root]
        self.images = {}

    def add(self, kind, p):
        if kind == "choice":
            self.parents[-1].choices.append((decode(p[0]), decode(p[1]), p[2] == "1"))
            return
        depth = int(p[0])
        del self.parents[depth+1:]
        if kind == "text":
            self.parents[-1].children.append(decode(p[1]))
        else:
            node = Node(p)
            self.parents[-1].children.append(node)
            self.parents.append(node)
            if node.tag in ("img", "video") and node.url:
                self.images[node.url] = None
            if node.bg_image:
                self.images[node.bg_image] = None


class Fragment:
    """Measured box with child positions relative to its content edge."""
    def __init__(self, node, w=0, h=0, text=None):
        self.node, self.text = node, text
        self.children = []
        self.x = self.y = self.left = self.top = 0
        self.w, self.h = w, h
        self.cw, self.ch = w, h

    def place(self, child, x, y):
        child.x, child.y = x, y
        self.children.append(child)


def offset(align, free):
    return max(0, free) * (0.5 if align in ("Center", 1) else
                           1 if align in ("Right", 2, "FloatRight") else 0)


class Layout:
    def __init__(self, browser):
        self.browser = browser
        self.canvas = browser.canvas
        self.page = browser.page
        self.images = {}
        self.measures = {}
        self.fragments = 0
        self.boxes = 0

    def font(self, n):
        key = (max(1, round(n.size)), n.bold, n.italic, n.under, n.strike, n.pre)
        fonts = self.browser.font_cache
        if key not in fonts:
            fonts[key] = tkfont.Font(self.canvas, family="Courier" if n.pre else "Arial",
                                     size=-key[0], weight="bold" if n.bold else "normal",
                                     slant="italic" if n.italic else "roman",
                                     underline=n.under, overstrike=n.strike)
        return fonts[key]

    def measure(self, font, text):
        key = (font.name, text)
        if len(text) > 160 or len(self.measures) >= 16000:
            return font.measure(text)
        if key not in self.measures:
            self.measures[key] = font.measure(text)
        return self.measures[key]

    def photo(self, n):
        if n.url not in self.images and n.url in self.page.images:
            try:
                self.images[n.url] = tk.PhotoImage(master=self.canvas, data=self.page.images[n.url])
            except tk.TclError:
                self.images[n.url] = None
        return self.images.get(n.url)

    def layout(self, n, available, shrink=False, forced=None, forced_h=None, parent_h=None):
        """Resolve the content width before measuring descendants and height after."""
        self.boxes += 1
        if self.boxes > 75000:
            raise ValueError("Demasiadas cajas en una vista")
        mt, mr, mb, ml = n.margin
        pt, pr, pb, pl = (x + b for x, b in zip(n.padding, n.bws))
        dx, dy = pl + pr, pt + pb
        extent = max(1, available - ml - mr - dx)
        constraint = n.maxw if n.maxp < 0 else available*n.maxp/100
        if constraint >= 0:
            extent = min(extent, max(1, constraint - (dx if n.border_box else 0)))
        explicit = n.w if n.wp < 0 else available*n.wp/100
        if forced is not None:
            width = max(1, forced - ml - mr - dx)
        elif explicit >= 0:
            width = min(extent, max(0, explicit - (dx if n.border_box else 0)))
        else:
            width = None
        vh = parent_h if parent_h is not None else self.browser.viewport()[1]
        height = None
        if forced_h is not None:
            height = max(0, forced_h - dy)
        elif n.h >= 0:
            height = max(0, n.h - (dy if n.border_box else 0))
        elif n.hp >= 0 and vh:
            height = max(0, vh * n.hp / 100 - (dy if n.border_box else 0))
        cap = extent if width is None else width
        fit = width is None and (shrink or not n.block or n.flt != "None")
        box = Fragment(n)
        if n.tag in ("input", "textarea", "button", "select"):
            f = self.font(n)
            intrinsic = self.measure(f, n.label or n.value) if is_button(n) else 150
            natural_h = f.metrics("linespace")
            if is_button(n) and not (n.label or n.value) and n.children:
                # Icon button: lay out its svg/img children for real.
                intrinsic, natural_h = self.flow(box, cap, True, height)
            if n.tag == "select":
                intrinsic = max((self.measure(f, caption) for caption, _, _ in n.choices), default=0) + 32
                natural_h = max(18, natural_h)
            if n.tag == "textarea":
                natural_h *= 2
        elif n.tag in ("img", "svg", "video"):
            photo = self.photo(n) if n.tag in ("img", "video") else None
            if photo:
                iw, ih = photo.width(), photo.height()
            elif n.tag == "video":
                iw, ih = 320, 180
            elif n.tag == "svg":
                iw, ih = n.view[2:]
            else:
                iw = self.measure(self.font(n), n.label)
                ih = self.font(n).metrics("linespace") if n.label else 0
            intrinsic = iw if height is None or not ih else height * iw / ih
            natural_h = (min(cap, intrinsic) if width is None else width)*ih/iw if iw else ih
        elif n.display in ("Flex", "InlineFlex", "Grid", "Row"):
            intrinsic, natural_h = self.flex(box, cap, height, fit)
        else:
            intrinsic, natural_h = self.flow(box, cap, fit, height)
        if width is None:
            width = min(extent, intrinsic) if fit else extent
        minimum = max(0, n.minw - (dx if n.border_box else 0))
        box.cw = min(extent, max(width, minimum))
        box.ch = natural_h if height is None else height
        if n.minh > 0:
            box.ch = max(box.ch, n.minh - (dy if n.border_box else 0))
        if n.maxh > -99999:
            box.ch = min(box.ch, max(0, n.maxh - (dy if n.border_box else 0)))
        box.left, box.top = ml + pl, mt + pt
        box.w = max(0, box.cw + dx + ml + mr)
        box.h = max(0, box.ch + dy + mt + mb)
        return box

    def place_absolutes(self, box, cap, height):
        n = box.node
        for c in n.children:
            if isinstance(c, str) or not c.absolute or c.gone:
                continue
            f = self.layout(c, cap, True)
            top, right, bottom, left = c.inset
            tp, rp, bp, lp = c.inset_pct
            h = height if height is not None else box.ch
            x = left if left > -99999 else (cap * lp / 100 if lp > -99999 else
                (cap - right - f.w if right > -99999 else
                 (cap - cap * rp / 100 - f.w if rp > -99999 else 0)))
            y = top if top > -99999 else (h * tp / 100 if tp > -99999 else
                (h - bottom - f.h if bottom > -99999 else
                 (h - h * bp / 100 - f.h if bp > -99999 else 0)))
            box.place(f, x, y)

    def flex(self, box, cap, height, fit):
        n = box.node
        row = n.display == "Row"
        if n.display == "Grid":
            n = box.node
            children = [c for c in n.children
                        if (not isinstance(c, str) or c.strip()) and not getattr(c, "gone", False)
                        and not getattr(c, "absolute", False)]
            fragments = []
            for c in children:
                if isinstance(c, str):
                    f = self.font(n)
                    fragments.append(Fragment(n, self.measure(f, c.strip()), f.metrics("linespace"), c.strip()))
                else:
                    fragments.append(self.layout(c, cap, True, parent_h=height))
            if not fragments:
                self.place_absolutes(box, cap, height)
                return 0, 0
            w = max(f.w for f in fragments)
            h = sum(f.h for f in fragments) + n.gap * (len(fragments) - 1)
            total_h = height if height is not None else h
            pos = offset(n.justify, max(0, total_h - h))
            for f in fragments:
                box.place(f, offset(n.items, (w if fit else cap) - f.w), pos)
                pos += f.h + n.gap
            self.place_absolutes(box, cap, height)
            return w, h
        children = [c for c in n.children
                    if (not isinstance(c, str) or c.strip()) and not getattr(c, "gone", False)
                    and not getattr(c, "absolute", False)]
        children.sort(key=lambda c: getattr(c, "order", 0))
        fragments = []
        for c in children:
            if isinstance(c, str):
                f = self.font(n)
                fragments.append(Fragment(n, self.measure(f, c.strip()), f.metrics("linespace"), c.strip()))
            elif row and c.wp >= 0:
                fragments.append(None)
            else:
                fragments.append(self.layout(c, cap, not n.column or n.items != 0, parent_h=height))
        if not fragments:
            return 0, 0
        gap = n.gap
        gaps = gap * (len(fragments)-1)
        if row:
            # Distribute remaining space among percentage cells. On narrow
            # windows protect their text by shrinking the intrinsic cells too.
            flex = sum(c.wp for c, f in zip(children, fragments) if f is None)
            fixed = sum(f.w for f in fragments if f)
            remaining = max(0, cap - fixed - gaps)
            if flex and remaining < min(cap * 0.35, 245):
                remaining = min(cap * 0.35, 245)
            for i, (c, f) in enumerate(zip(children, fragments)):
                if f is None:
                    size = remaining * c.wp / max(1, flex)
                    fragments[i] = self.layout(c, size, forced=size)
                elif f and fixed > cap - remaining and fixed and not isinstance(c, str):
                    size = (cap - remaining - gaps) * f.w / fixed
                    fragments[i] = self.layout(c, size, forced=size)
        if not row and not n.column and n.wrap and not fit:
            lines, line, used = [], [], 0
            for child, part in zip(children, fragments):
                if line and used + gap + part.w > cap:
                    lines.append(line); line, used = [], 0
                if line: used += gap
                used += part.w; line.append((child, part))
            if line: lines.append(line)
            if len(lines) > 1:
                y, widest = 0, 0
                for line in lines:
                    lw = sum(f.w for _, f in line) + gap * (len(line) - 1)
                    lh = max(f.h for _, f in line)
                    widest = max(widest, lw)
                    x = offset(n.justify if n.justify < 3 else 0, cap - lw)
                    extra_gap = 0
                    if n.justify >= 3 and len(line) > 1:
                        extra_gap = (cap - lw) / (len(line) + {3: -1, 4: 1, 5: 0}[n.justify])
                        x = extra_gap * {3: 0, 4: 1, 5: 0.5}[n.justify]
                    for child, part in line:
                        align = getattr(child, "align_self", 0) or n.items
                        box.place(part, x, y + offset(align, lh - part.h))
                        x += part.w + gap + extra_gap
                    y += lh + gap
                self.place_absolutes(box, cap, height)
                return widest, y - gap
        if not row and not n.column:
            total = sum(f.w for f in fragments)
            grow = sum(getattr(c, "grow", 0) for c in children)
            if grow and not fit and total + gaps < cap:
                free = cap - total - gaps
                for i, (child, part) in enumerate(zip(children, fragments)):
                    if not isinstance(child, str) and child.grow:
                        size = part.w + free * child.grow / grow
                        fragments[i] = self.layout(child, size, forced=size)
            if total + gaps > cap and total:
                # Only flex-shrink>0 items shrink, never below their
                # min-content floor (text + padding + margins).
                def floor(child, part):
                    if isinstance(child, str):
                        return part.w
                    text = child.label or ""
                    if not text:
                        stack = list(child.children)
                        parts = []
                        while stack:
                            item = stack.pop()
                            if isinstance(item, str):
                                parts.append(item)
                            else:
                                stack.extend(item.children)
                        text = " ".join(parts).strip()
                    pad = child.padding[1] + child.padding[3] + child.bws[1] + child.bws[3]
                    mar = child.margin[1] + child.margin[3]
                    return max(child.minw, self.measure(self.font(child), text) + pad + mar)
                shrinkable = sum(part.w for child, part in zip(children, fragments)
                                 if not isinstance(child, str) and getattr(child, "shrink", 1) > 0)
                excess = total + gaps - cap
                if shrinkable:
                    for i, (child, part) in enumerate(zip(children, fragments)):
                        if not isinstance(child, str) and getattr(child, "shrink", 1) > 0:
                            cut = excess * part.w / shrinkable
                            size = max(floor(child, part), part.w - cut)
                            if size < part.w:
                                fragments[i] = self.layout(child, size, forced=size)
        if n.column:
            grow = sum(getattr(c, "grow", 0) for c in children)
            h0 = sum(f.h for f in fragments) + gaps
            if grow and height is not None and h0 < height:
                free_h = height - h0
                for i, (child, part) in enumerate(zip(children, fragments)):
                    if not isinstance(child, str) and child.grow:
                        fragments[i] = self.layout(child, cap, n.items != 0,
                                                   forced_h=part.h + free_h * child.grow / grow)
            w = max(f.w for f in fragments)
            h = sum(f.h for f in fragments) + gaps
            free = max(0, (height if height is not None else h) - h)
        else:
            w = sum(f.w for f in fragments) + gaps
            h = max(f.h for f in fragments)
            free = 0 if fit else max(0, cap - w)
        pos = offset(n.justify, free)
        if n.column and n.justify >= 3 and len(fragments) > 1:
            extra = free / (len(fragments) + {3: -1, 4: 1, 5: 0}[n.justify])
            gap += extra
            pos = extra * {3: 0, 4: 1, 5: 0.5}[n.justify]
        if not n.column and n.justify >= 3:
            extra = free / max(1, len(fragments) + {3: -1, 4: 1, 5: 0}[n.justify])
            gap += extra
            pos = extra * {3: 0, 4: 1, 5: 0.5}[n.justify]
        for f in fragments:
            if n.column:
                align = f.node.align_self or n.items
                box.place(f, offset(align, (w if fit else cap) - f.w), pos)
                pos += f.h + gap
            else:
                align = f.node.valign or n.valign if row else (f.node.align_self or n.items)
                cross = (height if height is not None else h) - f.h
                y = cross/2 if align == 1 else offset(align, cross)
                box.place(f, pos, y)
                pos += f.w + gap
        self.place_absolutes(box, cap, height)
        return w, h

    def flow(self, box, cap, fit, height=None):
        n = box.node
        f = self.font(n)
        leading = n.line if n.line >= 0 else f.metrics("linespace")
        line, rows = [], []
        used = y = widest = space = 0

        def flush(blank=0):
            nonlocal line, used, y, widest, space
            h = max((part.h for _, part in line), default=blank)
            if line:
                rows.append((line, used, y, h, n.align))
            widest = max(widest, used)
            y += h
            used = space = 0
            line = []

        def inline(part):
            nonlocal used, space
            self.fragments += 1
            if self.fragments > 100000:
                raise ValueError("Demasiados fragmentos para una sola vista")
            if line and not n.nowrap and used + space + part.w > cap + 0.1:
                flush()
            if line:
                used += space
            space = 0
            line.append((used, part))
            used += part.w

        def word(text):
            start = 0
            while start < len(text):
                limit = min(len(text) - start, 2048)
                end = min(limit, max(1, int(cap / max(n.size, 1)) + 1))
                while end < limit and self.measure(f, text[start:start+end]) < cap:
                    end = min(limit, end*2)
                lo, hi = (end if self.measure(f, text[start:start+end]) <= cap else 1), end
                while lo < hi:
                    mid = (lo + hi + 1)//2
                    if self.measure(f, text[start:start+mid]) <= cap:
                        lo = mid
                    else:
                        hi = mid-1
                piece = text[start:start+lo]
                inline(Fragment(n, self.measure(f, piece), leading, piece))
                start += lo

        for child in n.children:
            if not isinstance(child, str) and (child.gone or child.absolute):
                continue
            if isinstance(child, str):
                if not n.size:
                    continue
                if n.pre:
                    for part in re.split("(\n)", child):
                        if part == "\n":
                            flush(leading)
                        elif part:
                            word(part.expandtabs(8))
                else:
                    for token in re.findall(r"[ \t\r\n\f]+|[^ \t\r\n\f]+", child):
                        if token[0] in " \r\t\n\f":
                            space = self.measure(f, " ")
                        else:
                            word(token)
            elif child.tag == "br":
                flush(child.line if child.line >= 0 else leading)
            else:
                if child.flt != "None" and child.block:
                    # Floats consecutivos comparten fila (cabecera Google:
                    # Gmail/Images + rejilla/Sign in a la derecha).
                    flush()
                    parts, total, tall = [], 0, 0
                    group = [child]
                    # el grupo se completa en el bucle principal vía marca
                    part = self.layout(child, cap, True, parent_h=height)
                    if rows and rows[-1][4] == "Float" + child.flt and abs(rows[-1][2] + rows[-1][3] - y) < 0.1:
                        old_parts, old_w, old_y, old_h, _ = rows.pop()
                        y = old_y
                        parts = old_parts + [(old_w, part)]
                        total = old_w + part.w
                        tall = max(old_h, part.h)
                    else:
                        parts, total, tall = [(0, part)], part.w, part.h
                    rows.append((parts, total, y, tall, "Float" + child.flt))
                    widest = max(widest, total)
                    y += tall
                    continue
                part = self.layout(child, cap, fit or not child.block, parent_h=height)
                if child.block:
                    flush()
                    align = n.align
                    if child.auto_l or child.auto_r:
                        align = "Center" if child.auto_l and child.auto_r else "Right" if child.auto_l else "Left"
                    rows.append(([(0, part)], part.w, y, part.h, align))
                    widest = max(widest, part.w)
                    y += part.h
                else:
                    inline(part)
        flush()
        actual = min(cap, widest) if fit else cap
        for parts, width, top, height, align in rows:
            start = offset(align, actual-width)
            for x, part in parts:
                box.place(part, start+x, top+(height-part.h)/2)
        # Absolutes paint above in-flow content (player overlays).
        self.place_absolutes(box, cap, y)
        return widest, y


def is_button(n):
    return n.tag == "button" or n.kind in ("button", "submit", "reset")


def rounded(canvas, x, y, w, h, radius, fill, border="", width=0, **options):
    r = min(radius, w/2, h/2)
    if r < 1:
        return canvas.create_rectangle(x, y, x+w, y+h, fill=fill, outline=border, width=width, **options)
    import math
    pts = []
    for cx, cy, start in ((x+w-r, y+r, -90), (x+w-r, y+h-r, 0),
                          (x+r, y+h-r, 90), (x+r, y+r, 180)):
        for step in range(9):
            a = math.radians(start + step * 11.25)
            pts += [cx + r * math.cos(a), cy + r * math.sin(a)]
    return canvas.create_polygon(pts, fill=fill, outline=border, width=width, **options)


class Button(tk.Canvas):
    def __init__(self, parent, command, n, w, h, font, fg, bg, backdrop):
        super().__init__(parent, width=w, height=h, background=backdrop, borderwidth=0,
                         highlightthickness=0, takefocus=1, cursor="hand2")
        self.invoke = command
        self.label = n.label
        stroke = blend(n.stroke, bg) if n.bw else ""
        shape = rounded(self, 1, 1, w-2, h-2, n.radius, bg, stroke, n.bw)
        self.create_text(w/2, h/2, text=self.label, font=font, fill=fg)
        self.bind("<ButtonRelease-1>", lambda e: self.invoke() if 0 <= e.x < w and 0 <= e.y < h else None)
        for key in ("<Return>", "<space>"):
            self.bind(key, lambda e: self.invoke())
        for event in ("<Enter>", "<FocusIn>"):
            self.bind(event, lambda e: self.itemconfigure(shape, outline="#5789dc", width=1))
        for event in ("<Leave>", "<FocusOut>"):
            self.bind(event, lambda e: self.itemconfigure(shape, outline=stroke, width=n.bw))


class Painter(Layout):
    def rounded_photo(self, w, h, radius, fill, stroke, bw):
        """Anti-aliased rounded rect via 4x supersampling (Tk polygons
        have jagged edges). Cached per geometry/colour."""
        w, h = round(w), round(h)
        if w < 1 or h < 1 or w * h > 4_000_000:
            return None
        key = (w, h, round(radius, 1), fill, stroke, round(bw, 1))
        cache = getattr(self, "_rounded_cache", None)
        if cache is None:
            cache = self._rounded_cache = {}
        if key in cache:
            return cache[key]
        try:
            from PIL import Image, ImageDraw, ImageTk
            ss = 4
            img = Image.new("RGBA", (w * ss, h * ss), (0, 0, 0, 0))
            draw = ImageDraw.Draw(img)
            r = min(radius, w / 2, h / 2) * ss
            box = [0, 0, w * ss - 1, h * ss - 1]
            fill_rgb = tuple(int(fill[i:i+2], 16) for i in (1, 3, 5)) + (255,)
            if bw and stroke:
                stroke_rgb = tuple(int(stroke[i:i+2], 16) for i in (1, 3, 5)) + (255,)
                draw.rounded_rectangle(box, radius=r, fill=fill_rgb,
                                       outline=stroke_rgb, width=max(1, round(bw * ss)))
            else:
                draw.rounded_rectangle(box, radius=r, fill=fill_rgb)
            img = img.resize((w, h), Image.Resampling.LANCZOS)
            photo = ImageTk.PhotoImage(img)
            self._svg_photos.append(photo)
            cache[key] = photo
            return photo
        except Exception:
            cache[key] = None
            return None

    def render(self, width):
        self._svg_photos = []
        fragment = self.layout(self.page.tree.root, width)
        self.paint(fragment, 0, 0, self.page.bg)
        self.browser.photos = list(self.images.values()) + self._svg_photos
        bounds = self.canvas.bbox("all")
        bottom = max(fragment.h, bounds[3] if bounds else 0)
        self.canvas.configure(scrollregion=(0, 0, width, max(self.canvas.winfo_height(), bottom)))
        return fragment

    def control(self, n, x, y, w, h, fg, bg, backdrop, outline):
        b, c = self.browser, self.canvas
        if n.kind == "hidden" or w < 1 or h < 1:
            return
        if n.tag == "select":
            widget = ttk.Combobox(c, values=[label for label, _, _ in n.choices],
                                  font=self.font(n), state="disabled" if n.kind == "disabled" else "readonly")
            if n.choices:
                widget.initial = max((i for i, choice in enumerate(n.choices) if choice[2]), default=0)
                widget.current(widget.initial)
                widget.options = [value for _, value, _ in n.choices]
                if n.kind != "disabled":
                    b.selects[n.form, n.name] = widget
        elif is_button(n):
            def command():
                if n.kind == "submit":
                    b.submit(n.form, (n.name, n.value))
                elif n.kind == "reset":
                    for (form, key), entry in b.inputs.items():
                        if form == n.form:
                            entry.delete(0, "end")
                            entry.insert(0, entry.initial)
                    for (form, key), selector in b.selects.items():
                        if form == n.form:
                            selector.current(selector.initial)
            widget = Button(c, command, n, w, h, self.font(n), fg, bg, backdrop)
            b.buttons.append(widget)
        else:
            widget = tk.Entry(c, bg=bg, fg=fg, insertbackground=fg, font=self.font(n),
                              bd=0, highlightthickness=0, relief="flat", show="*" if n.kind == "password" else "")
            widget.initial = n.value
            widget.placeholder = "" if n.value else n.label
            if widget.placeholder:
                widget.configure(fg="#757575")
                widget.insert(0, widget.placeholder)
                def _focus_in(e, w=widget):
                    if w.get() == w.placeholder:
                        w.delete(0, "end")
                        w.configure(fg=fg)
                def _focus_out(e, w=widget):
                    if not w.get():
                        w.configure(fg="#757575")
                        w.insert(0, w.placeholder)
                widget.bind("<FocusIn>", _focus_in, add="+")
                widget.bind("<FocusOut>", _focus_out, add="+")
            else:
                widget.insert(0, n.value)
            if n.kind == "disabled":
                widget.configure(state="disabled")
            else:
                b.inputs[n.form, n.name] = widget
                widget.bind("<Return>", lambda e: b.submit(n.form))
                if outline:
                    stroke = blend(n.stroke, bg) if n.bw else ""
                    widget.bind("<FocusIn>", lambda e: c.itemconfigure(outline, outline=stroke, width=n.bw))
                    widget.bind("<FocusOut>", lambda e: c.itemconfigure(outline, outline=stroke, width=n.bw))
            x += n.padding[3] + n.bws[3]
            w = max(1, w - n.padding[1] - n.padding[3] - n.bws[1] - n.bws[3])
            y += n.bws[0] + 1
            h = max(1, h - n.bws[0] - n.bws[2] - 2)
        c.create_window(x, y, width=round(w), height=round(h), window=widget, anchor="nw")

    def paint(self, box, x, y, backdrop, link=""):
        n, c = box.node, self.canvas
        x, y = x+box.x, y+box.y
        if box.text is None:
            x += n.translate[0] + box.w * n.translate_pct[0] / 100
            y += n.translate[1] + box.h * n.translate_pct[1] / 100
        fg = blend(n.fg, backdrop)
        if box.text is not None:
            if box.h and n.fg[:2] != "00":
                item = c.create_text(x, y+box.h/2, text=box.text, font=self.font(n),
                                     fill=fg, anchor="w", tags="text")
                if link:
                    self.browser.link_items[item] = link
            return
        mt, mr, mb, ml = n.margin
        left, top = x+ml, y+mt
        w, h = box.w-ml-mr, box.h-mt-mb
        x, y = x+box.left, y+box.top
        bg = blend(n.bg, backdrop)
        fg = blend(n.fg, bg)
        outline = None
        control = n.tag in ("input", "textarea", "button", "select")
        if n.shadow_color[:2] != "00" and w > 0 and h > 0:
            dx, dy, blur = n.shadow
            # Soft shadow: layered expanded rounded rects with fading
            # alpha instead of one hard offset copy (Tk has no alpha,
            # so each layer is pre-blended against the backdrop).
            steps = max(1, min(8, round(blur)))
            alpha = int(n.shadow_color[:2], 16)
            for i in range(steps, 0, -1):
                a = max(1, round(alpha * (steps - i + 1) / (steps * (steps + 1) / 2)))
                layer = "%02x%s" % (a, n.shadow_color[2:])
                colour = blend(layer, backdrop)
                photo = self.rounded_photo(w+2*i, h+2*i, n.radius+i, colour, "", 0) \
                    if n.radius >= 1 else None
                if photo is not None:
                    c.create_image(left+dx-i, top+dy-i, image=photo, anchor="nw")
                else:
                    rounded(c, left+dx-i, top+dy-i, w+2*i, h+2*i,
                            n.radius+i, colour)
        if w > 0 and h > 0 and not (control and is_button(n) and not box.children) and (n.bg[:2] != "00" or n.bw):
            stroke = blend(n.stroke, bg) if n.bw else ""
            photo = None
            if n.radius >= 1 and not control:
                photo = self.rounded_photo(w, h, n.radius, bg, stroke, n.bw)
            if photo is not None:
                outline = c.create_image(left, top, image=photo, anchor="nw")
            else:
                outline = rounded(c, left+n.bw/2, top+n.bw/2, w-n.bw, h-n.bw,
                                  n.radius, bg, stroke, n.bw)
        if n.bg_image and box.cw > 0 and box.ch > 0:
            from urllib.parse import urljoin
            url = urljoin(self.page.url, n.bg_image)
            image = self.photo(type("N", (), {"url": url})())
            if image:
                if abs(image.width()-box.cw) > 1 or abs(image.height()-box.ch) > 1:
                    image = self.resize(type("N", (), {"url": url})(), image, round(box.cw), round(box.ch))
                c.create_image(x+box.cw/2, y+box.ch/2, image=image, tags="image")
        if control and not (is_button(n) and box.children):
            self.control(n, left, top, w, h, fg, bg, backdrop, outline)
        elif n.tag == "svg":
            vx, vy, vw, vh = n.view
            scale = min(box.cw/max(vw, 0.001), box.ch/max(vh, 0.001))
            tx, ty = x+(box.cw-vw*scale)/2-vx*scale, y+(box.ch-vh*scale)/2-vy*scale
            groups = []
            for fill, group in n.paths:
                shapes = [[(ty if i % 2 else tx) + v*scale for i, v in enumerate(coords)]
                          for coords in group if len(coords) >= 6]
                if shapes:
                    groups.append((blend(fill or n.fill, bg), shapes))
            # Rasterise every path supersampled 4x and downscale, so
            # edges are anti-aliased like a real browser instead of
            # Tk's jagged polygons. Even-odd: subpaths of one path
            # punch holes (the "o" in a logo) via XOR masks.
            try:
                from PIL import Image, ImageDraw, ImageTk
                xs = [v for _, shapes in groups for sh in shapes for v in sh[0::2]]
                ys = [v for _, shapes in groups for sh in shapes for v in sh[1::2]]
                x0, y0 = int(min(xs)), int(min(ys))
                w = max(1, int(max(xs)) - x0 + 1); h = max(1, int(max(ys)) - y0 + 1)
                if w * h > 4_000_000:
                    raise ValueError("svg too large to rasterise")
                ss = 4
                img = Image.new("RGBA", (w * ss, h * ss), (0, 0, 0, 0))
                for colour, shapes in groups:
                    mask = Image.new("L", (w * ss, h * ss), 0)
                    for sh in shapes:
                        layer = Image.new("L", (w * ss, h * ss), 0)
                        ImageDraw.Draw(layer).polygon(
                            [((sh[i] - x0) * ss, (sh[i+1] - y0) * ss)
                             for i in range(0, len(sh), 2)], fill=255)
                        mask = Image.frombytes("L", mask.size, bytes(
                            a ^ b for a, b in zip(mask.tobytes(), layer.tobytes())))
                    rgb = tuple(int(colour[i:i+2], 16) for i in (1, 3, 5))
                    solid = Image.new("RGBA", mask.size, rgb + (255,))
                    solid.putalpha(mask)
                    img = Image.alpha_composite(img, solid)
                img = img.resize((w, h), Image.Resampling.LANCZOS)
                photo = ImageTk.PhotoImage(img)
                self._svg_photos.append(photo)
                c.create_image(x0, y0, image=photo, anchor="nw", tags="svg")
            except Exception:
                for colour, shapes in groups:
                    for sh in shapes:
                        c.create_polygon(sh, fill=colour, outline="", tags="svg")
        elif n.tag == "video":
            self.paint_video(n, x, y, box)
        elif n.tag == "img":
            image = self.photo(n)
            if image and box.cw > 0 and box.ch > 0:
                if abs(image.width()-box.cw) > 1 or abs(image.height()-box.ch) > 1:
                    image = self.resize(n, image, round(box.cw), round(box.ch))
                if n.radius >= 1:
                    try:
                        from PIL import Image, ImageDraw, ImageTk
                        w, h = round(box.cw), round(box.ch)
                        key = (n.url, w, h, round(n.radius, 1))
                        clipped = self.images.get(key)
                        if clipped is None:
                            ss = 4
                            mask = Image.new("L", (w*ss, h*ss), 0)
                            ImageDraw.Draw(mask).rounded_rectangle(
                                (0, 0, w*ss-1, h*ss-1),
                                radius=min(n.radius, w/2, h/2)*ss, fill=255)
                            mask = mask.resize((w, h), Image.Resampling.LANCZOS)
                            from io import BytesIO
                            with Image.open(BytesIO(self.page.images[n.url])) as src:
                                rgba = src.convert("RGBA").resize(
                                    (w, h), Image.Resampling.LANCZOS)
                            rgba.putalpha(mask)
                            clipped = ImageTk.PhotoImage(rgba, master=self.canvas)
                            self.images[key] = clipped
                        image = clipped
                    except Exception:
                        pass
                c.create_image(x+box.cw/2, y+box.ch/2, image=image, tags="image")
            elif n.label:
                c.create_text(x+box.cw/2, y+box.ch/2, text=n.label, font=self.font(n), fill=fg)
        elif n.tag == "li":
            c.create_text(x-11, y+n.size/2, text="\u2022", fill=fg, font=self.font(n))
        dest = n.url if n.tag == "a" else link
        for child in box.children:
            if n.overflow and box.ch and child.y > box.ch:
                continue
            self.paint(child, x, y, bg, dest)
        if n.tag == "a" and n.url and w and h:
            self.browser.links.append((left, top, left+w, top+h, n.url))

    def paint_video(self, n, x, y, box):
        """Native controls over the real frame (or poster).

        Play/pause, a seekable progress bar and elapsed/total time
        are drawn by the host, like a browser's built-in controls.
        When the page gave no playable source, the exact blocked
        reason the engine recorded is shown over the poster instead
        of pretending the video can play.
        """
        from video_player import fmt_time
        c = self.canvas
        w, h = max(1, round(box.cw)), max(1, round(box.ch))
        c.create_rectangle(x, y, x + w, y + h, fill="#000000", outline="")
        player = self.browser.player_for(n) if getattr(n, "media", "") else None
        image_item = None
        poster = self.photo(n)
        if poster is not None:
            if abs(poster.width() - w) > 1 or abs(poster.height() - h) > 1:
                poster = self.resize(n, poster, w, h)
            image_item = c.create_image(x + w / 2, y + h / 2, image=poster, tags="image")
        flags = n.kind.split()
        duration = None
        try:
            duration = float(n.value) if n.value else None
        except ValueError:
            duration = None
        if player is not None and player.duration:
            duration = player.duration
        blocked = n.name if not getattr(n, "media", "") else ""
        if player is not None and player.error:
            blocked = player.error
        bar_h = 38 if "controls" in flags or blocked else 0
        view = {"player": player, "image": image_item, "x": x, "y": y,
                "w": w, "h": h, "bar_h": bar_h, "duration": duration,
                "frame_at": -1.0, "photo": None}
        if blocked:
            msg_y = y + h - bar_h - 30
            c.create_rectangle(x, msg_y, x + w, y + h - bar_h,
                               fill="#000000", outline="")
            c.create_text(x + 12, msg_y + 15, text=blocked[:110],
                          fill="#ffffff", anchor="w",
                          font=("sans-serif", 12), tags="video-blocked")
            # Big centre play affordance, as on the site; clicking
            # it cannot play (no source) and the reason stays shown.
            cx, cy, r = x + w / 2, y + (h - bar_h) / 2, 34
            c.create_rectangle(cx - 52, cy - r, cx + 52, cy + r,
                               fill="#ff0000", outline="", tags="video-play")
            c.create_text(cx + 3, cy, text="\u25b6", fill="#ffffff",
                          font=("sans-serif", 26), tags="video-play")
        if bar_h:
            by = y + h - bar_h
            c.create_rectangle(x, by, x + w, y + h, fill="#000000", outline="")
            play_item = c.create_text(
                x + 24, by + bar_h / 2,
                text="\u275a\u275a" if player is not None and player.playing else "\u25b6",
                fill="#ffffff", font=("sans-serif", 15), tags="video-toggle")
            track_x1, track_x2 = x + 52, x + w - 118
            track_y = by + bar_h / 2
            c.create_rectangle(track_x1, track_y - 2, track_x2, track_y + 2,
                               fill="#606060", outline="")
            progress_item = c.create_rectangle(
                track_x1, track_y - 2, track_x1, track_y + 2,
                fill="#ff0000", outline="")
            time_item = c.create_text(
                x + w - 10, by + bar_h / 2,
                text=f"{fmt_time(player.position if player else 0)} / {fmt_time(duration)}",
                fill="#ffffff", anchor="e", font=("sans-serif", 12),
                tags="video-time")
            view.update(play=play_item, progress=progress_item, time=time_item,
                        track=(track_x1, track_x2, track_y))
            self.browser.video_hits.append((x, by, x + 48, y + h, "toggle", view))
            self.browser.video_hits.append(
                (track_x1, by, track_x2, y + h, "seek", view))
        self.browser.video_hits.append((x, y, x + w, y + h - bar_h, "toggle", view))
        self.browser.video_views.append(view)
        if player is not None and "autoplay" in flags and "muted" in flags \
                and not player.playing and player.frame is None and not player.ended:
            player.play(size=(w, h - bar_h))
        self.browser.refresh_video(view)

    def resize(self, n, image, w, h):
        key = (n.url, w, h)
        if key in self.images:
            return self.images[key]
        try:
            from io import BytesIO
            from PIL import Image, ImageTk
            if 0 < w <= 3000 and 0 < h <= 3000 and w*h <= 4_000_000:
                with Image.open(BytesIO(self.page.images[n.url])) as source:
                    scaled = source.resize((w, h), Image.Resampling.LANCZOS)
                    self.images[key] = ImageTk.PhotoImage(scaled, master=self.canvas)
                    return self.images[key]
        except (ImportError, ValueError, OSError, AttributeError):
            pass
        factor = max(1, round(max(image.width()/max(w, 1), image.height()/max(h, 1))))
        self.images[key] = image.subsample(factor)
        return self.images[key]
