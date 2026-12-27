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
            self.minh = 0
            self.nowrap = False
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
        self.paths = [numbers(poly) for poly in p[24].split(";") if poly]

    @property
    def block(self):
        return self.display in ("Block", "Flex", "Row", "Table", "Cell")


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
            if node.tag == "img" and node.url:
                self.images[node.url] = None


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

    def layout(self, n, available, shrink=False, forced=None):
        """Resolve the content width before measuring descendants and height after."""
        self.boxes += 1
        if self.boxes > 75000:
            raise ValueError("Demasiadas cajas en una vista")
        mt, mr, mb, ml = n.margin
        pt, pr, pb, pl = (x + n.bw for x in n.padding)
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
        height = None if n.h < 0 else max(0, n.h - (dy if n.border_box else 0))
        cap = extent if width is None else width
        fit = width is None and (shrink or not n.block or n.flt != "None")
        box = Fragment(n)
        if n.tag in ("input", "textarea", "button", "select"):
            f = self.font(n)
            intrinsic = self.measure(f, n.label or n.value) if is_button(n) else 150
            natural_h = f.metrics("linespace")
            if n.tag == "select":
                intrinsic = max((self.measure(f, caption) for caption, _, _ in n.choices), default=0) + 32
                natural_h = max(18, natural_h)
            if n.tag == "textarea":
                natural_h *= 2
        elif n.tag in ("img", "svg"):
            photo = self.photo(n) if n.tag == "img" else None
            if photo:
                iw, ih = photo.width(), photo.height()
            elif n.tag == "svg":
                iw, ih = n.view[2:]
            else:
                iw = self.measure(self.font(n), n.label)
                ih = self.font(n).metrics("linespace") if n.label else 0
            intrinsic = iw if height is None or not ih else height * iw / ih
            natural_h = (min(cap, intrinsic) if width is None else width)*ih/iw if iw else ih
        elif n.display in ("Flex", "InlineFlex", "Row"):
            intrinsic, natural_h = self.flex(box, cap, height, fit)
        else:
            intrinsic, natural_h = self.flow(box, cap, fit)
        if width is None:
            width = min(extent, intrinsic) if fit else extent
        minimum = max(0, n.minw - (dx if n.border_box else 0))
        box.cw = min(extent, max(width, minimum))
        box.ch = natural_h if height is None else height
        if n.minh > 0:
            box.ch = max(box.ch, n.minh - (dy if n.border_box else 0))
        box.left, box.top = ml + pl, mt + pt
        box.w = max(0, box.cw + dx + ml + mr)
        box.h = max(0, box.ch + dy + mt + mb)
        return box

    def flex(self, box, cap, height, fit):
        n = box.node
        row = n.display == "Row"
        children = [c for c in n.children if not isinstance(c, str) or c.strip()]
        fragments = []
        for c in children:
            if isinstance(c, str):
                f = self.font(n)
                fragments.append(Fragment(n, self.measure(f, c.strip()), f.metrics("linespace"), c.strip()))
            elif row and c.wp >= 0:
                fragments.append(None)
            else:
                fragments.append(self.layout(c, cap, not n.column or n.items != 0))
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
        if not row and not n.column:
            total = sum(f.w for f in fragments)
            if total + gaps > cap and total:
                factor = max(0, cap - gaps) / total
                for i, (child, part) in enumerate(zip(children, fragments)):
                    if not isinstance(child, str):
                        size = max(child.minw, part.w * factor)
                        fragments[i] = self.layout(child, size, forced=size)
        if n.column:
            w = max(f.w for f in fragments)
            h = sum(f.h for f in fragments) + gaps
            free = max(0, (height if height is not None else h) - h)
        else:
            w = sum(f.w for f in fragments) + gaps
            h = max(f.h for f in fragments)
            free = 0 if fit else max(0, cap - w)
        pos = offset(n.justify, free)
        if n.justify >= 3:
            extra = free / max(1, len(fragments) + {3: -1, 4: 1, 5: 0}[n.justify])
            gap += extra
            pos = extra * {3: 0, 4: 1, 5: 0.5}[n.justify]
        for f in fragments:
            if n.column:
                box.place(f, offset(n.items, (w if fit else cap) - f.w), pos)
                pos += f.h + gap
            else:
                align = f.node.valign or n.valign if row else n.items
                cross = (height if height is not None else h) - f.h
                y = cross/2 if align == 1 else offset(align, cross)
                box.place(f, pos, y)
                pos += f.w + gap
        return w, h

    def flow(self, box, cap, fit):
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
                    part = self.layout(child, cap, True)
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
                part = self.layout(child, cap, fit or not child.block)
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
    def render(self, width):
        fragment = self.layout(self.page.tree.root, width)
        self.paint(fragment, 0, 0, self.page.bg)
        self.browser.photos = list(self.images.values())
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
            x += n.padding[3] + n.bw
            w = max(1, w - n.padding[1] - n.padding[3] - 2*n.bw)
            y += n.bw + 1
            h = max(1, h - 2*n.bw - 2)
        c.create_window(x, y, width=round(w), height=round(h), window=widget, anchor="nw")

    def paint(self, box, x, y, backdrop, link=""):
        n, c = box.node, self.canvas
        x, y = x+box.x, y+box.y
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
        if w > 0 and h > 0 and not (control and is_button(n)) and (n.bg[:2] != "00" or n.bw or control):
            stroke = blend(n.stroke, bg) if n.bw else ""
            outline = rounded(c, left+n.bw/2, top+n.bw/2, w-n.bw, h-n.bw,
                              n.radius, bg, stroke, n.bw)
        if control:
            self.control(n, left, top, w, h, fg, bg, backdrop, outline)
        elif n.tag == "svg":
            vx, vy, vw, vh = n.view
            scale = min(box.cw/max(vw, 0.001), box.ch/max(vh, 0.001))
            tx, ty = x+(box.cw-vw*scale)/2-vx*scale, y+(box.ch-vh*scale)/2-vy*scale
            for coords in n.paths:
                if len(coords) >= 6:
                    points = [(ty if i % 2 else tx) + v*scale for i, v in enumerate(coords)]
                    c.create_polygon(points, fill=blend(n.fill, bg), outline="", tags="svg")
        elif n.tag == "img":
            image = self.photo(n)
            if image and box.cw > 0 and box.ch > 0:
                if abs(image.width()-box.cw) > 1 or abs(image.height()-box.ch) > 1:
                    image = self.resize(n, image, round(box.cw), round(box.ch))
                c.create_image(x+box.cw/2, y+box.ch/2, image=image, tags="image")
            elif n.label:
                c.create_text(x+box.cw/2, y+box.ch/2, text=n.label, font=self.font(n), fill=fg)
        elif n.tag == "li":
            c.create_text(x-11, y+n.size/2, text="\u2022", fill=fg, font=self.font(n))
        dest = n.url if n.tag == "a" else link
        for child in box.children:
            self.paint(child, x, y, bg, dest)
        if n.tag == "a" and n.url and w and h:
            self.browser.links.append((left, top, left+w, top+h, n.url))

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
