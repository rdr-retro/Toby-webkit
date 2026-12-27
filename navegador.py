"""Native desktop host. Rust provides all HTML, CSS and JavaScript processing."""
import argparse
import time
from http.cookiejar import Cookie, MozillaCookieJar
from email.utils import parsedate_to_datetime
import os
import subprocess
import tempfile
import tkinter as tk
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from tkinter import ttk, font as tkfont
from urllib.parse import urlsplit, urljoin, urlencode, parse_qs

ROOT = Path(__file__).resolve().parent
ENGINE = ROOT / "target/debug" / ("asteroid-web.exe" if os.name == "nt" else "asteroid-web")
FLAGS = getattr(subprocess, "CREATE_NO_WINDOW", 0)
HOME = "https://www.google.com/"
ACCENT = "#2553be"
PAD_X = 14
LINE_GAP = 6


def decode(s):
    return bytes.fromhex(s).decode("utf-8").replace("\x00", "\ufffd")


def valid(url):
    u = urlsplit(url)
    return (u.scheme in ("https", "http") and u.hostname and not u.username
            and not u.password and not any(ord(c) < 32 for c in url) and "\\" not in url)


def transfer(url, jar, body=None, image=False):
    if not valid(url):
        raise ValueError("Solo se admiten direcciones HTTP y HTTPS")
    cmd = ["curl", "-q", "-gsSL", "--proto", "=https,http", "--max-redirs", "8",
           "--max-time", "6" if image else "25", "--max-filesize", "2000000" if image else "8000000",
           "-A", "asteroid-rust", "-b", str(jar), "-c", str(jar),
           "-w", "\n%{http_code}\n%{url_effective}\n%{content_type}"]
    if body is not None:
        cmd += ["--data-binary", "@-"]
    result = subprocess.run(cmd + ["--", url], input=body, capture_output=True, creationflags=FLAGS)
    if result.returncode:
        raise IOError(result.stderr.decode(errors="replace")[:200])
    raw, status, target, mime = result.stdout.rsplit(b"\n", 3)
    target = target.decode()
    if not valid(target):
        raise ValueError("Destino no válido")
    return raw, status.decode(), target, mime.decode(errors="replace")


class Block:
    __slots__ = ("start", "end", "bg", "align", "margin", "padding",
                 "border_w", "border_color", "border_style", "width", "height", "display", "flt")
    def __init__(self, start, end, bg, align, margin, padding,
                 border_w, border_color, border_style, width, height, display, flt):
        self.start = start
        self.end = end
        self.bg = bg
        self.align = align
        self.margin = list(margin)
        self.padding = list(padding)
        self.border_w = border_w
        self.border_color = border_color
        self.border_style = border_style
        self.width = width
        self.height = height
        self.display = display
        self.flt = flt


