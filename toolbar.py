"""Desktop navigation controls, drawn in Tk without platform-specific assets."""
import tkinter as tk
from tkinter import font


WHITE = "#ffffff"
INK = "#20324b"
BLUE = "#2459d3"
MUTED = "#53657e"
LINE = "#dbe3ee"
FIELD = "#f3f6fb"


def _icon(canvas, glyph, size, color):
    """Draw a glyph in a 36-unit square."""
    scale = size / 36

    def coords(*values):
        return [v * scale for v in values]

    def stroke(*points):
        canvas.create_line(*coords(*points), fill=color, width=2 * scale,
                           capstyle="round", joinstyle="round")

    if glyph in ("back", "forward", "go"):
        start, end, elbow = (26, 10, 17) if glyph == "back" else (10, 26, 19)
        stroke(start, 18, end, 18)
        stroke(elbow, 11, end, 18, elbow, 25)
    elif glyph == "reload":
        canvas.create_arc(*coords(10, 10, 26, 26), start=30, extent=311,
                          style="arc", outline=color, width=2 * scale)
        stroke(20, 14, 25, 14, 25, 9)
    elif glyph == "home":
        stroke(9, 17, 18, 9, 27, 17)
        stroke(11, 16, 11, 26, 16, 26, 16, 20, 20, 20, 20, 26, 25, 26, 25, 16)
    elif glyph == "globe":
        for left in (9, 14):
            canvas.create_oval(*coords(left, 9, 36 - left, 27),
                               outline=color, width=1.5 * scale)
        stroke(10, 18, 26, 18)
    elif glyph == "orbit":
        canvas.create_oval(*coords(6, 6, 30, 30), fill=BLUE, outline="")
        canvas.create_oval(*coords(12, 9, 25, 22), fill="#467dfa", outline="")
        orbit = coords(5, 18, 0, 29, 15, 25, 30, 13, 35, 6, 29, 7)
        for width, tint in ((4.5, WHITE), (2, "#56b6ff")):
            canvas.create_line(*orbit, smooth=True, width=width * scale,
                               fill=tint, capstyle="round")
        canvas.create_oval(*coords(27, 5, 32, 10), fill=INK, outline="")


def _button(parent, glyph, label, command, size, hint):
    primary = glyph == "go"
    button = tk.Canvas(parent, name=glyph, width=size, height=size, bg=WHITE,
                       highlightthickness=0, bd=0, cursor="hand2", takefocus=True)
    ring = button.create_oval(1, 1, size - 1, size - 1, width=2, outline="")
    face = button.create_oval(4, 4, size - 4, size - 4, outline="",
                              fill=BLUE if primary else WHITE)
    _icon(button, glyph, size, WHITE if primary else INK)

    def hover(active):
        normal, hot = (BLUE, "#1744b3") if primary else (WHITE, "#e6eefb")
        button.itemconfigure(face, fill=hot if active else normal)
        if active:
            hint.configure(text=label)
            hint.place(x=0, y=0, relwidth=1, relheight=1)
            hint.lift()
        else:
            hint.place_forget()

    def invoke(event):
        hint.place_forget()
        command()
        return "break"

    def release(event):
        inside = 0 <= event.x < size and 0 <= event.y < size
        hover(inside)
        if inside:
            invoke(event)

    button.bind("<Enter>", lambda e: hover(True))
    button.bind("<Leave>", lambda e: hover(False))
    button.bind("<FocusIn>", lambda e: button.itemconfigure(ring, outline=BLUE))
    button.bind("<FocusOut>", lambda e: button.itemconfigure(ring, outline=""))
    button.bind("<ButtonPress-1>", lambda e: button.itemconfigure(
        face, fill="#103582" if primary else "#cdddf9"))
    button.bind("<ButtonRelease-1>", release)
    button.bind("<space>", invoke)
    button.bind("<Return>", invoke)
    return button