class Page:
    def __init__(self, raw, status, url, mime):
        self.url, self.status = url, status
        self.runs, self.links, self.forms = [], [], []
        self.widgets, self.images = {}, {}
        self.blocks = []
        self.navigation, self.cookies, self.script_log = None, [], []
        data = subprocess.run([str(ENGINE), "--paint", url, mime], input=raw,
                              capture_output=True, check=True, timeout=15, creationflags=FLAGS)
        for line in data.stdout.decode("ascii").splitlines():
            kind, *p = line.split("\t")
            if kind == "page":
                self.title, self.bg, self.text = decode(p[0]), "#" + p[1], decode(p[2])
            elif kind == "scripts":
                self.scripts = "/".join(p)
            elif kind == "script-log":
                self.script_log.append(p[0])
            elif kind == "navigate":
                self.navigation = decode(p[0])
            elif kind == "cookie":
                self.cookies.append(decode(p[0]))
            elif kind == "run":
                self.runs.append((int(p[0]), int(p[1]), *p[2:]))
            elif kind == "block":
                self.blocks.append(Block(
                    int(p[0]), int(p[1]), p[2], p[3],
                    [float(p[4]), float(p[5]), float(p[6]), float(p[7])],
                    [float(p[8]), float(p[9]), float(p[10]), float(p[11])],
                    float(p[12]), p[13], bool(int(p[14])),
                    float(p[15]) if p[15] != "-1" else None,
                    float(p[16]) if p[16] != "-1" else None,
                    p[17], p[18]
                ))
            elif kind == "form":
                self.forms.append((p[0] == "1", decode(p[1]), []))
            elif kind == "field":
                self.forms[int(p[0])][2].append((decode(p[1]), decode(p[2])))
            elif kind == "widget":
                self.widgets[int(p[0])] = (p[1], int(p[2]), decode(p[3]), decode(p[4]))
            elif kind == "link":
                self.links.append((int(p[0]), int(p[1]), decode(p[2])))

    def request(self, index, entries, button):
        post, action, fields = self.forms[index]
        if not valid(action):
            raise ValueError("Acción de formulario no admitida")
        params = [(k, entries.get(k, v)) for k, v in fields]
        if button and button[0]:
            params.append(button)
        encoded = urlencode(params)
        if post:
            if urlsplit(action)[:2] != urlsplit(self.url)[:2] or not action.startswith("https://"):
                raise ValueError("POST requiere el mismo origen HTTPS")
            return action, encoded.encode("ascii")
        return urlsplit(action)._replace(query=encoded, fragment="").geturl(), None


def commit_cookies(page, path):
    """Only update host-bound HTTPS cookies in this temporary profile."""
    origin = urlsplit(page.url)
    host = origin.hostname
    if not page.cookies or origin.scheme != "https" or not host:
        return
    jar = MozillaCookieJar(str(path))
    if path.exists():
        jar.load(ignore_discard=True)
    for assignment in page.cookies:
        parts = [s.strip() for s in assignment.split(";")]
        name, _, value = parts[0].partition("=")
        attrs = {k.lower(): v for k, _, v in (s.partition("=") for s in parts[1:])}
        if not name or not name.isascii() or not all(c.isalnum() or c in "_-." for c in name):
            continue
        if not all(32 < ord(c) < 127 and c not in '"\\,' for c in value) or "httponly" in attrs:
            continue
        domain = attrs.get("domain", host).lstrip(".").lower()
        if domain != host and not host.endswith("." + domain):
            continue
        if any(c.name == name and c.has_nonstandard_attr("HTTPOnly") for c in jar):
            continue
        if name.startswith("__Host-") and ("domain" in attrs or attrs.get("path") != "/"):
            continue
        cookie_path = attrs.get("path", "")
        if not cookie_path.startswith("/"):
            cookie_path = origin.path.rpartition("/")[0] or "/"
        expiry = None
        try:
            if "max-age" in attrs:
                expiry = int(time.time()) + int(attrs["max-age"])
            elif "expires" in attrs:
                expiry = int(parsedate_to_datetime(attrs["expires"]).timestamp())
        except (ValueError, TypeError, OverflowError):
            continue
        if expiry is not None and expiry <= time.time():
            try:
                jar.clear(host, cookie_path, name)
            except KeyError:
                pass
            continue
        jar.set_cookie(Cookie(0, name, value, None, False, host, False, False, cookie_path,
                              True, True, expiry, True, None, None, {}))
    jar.save(ignore_discard=True)
    page.cookies.clear()


def load(url, jar, body=None):
    for hop in range(4):
        page = Page(*transfer(url, jar, body))
        commit_cookies(page, jar)
        dest = page.navigation
        if not dest or not valid(dest) or urlsplit(dest)[:2] != urlsplit(page.url)[:2]:
            break
        url, body = dest, None
    for kind, _, _, src in page.widgets.values():
        if kind != "image" or src in page.images or len(page.images) >= 6:
            continue
        if urlsplit(src)[:2] != urlsplit(page.url)[:2]:
            continue
        try:
            raw, _, _, _ = transfer(src, jar, image=True)
            if raw.startswith(b"\x89PNG\r\n\x1a\n"):
                w, h = int.from_bytes(raw[16:20], "big"), int.from_bytes(raw[20:24], "big")
                if 0 < w <= 1600 and 0 < h <= 1600:
                    page.images[src] = raw
        except (OSError, ValueError):
            pass
    return page