def build(browser, home):
    """Pack above and below the future page viewport."""
    root = browser.root
    aqua = root.tk.call("tk", "windowingsystem") == "aqua"
    native = font.nametofont("TkDefaultFont", root=root)
    family = native.actual("family")
    scale = max(1, min(2, native.metrics("linespace") / 17))

    def px(value):
        return round(value * scale)

    browser.address = tk.StringVar(master=root)
    browser.status = tk.StringVar(master=root)
    bar = tk.Frame(root, name="toolbar", bg=WHITE, padx=px(14), pady=px(8))
    bar.pack(fill="x")
    tk.Frame(root, height=1, bg=LINE).pack(fill="x")
    status = tk.Frame(root, name="status", bg=FIELD)
    status.pack(side="bottom", fill="x")
    tk.Frame(root, height=1, bg=LINE).pack(side="bottom", fill="x")
    styles = dict(anchor="w", padx=px(15), pady=px(4), font=(family, -px(12)),
                  bd=0, bg=FIELD, fg=MUTED)
    tk.Label(status, textvariable=browser.status, **styles).pack(fill="x")
    hint = tk.Label(status, **styles)

    size = px(36)
    identity = tk.Frame(bar, bg=WHITE)
    identity.pack(side="left")
    logo = tk.Canvas(identity, width=size, height=size, bg=WHITE, highlightthickness=0)
    logo.pack(side="left")
    _icon(logo, "orbit", size, BLUE)
    brand = tk.Label(identity, text="ASTEROID", font=(family, -px(14), "bold"),
                     fg=INK, bg=WHITE)
    brand.pack(side="left", padx=(px(4), px(14)))
    divider = tk.Frame(identity, width=1, height=px(22), bg=LINE)
    divider.pack(side="left", padx=(0, px(8)))

    for glyph, label, action in (
        ("back", "Atrás", lambda: browser.step(-1)),
        ("forward", "Adelante", lambda: browser.step(1)),
        ("reload", "Recargar (F5)", browser.reload),
        ("home", "Inicio", lambda: browser.go(home)),
    ):
        _button(bar, glyph, label, action, size, hint).pack(side="left")

    def fit_brand(event):
        if event.width < px(575):
            identity.pack_forget()
        elif not identity.winfo_manager():
            identity.pack(side="left", before=bar.children["back"])

    bar.bind("<Configure>", fit_brand)

    height = px(40)
    field = tk.Canvas(bar, bg=WHITE, width=1, height=height, highlightthickness=0)
    _button(bar, "go", "Ir (Enter)", browser.navigate, size, hint).pack(side="right")
    field.pack(side="left", expand=True, fill="x", padx=(px(12), px(6)))
    globe = tk.Canvas(field, bg=FIELD, width=size, height=size, highlightthickness=0)
    _icon(globe, "globe", size, MUTED)
    entry = tk.Entry(field, name="address", textvariable=browser.address, width=1,
                     highlightthickness=0, bd=0, relief="flat", fg=INK, bg=FIELD,
                     insertbackground=BLUE, selectbackground=BLUE, selectforeground=WHITE,
                     font=(family, -px(15)))

    def outline(event):
        if field.winfo_width() < px(165):
            globe.place_forget()
            inset = px(16)
        else:
            globe.place(x=px(6), rely=0.5, anchor="w")
            inset = px(44)
        entry.place(x=inset, rely=0.5, relwidth=1, width=-inset-px(16), anchor="w")
        focused = root.focus_get() == entry
        fill = WHITE if focused else FIELD
        entry.configure(bg=fill)
        globe.configure(bg=fill)
        field.delete("frame")
        w, h, r = field.winfo_width() - 2, height - 2, height // 2
        field.create_polygon(r, 2, w-r, 2, w, 2, w, r, w, h, w-r, h, r, h,
                             2, h, 2, r, 2, 2, smooth=True, fill=fill, tags="frame",
                             outline=BLUE if focused else LINE, width=2 if focused else 1)

    def select_address(event):
        entry.focus_set()
        entry.select_range(0, "end")
        return "break"

    field.bind("<Configure>", outline)
    field.bind("<Button-1>", select_address)
    globe.bind("<Button-1>", select_address)
    entry.bind("<FocusIn>", outline)
    entry.bind("<FocusOut>", outline)
    entry.bind("<Return>", lambda e: browser.navigate())
    root.bind("<Control-l>", select_address)
    root.bind("<F6>", select_address)
    root.bind("<F5>", lambda e: browser.reload())
    if aqua:
        root.bind("<Command-l>", select_address)
        root.bind("<Command-r>", lambda e: browser.reload())