def search_state(page):
    host = urlsplit(page.url).hostname
    if host == "consent.google.com":
        return "CONSENTIMIENTO"
    if host not in ("www.google.com", "google.com"):
        return "OTRA PAGINA"
    for _, _, target in page.links:
        link = urlsplit(target)
        if link.path == "/httpservice/retry/enablejs":
            return "REQUIERE JAVASCRIPT"
        if link.path == "/url":
            args = parse_qs(link.query)
            link = urlsplit((args.get("q") or args.get("url") or [""])[0])
        if link.hostname in ("www.rust-lang.org", "rust-lang.org", "doc.rust-lang.org"):
            return "RESULTADO RUST VERIFICADO"
    return "SIN RESULTADO VERIFICADO"


def hex_to_rgb(hexstr):
    hexstr = hexstr.lstrip("#")
    if len(hexstr) == 3:
        hexstr = "".join(c + c for c in hexstr)
    return tuple(int(hexstr[i:i + 2], 16) for i in (0, 2, 4))


def rgb_to_hex(rgb):
    return "#{:02x}{:02x}{:02x}".format(*rgb)


class Browser:
    def __init__(self, root, jar):
        self.root, self.jar = root, jar
        self.probe = False
        self.pool = ThreadPoolExecutor(max_workers=1)
        self.history, self.pos, self.job = [], -1, None
        self.inputs = {}
        self.photos = []
        self.buttons = []
        self.link_items = {}
        self.font_cache = {}
        root.geometry("1120x760")
        root.minsize(620, 400)
        root.title("ASTEROID")
        bar = tk.Frame(root, bg="#14233c", padx=12, pady=10)
        bar.pack(fill="x")
        tk.Label(bar, text="◉  ASTEROID", bg="#14233c", fg="#b9ddff",
                 font=("Helvetica", 11, "bold"), padx=8).pack(side="left")
        for label, fn in [("←", lambda: self.step(-1)), ("→", lambda: self.step(1)),
                          ("↻", self.reload), ("Inicio", lambda: self.go(HOME))]:
            tk.Button(bar, text=label, command=fn, relief="flat", fg="white", bg="#273c5c",
                      padx=9, pady=4).pack(side="left", padx=2)
        self.address = tk.StringVar()
        entry = tk.Entry(bar, textvariable=self.address, relief="flat", font=("Helvetica", 12))
        entry.pack(side="left", fill="x", expand=True, ipady=5, padx=10)
        entry.bind("<Return>", lambda e: self.navigate())
        root.bind("<Control-l>", lambda e: (entry.focus_set(), entry.select_range(0, "end")))
        root.bind("<Command-l>" if root.tk.call("tk", "windowingsystem") == "aqua" else "<F6>",
                  lambda e: (entry.focus_set(), entry.select_range(0, "end")))
        root.bind("<F5>", lambda e: self.reload())
        tk.Button(bar, text="Ir", command=self.navigate, bg="#b9ddff", fg="#14233c",
                  relief="flat", padx=14, pady=4).pack(side="right")
        self.status = tk.StringVar()
        tk.Label(root, textvariable=self.status, anchor="w", padx=12, pady=5,
                 fg="#45566e", bg="#edf2f8").pack(side="bottom", fill="x")
        wrap = tk.Frame(root)
        wrap.pack(fill="both", expand=True)
        self.canvas = tk.Canvas(wrap, bg="white", highlightthickness=0)
        self.scroll = ttk.Scrollbar(wrap, orient="vertical", command=self.canvas.yview)
        self.scroll.pack(side="right", fill="y")
        self.canvas.pack(side="left", fill="both", expand=True)
        self.canvas.configure(yscrollcommand=self.scroll.set)
        self.canvas.bind("<Configure>", self._on_resize)
        self.canvas.bind_all("<MouseWheel>", self._on_mousewheel)
        self.canvas.bind_all("<Button-4>", lambda e: self.canvas.yview_scroll(-1, "units"))
        self.canvas.bind_all("<Button-5>", lambda e: self.canvas.yview_scroll(1, "units"))

    def _on_resize(self, event):
        self.canvas.configure(scrollregion=self.canvas.bbox("all"))

    def _on_mousewheel(self, event):
        self.canvas.yview_scroll(int(-1 * (event.delta / 120)), "units")

    def _font(self, size, bold):
        key = (round(size), bold)
        if key not in self.font_cache:
            self.font_cache[key] = tkfont.Font(family="Helvetica", size=max(8, int(round(size))), weight="bold" if bold else "normal")
        return self.font_cache[key]

    def _text_width(self, text, size, bold):
        return self._font(size, bold).measure(text)

    def step(self, delta):
        if self.job is None and 0 <= self.pos + delta < len(self.history):
            self.pos += delta
            self.draw(self.history[self.pos])

    def reload(self):
        if self.pos >= 0:
            self.go(self.history[self.pos].url)

    def navigate(self):
        s = self.address.get().strip()
        if not s:
            return
        if "://" not in s:
            if "." in s and " " not in s:
                s = "https://" + s
            else:
                s = HOME + "search?" + urlencode({"q": s})
        self.go(s)

    def go(self, url, body=None):
        if self.job is not None:
            return
        self.address.set(url)
        self.status.set("Cargando…")
        self.job = self.pool.submit(load, url, self.jar, body)
        self.root.after(40, self.poll)

    def poll(self):
        if not self.job.done():
            self.root.after(40, self.poll)
            return
        job, self.job = self.job, None
        try:
            page = job.result()
            self.draw(page)
            self.history[self.pos + 1:] = [page]
            self.history = self.history[-15:]
            self.pos = len(self.history) - 1
            if self.probe:
                if self.probe == "home" and page.url == HOME and (0, "q") in self.inputs:
                    self.probe = "search"
                    field = self.inputs[0, "q"]
                    field.delete(0, "end")
                    field.insert(0, "rust language")
                    self.root.after_idle(lambda: self.submit(0))
                else:
                    state = search_state(page)
                    print(state, flush=True)
                    self.status.set(state)
                    if state != "CONSENTIMIENTO":
                        self.probe = False
        except Exception as exc:
            self.status.set("Error de carga · " + str(exc)[:180])
            if self.pos >= 0:
                self.address.set(self.history[self.pos].url)

    def submit(self, index, button=None):
        if index < 0 or self.job is not None:
            return
        try:
            values = {k: v.get() for (i, k), v in self.inputs.items() if i == index}
            self.go(*self.page.request(index, values, button))
        except ValueError as exc:
            self.status.set(str(exc))

    def _clear(self):
        self.canvas.delete("all")
        self.inputs = {}
        self.photos = []
        self.buttons = []
        self.link_items = {}

    def draw(self, page):
        self.page = page
        self.address.set(page.url)
        self.root.title((" ".join(page.title.split())[:85] or page.url[:85]) + "  ·  ASTEROID")
        self._clear()
        self._layout(page)
        self.canvas.yview_moveto(0)
        self.hover("")
        if self.inputs:
            next(iter(self.inputs.values())).focus_set()

    def _draw_block_rect(self, b, top, bottom, width):
        pad_l, pad_r, pad_t, pad_b = b.padding[3], b.padding[1], b.padding[0], b.padding[2]
        mrgn_l, mrgn_r, mrgn_t, mrgn_b = b.margin[3], b.margin[1], b.margin[0], b.margin[2]
        x1 = PAD_X + mrgn_l
        y1 = top - mrgn_t
        x2 = x1 + width + pad_l + pad_r + mrgn_l + mrgn_r
        y2 = bottom + mrgn_b
        bg = "#" + format(b.bg & 0xffffff, "06x") if b.bg is not None else "white"
        bd = "#" + format(b.border_color & 0xffffff, "06x") if b.border_color is not None else "#cccccc"
        bw = b.border_w if b.border_style else 0
        self.canvas.create_rectangle(x1, y1, x2, y2, fill=bg, outline=bd if bw > 0 else "", width=bw, tags=("block",))
        self.canvas.tag_lower("block")

    def _layout(self, page):
        text = page.text
        runs = sorted(page.runs, key=lambda r: r[0])
        links = sorted(page.links)
        blocks = [b for b in page.blocks if b.display != "None"]
        blocks.sort(key=lambda b: b.start)

        lines = text.split("\n")
        y = 10
        char_pos = 0

        open_blocks = []
        closed_blocks = []
        close_seq = 0

        for li, line in enumerate(lines):
            line_start = char_pos
            line_end = char_pos + len(line)

            still_open = []
            for b, start_y in open_blocks:
                if b.end <= line_start:
                    close_seq += 1
                    closed_blocks.append((b, start_y, y, close_seq))
                else:
                    still_open.append((b, start_y))
            open_blocks = still_open

            for b in blocks:
                if b.start > line_start and b.start <= line_end:
                    if not any(b is ob for ob, _ in open_blocks):
                        open_blocks.append((b, y))

            x = PAD_X
            for b, _ in open_blocks:
                x += b.margin[3] + b.padding[3]

            line_height = 20
            for r in runs:
                if r[0] < line_end and r[1] > line_start:
                    size = max(9, float(r[3]) if r[3] else 16.0)
                    line_height = max(line_height, size + 6)

            x = PAD_X
            for b, _ in open_blocks:
                x += b.margin[3] + b.padding[3]

            run_idx = 0
            while run_idx < len(runs) and runs[run_idx][0] < line_end:
                r = runs[run_idx]
                if r[1] <= line_start:
                    run_idx += 1
                    continue
                s = max(r[0], line_start)
                e = min(r[1], line_end)
                seg = text[s:e]
                if seg:
                    size = max(9, float(r[3]) if r[3] else 16.0)
                    bold = r[4] == "1"
                    color = "#" + r[2] if r[2] else "#000000"
                    f = self._font(size, bold)
                    w = f.measure(seg)
                    item = self.canvas.create_text(x, y, anchor="nw", text=seg, fill=color, font=f, tags=("text",))
                    if r[5] == "1":
                        self.canvas.create_line(x, y + f.metrics("linespace") - 2, x + w, y + f.metrics("linespace") - 2, fill=color, tags=("text",))
                    li_idx = 0
                    while li_idx < len(links) and links[li_idx][1] <= s:
                        li_idx += 1
                    if li_idx < len(links) and links[li_idx][0] <= s < links[li_idx][1]:
                        dest = urljoin(page.url, links[li_idx][2])
                        self.link_items[item] = dest
                        self.canvas.tag_bind(item, "<Button-1>", lambda ev, u=dest: self.go(u))
                        self.canvas.tag_bind(item, "<Enter>", lambda ev, u=dest: self.hover(u))
                        self.canvas.tag_bind(item, "<Leave>", lambda ev: self.hover(""))
                    x += w
                if r[1] <= line_end:
                    run_idx += 1

            char_pos = line_end + 1
            y += line_height + LINE_GAP

        for b, start_y in open_blocks:
            close_seq += 1
            closed_blocks.append((b, start_y, y, close_seq))

        # Draw outer blocks first so inner blocks cover them on top.
        closed_blocks.sort(key=lambda item: (item[0].start, -item[0].end, -item[3]))
        for b, start_y, end_y, _ in closed_blocks:
            width = self._block_content_width(b)
            self._draw_block_rect(b, start_y, end_y, width)

        self._place_widgets(page, y)
        self.canvas.configure(scrollregion=self.canvas.bbox("all"))

    def _block_content_width(self, b):
        if b.width is not None:
            return b.width
        return 700

    def _place_widgets(self, page, start_y):
        y = start_y + 10
        text = page.text
        for w_idx, info in sorted(page.widgets.items()):
            kind, i, name, value = info
            if kind == "image":
                if value in page.images:
                    try:
                        photo = tk.PhotoImage(data=page.images[value])
                        self.photos.append(photo)
                        self.canvas.create_image(PAD_X, y, anchor="nw", image=photo, tags=("widget",))
                        y += 60 + LINE_GAP
                    except tk.TclError:
                        pass
            elif i < 0:
                continue
            elif kind == "submit":
                btn = tk.Button(self.canvas, text=name, font=("Helvetica", 11), padx=15, pady=7,
                                relief="flat", bg="#ecf1f8", fg="#162a49", cursor="hand2",
                                command=lambda idx=i, nm=name, vl=value: self.submit(idx, (nm, vl)))
                self.canvas.create_window(PAD_X, y, anchor="nw", window=btn, tags=("widget",))
                self.buttons.append(btn)
                y += 44 + LINE_GAP
            else:
                ent = tk.Entry(self.canvas, width=44, relief="flat", highlightthickness=2,
                               highlightbackground="#d0d9e7", highlightcolor=ACCENT, font=("Helvetica", 15))
                ent.insert(0, value)
                ent.bind("<Return>", lambda ev, idx=i: self.submit(idx))
                self.canvas.create_window(PAD_X, y, anchor="nw", window=ent, tags=("widget",))
                self.inputs[i, name] = ent
                y += 40 + LINE_GAP

    def hover(self, url):
        if self.job is None:
            self.status.set(url[:140] or f"HTTP {self.page.status}   ·   {len(self.page.links)} enlaces   ·   JS interno {self.page.scripts}   ·   Motor ASTEROID")


def self_test(browser):
    html = b"""<center><p id='result'>old</p>
        <form action='/search'><input name=q><input type=submit value='Go'></form>
        <script>document.getElementById('result').textContent = 'Answer ' + 6 * 7;</script></center>"""
    page = Page(html, "200", "https://example.org/", "text/html")
    browser.draw(page)
    browser.root.update_idletasks()
    assert page.scripts == "1/1"
    assert "Answer 42" in browser.page.text
    browser.inputs[0, "q"].insert(0, "a & b")
    sent = []
    browser.go = lambda *args: sent.append(args)
    browser.buttons[0].invoke()
    assert sent == [("https://example.org/search?q=a+%26+b", None)], sent
    result = Page(b"<a href='/url?q=https%3A%2F%2Fwww.rust-lang.org%2F'>Rust</a>",
                  "200", HOME+"search?q=rust", "text/html")
    assert search_state(result) == "RESULTADO RUST VERIFICADO"
    form = Page(b"<form method=POST action='/save'><input type=hidden name=k value=2><button>OK</button></form>",
                "200", "https://example.org/", "text/html")
    browser.draw(form)
    assert len(sent) == 1
    browser.buttons[0].invoke()
    assert sent[-1] == ("https://example.org/save", b"k=2")
    cookie_page = Page(b"<script>document.cookie='lang=es; Path=/';location.assign('/more')</script>",
                       "200", "https://example.org/", "text/html")
    assert cookie_page.navigation == "https://example.org/more"
    commit_cookies(cookie_page, browser.jar)
    saved = MozillaCookieJar(str(browser.jar))
    saved.load(ignore_discard=True)
    assert [(c.name, c.value, c.domain, c.secure) for c in saved] == [("lang", "es", "example.org", True)]
    print("OK: JS, widgets, GET, POST, links, location, session")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--test", action="store_true")
    parser.add_argument("--google", action="store_true")
    parser.add_argument("url", nargs="?", default=HOME)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="asteroid-") as tmp:
        root = tk.Tk()
        if args.test:
            root.withdraw()
        browser = Browser(root, Path(tmp) / "cookies")
        try:
            if args.test:
                self_test(browser)
                root.destroy()
            else:
                browser.probe = "home" if args.google else False
                browser.go(HOME if args.google else args.url)
                root.mainloop()
        finally:
            browser.pool.shutdown(wait=True, cancel_futures=True)


if __name__ == "__main__":
    main()
