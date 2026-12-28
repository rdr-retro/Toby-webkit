"""Native desktop host. Rust provides all HTML, CSS and JavaScript processing."""
import argparse
import base64
import time
from http.cookiejar import Cookie, MozillaCookieJar
from email.utils import parsedate_to_datetime
import os
import queue
import shutil
import subprocess
import tempfile
import threading
import tkinter as tk
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from tkinter import ttk
from desktop_layout import Painter, Tree, decode
from video_player import VideoPlayer, fmt_time
import toolbar
from urllib.parse import urlsplit, urljoin, urlencode, parse_qs

ROOT = Path(__file__).resolve().parent
ENGINE = ROOT / "target/debug" / ("asteroid-web.exe" if os.name == "nt" else "asteroid-web")
FLAGS = getattr(subprocess, "CREATE_NO_WINDOW", 0)
HOME = "https://www.google.com/"


def valid(url):
    try:
        u = urlsplit(url)
    except ValueError:
        return False
    return (u.scheme in ("https", "http") and u.hostname and not u.username
            and not u.password and not any(ord(c) < 32 for c in url) and "\\" not in url)


def transfer(url, jar, body=None, image=False, save=True):
    if not valid(url):
        raise ValueError("Solo se admiten direcciones HTTP y HTTPS")
    cmd = ["curl", "-q", "-gsSL", "--proto", "=https,http", "--max-redirs", "8",
           "--max-time", "6" if image else "25", "--max-filesize", "2000000" if image else "8000000",
           "-A", "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36",
           "-H", "Accept-Language: es-ES,es;q=0.9"]
    if jar is not None:
        cmd += ["-b", str(jar)]
    if image:
        cmd += ["--proto-redir", "=https" if url.startswith("https:") else "=https,http"]
    if save and jar is not None:
        cmd += ["-c", str(jar)]
    cmd += ["-w", "\n%{http_code}\n%{url_effective}\n%{content_type}"]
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


class Page:
    def __init__(self, raw, status, url, mime, scripts=True, viewport=(1100, 680)):
        self.url, self.status = url, status
        self.runs, self.links, self.forms = [], [], []
        self.widgets, self.images = {}, {}
        self.tree = Tree()
        self.navigation, self.cookies, self.script_log = None, [], []
        self.mse_segments = []
        mode = "--paint" if scripts else "--paint-static"
        data = subprocess.run([str(ENGINE), mode, url, mime, *map(str, viewport)], input=raw,
                              capture_output=True, check=True, timeout=120, creationflags=FLAGS)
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
            elif kind == "mse":
                self.mse_segments.append((decode(p[0]), base64.b64decode(p[1])))
            elif kind == "run":
                self.runs.append((int(p[0]), int(p[1]), *p[2:]))
            elif kind in ("box", "text", "choice"):
                self.tree.add(kind, p)
            elif kind == "form":
                self.forms.append((p[0] == "1", decode(p[1]), []))
            elif kind == "field":
                self.forms[int(p[0])][2].append((decode(p[1]), decode(p[2])))
            elif kind == "widget":
                self.widgets[int(p[0])] = (p[1], int(p[2]), decode(p[3]), decode(p[4]))
            elif kind == "link":
                self.links.append((int(p[0]), int(p[1]), decode(p[2])))

        if self.mse_segments:
            # MediaSource: concatenated segments in append order are a
            # fragmented MP4/WebM the host decoder can play directly.
            data = b"".join(b for _mime, b in self.mse_segments)
            ext = ".webm" if "webm" in self.mse_segments[0][0] else ".mp4"
            fd, path = tempfile.mkstemp(prefix="asteroid-mse-", suffix=ext)
            with os.fdopen(fd, "wb") as fh:
                fh.write(data)
            self.mse_file = path
            stack = [self.tree.root]
            while stack:
                node = stack.pop()
                for child in getattr(node, "children", []):
                    if isinstance(child, str):
                        continue
                    if getattr(child, "tag", "") in ("video", "audio") and not child.media:
                        child.media = path
                    stack.append(child)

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


def load(url, jar, body=None, stage=None, viewport=(1100, 680)):
    for hop in range(4):
        raw, status, url, mime = transfer(url, jar, body)
        if stage is not None:
            stage(Page(raw, status, url, mime, scripts=False, viewport=viewport))
        page = Page(raw, status, url, mime, scripts=True, viewport=viewport)
        commit_cookies(page, jar)
        dest = page.navigation
        if not dest or not valid(dest) or urlsplit(dest)[:2] != urlsplit(page.url)[:2]:
            return page
        url, body = dest, None
    return page


def fetch_images(page, jar, emit):
    from urllib.parse import urljoin
    for raw_src in list(page.tree.images)[:10]:
        if raw_src.startswith("data:image/") and ";base64," in raw_src:
            # Inline image (e.g. Google's footer leaf): decode locally,
            # no network. Keyed by the data URI itself, as painted.
            if raw_src not in page.images:
                try:
                    import base64
                    raw = base64.b64decode(raw_src.split(";base64,", 1)[1], validate=True)
                    if 0 < len(raw) <= 2_000_000 and raw.startswith(
                            (b"\x89PNG\r\n\x1a\n", b"\xff\xd8", b"GIF8", b"RIFF")):
                        if raw.startswith(b"\x89PNG\r\n\x1a\n"):
                            emit(raw_src, raw)
                        else:
                            from io import BytesIO
                            from PIL import Image
                            with Image.open(BytesIO(raw)) as img:
                                out = BytesIO()
                                img.convert("RGBA").save(out, format="PNG")
                                emit(raw_src, out.getvalue())
                except Exception:
                    pass
            continue
        src = urljoin(page.url, raw_src)
        if src in page.images or not valid(src):
            continue
        same_origin = urlsplit(src)[:2] == urlsplit(page.url)[:2]
        if not same_origin and urlsplit(src).scheme != "https":
            continue

        def load(src=src, image_jar=jar if same_origin else None):
            # One retry: a transient image fetch failure should not
            # leave a permanent hole in the page (Google chip icon).
            for attempt in range(2):
                try:
                    raw, status, _, _ = transfer(src, image_jar, image=True, save=False)
                    break
                except (OSError, ValueError):
                    if attempt:
                        return
                    time.sleep(0.4)
            try:
                if status != "200":
                    return
                if raw.startswith(b"\x89PNG\r\n\x1a\n"):
                    w, h = int.from_bytes(raw[16:20], "big"), int.from_bytes(raw[20:24], "big")
                    if 0 < w <= 2000 and 0 < h <= 2000:
                        emit(src, raw)
                elif raw.startswith((b"\xff\xd8", b"GIF8", b"RIFF")):
                    from io import BytesIO
                    from PIL import Image
                    with Image.open(BytesIO(raw), formats=("JPEG", "GIF", "WEBP")) as img:
                        if 0 < img.width <= 2000 and 0 < img.height <= 2000:
                            out = BytesIO()
                            img.convert("RGBA").save(out, format="PNG")
                            emit(src, out.getvalue())
            except (OSError, ValueError, ImportError):
                pass

        threading.Thread(target=load, daemon=True).start()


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


class Browser:
    def __init__(self, root, jar):
        self.root, self.jar = root, jar
        self.probe = False
        self.pool = ThreadPoolExecutor(max_workers=1)
        self.history, self.pos, self.job = [], -1, None
        self.inputs = {}
        self.selects = {}
        self.photos = []
        self.buttons = []
        self.link_items = {}
        self.font_cache = {}
        self.page = None
        self.video_players = {}
        self.video_views = []
        self.video_hits = []
        self.image_queue = queue.Queue()
        self.stage_queue = queue.Queue()
        self.links = []
        self.image_jar = self.jar.with_suffix(".images")
        self.image_jar.touch()
        root.geometry("1120x760")
        root.minsize(620, 400)
        root.title("ASTEROID")
        toolbar.build(self, HOME)
        self.resize_job = None
        self.staging = False
        self.hovered = ""
        wrap = tk.Frame(root)
        wrap.pack(fill="both", expand=True)
        self.canvas = tk.Canvas(wrap, bg="white", highlightthickness=0)
        self.scroll = ttk.Scrollbar(wrap, orient="vertical", command=self.canvas.yview)
        self.canvas.pack(side="left", fill="both", expand=True)
        self.canvas.configure(yscrollcommand=self._scrollbar, yscrollincrement=18)
        self.canvas.bind("<Motion>", self._pointer)
        self.canvas.bind("<Leave>", lambda e: self._pointer(None))
        self.canvas.bind("<Button-1>", self._follow)
        self.canvas.bind("<Configure>", self._on_resize)
        self.canvas.bind_all("<MouseWheel>", self._on_mousewheel)
        self.canvas.bind_all("<Button-4>", lambda e: self.canvas.yview_scroll(-1, "units"))
        self.canvas.bind_all("<Button-5>", lambda e: self.canvas.yview_scroll(1, "units"))
        self.root.after(100, self._drain_images)
        self.root.after(100, self._tick_videos)

    def _scrollbar(self, first, last):
        if float(first) <= 0 and float(last) >= 1:
            self.scroll.pack_forget()
        elif not self.scroll.winfo_manager():
            self.scroll.pack(before=self.canvas, side="right", fill="y")
        self.scroll.set(first, last)

    def player_for(self, node):
        """One decoder per media source, kept across reflows."""
        src = node.media
        player = self.video_players.get(src)
        if player is None:
            flags = node.kind.split()
            try:
                hint = float(node.value) if node.value else None
            except ValueError:
                hint = None
            player = VideoPlayer(src, duration_hint=hint,
                                 muted="muted" in flags, loop="loop" in flags)
            self.video_players[src] = player
        return player

    def refresh_video(self, view):
        """Paint the player's latest real frame and clock."""
        player = view["player"]
        if player is None:
            return
        if player.duration:
            view["duration"] = player.duration
        frame = player.frame
        if frame is not None and view["frame_at"] != player.frame_at:
            view["frame_at"] = player.frame_at
            try:
                from PIL import Image, ImageTk
                fw, fh, data = frame
                img = Image.frombytes("RGB", (fw, fh), data)
                if (fw, fh) != (view["w"], view["h"] - view["bar_h"]):
                    img = img.resize((view["w"], max(1, view["h"] - view["bar_h"])),
                                     Image.Resampling.BILINEAR)
                photo = ImageTk.PhotoImage(img, master=self.canvas)
                view["photo"] = photo
                if view["image"] is None:
                    view["image"] = self.canvas.create_image(
                        view["x"] + view["w"] / 2,
                        view["y"] + (view["h"] - view["bar_h"]) / 2,
                        image=photo, tags="image")
                else:
                    self.canvas.itemconfigure(view["image"], image=photo)
                    self.canvas.coords(
                        view["image"], view["x"] + view["w"] / 2,
                        view["y"] + (view["h"] - view["bar_h"]) / 2)
            except Exception:
                pass
        if view.get("time") is not None:
            self.canvas.itemconfigure(
                view["time"],
                text=f"{fmt_time(player.position)} / {fmt_time(view['duration'])}")
            self.canvas.itemconfigure(
                view["play"], text="\u275a\u275a" if player.playing else "\u25b6")
            track_x1, track_x2, track_y = view["track"]
            frac = player.position / view["duration"] if view["duration"] else 0
            self.canvas.coords(view["progress"], track_x1, track_y - 2,
                               track_x1 + max(0.0, min(1.0, frac)) * (track_x2 - track_x1),
                               track_y + 2)

    def _tick_videos(self):
        for view in list(self.video_views):
            self.refresh_video(view)
        self.root.after(100, self._tick_videos)

    def _video_at(self, event):
        if event is None:
            return None
        x, y = self.canvas.canvasx(event.x), self.canvas.canvasy(event.y)
        for x1, y1, x2, y2, action, view in self.video_hits:
            if x1 <= x < x2 and y1 <= y < y2:
                return action, view, x
        return None

    def _link_at(self, event):
        if event is not None:
            x, y = self.canvas.canvasx(event.x), self.canvas.canvasy(event.y)
            for x1, y1, x2, y2, url in self.links:
                if x1 <= x < x2 and y1 <= y < y2:
                    return url
        return ""

    def _pointer(self, event):
        url = self._link_at(event)
        if url != self.hovered:
            self.hovered = url
            self.canvas.configure(cursor="hand2" if url else "")
            self.hover(url)

    def _follow(self, event):
        hit = self._video_at(event)
        if hit is not None:
            action, view, x = hit
            player = view["player"]
            if player is not None:
                size = (view["w"], max(1, view["h"] - view["bar_h"]))
                if action == "seek" and view["duration"]:
                    track_x1, track_x2, _ = view["track"]
                    player.seek((x - track_x1) / max(1, track_x2 - track_x1), size=size)
                else:
                    player.toggle(size=size)
                self.refresh_video(view)
            return
        url = self._link_at(event)
        if url and valid(url):
            self.go(url)

    def _drain_images(self):
        changed = False
        try:
            while True:
                page, src, raw = self.image_queue.get_nowait()
                if page is self.page:
                    page.images[src] = raw
                    changed = True
        except queue.Empty:
            pass
        if changed:
            self._reflow()
        self.root.after(100, self._drain_images)

    def load_images(self, page):
        tmp = self.image_jar.with_name(self.image_jar.name + ".tmp")
        try:
            shutil.copyfile(self.jar, tmp)
        except OSError:
            tmp.write_bytes(b"")
        os.replace(tmp, self.image_jar)
        fetch_images(page, self.image_jar, lambda src, raw: self.image_queue.put((page, src, raw)))

    def viewport(self):
        w, h = self.canvas.winfo_width(), self.canvas.winfo_height()
        return (w, h) if w > 1 and h > 1 else (1100, 680)

    def _on_resize(self, event):
        if self.resize_job is not None:
            self.root.after_cancel(self.resize_job)
        self.resize_job = self.root.after(75, self._resize)

    def _resize(self):
        self.resize_job = None
        if self.page is not None:
            self._reflow()

    def _on_mousewheel(self, event):
        delta = event.delta if abs(event.delta) < 120 else event.delta / 40
        self.canvas.yview_scroll(-int(delta), "units")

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
        while True:
            try:
                self.stage_queue.get_nowait()
            except queue.Empty:
                break
        self.address.set(url)
        self.status.set("Cargando…")
        self.staging = False
        self.job = self.pool.submit(load, url, self.jar, body, self.stage_queue.put, self.viewport())
        self.root.after(40, self.poll)

    def poll(self):
        if self.job is None:
            return
        try:
            page = self.stage_queue.get_nowait()
        except queue.Empty:
            page = None
        if page is not None:
            self.draw(page)
            self.staging = True
            self.status.set("Interpretando scripts…")
            self.root.after(40, self.poll)
            return
        if not self.job.done():
            self.root.after(40, self.poll)
            return
        job, self.job = self.job, None
        try:
            page = job.result()
            self.draw(page, keep=self.staging and self.page.url == page.url)
            self.staging = False
            self.load_images(page)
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
            else:
                self.status.set(f"HTTP {page.status} · {len(page.links)} enlaces · JS {page.scripts}")
        except Exception as exc:
            self.status.set("Error de carga · " + str(exc)[:180])
            if self.pos >= 0:
                self.address.set(self.history[self.pos].url)

    def submit(self, index, button=None):
        if index < 0 or self.job is not None:
            return
        try:
            values = {k: ("" if v.get() == getattr(v, "placeholder", None) else v.get()) for (i, k), v in self.inputs.items() if i == index}
            values.update({k: v.options[v.current()] for (i, k), v in self.selects.items()
                           if i == index and v.current() >= 0})
            self.go(*self.page.request(index, values, button))
        except ValueError as exc:
            self.status.set(str(exc))

    def _clear(self):
        for child in self.canvas.winfo_children():
            child.destroy()
        self.canvas.delete("all")
        self.inputs = {}
        self.selects = {}
        self.photos = []
        self.buttons = []
        self.link_items = {}
        self.links = []
        self.video_views = []
        self.video_hits = []

    def draw(self, page, keep=False):
        self.page = page
        self.address.set(page.url)
        self.root.title((" ".join(page.title.split())[:85] or page.url[:85]) + "  ·  ASTEROID")
        if page.bg:
            self.canvas.configure(bg=page.bg)
        self._reflow(keep)
        if not keep:
            self.canvas.yview_moveto(0)
            if self.inputs:
                next(iter(self.inputs.values())).focus_set()
        self._pointer(None)
        self.hover("")

    def _reflow(self, keep=True):
        focus = self.root.focus_get()
        saved = {}
        choices = {}
        if keep:
            choices = {k: v.options[v.current()] for k, v in self.selects.items() if v.current() >= 0}
            for key, entry in self.inputs.items():
                saved[key] = (entry.get(), entry.index("insert"), entry is focus)
        self._clear()
        self.fragment = Painter(self).render(self.viewport()[0])
        for key, value in choices.items():
            field = self.selects.get(key)
            if field is not None and value in field.options:
                field.current(field.options.index(value))
        for key, (value, cursor, focused) in saved.items():
            entry = self.inputs.get(key)
            if entry is not None:
                entry.delete(0, "end")
                entry.insert(0, value)
                entry.icursor(cursor)
                if focused:
                    entry.focus_set()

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
    choices = Page(b"<form><select name=lang><option value=en>English<option value=es selected>Spanish</select></form>",
                   "200", "https://example.org/", "text/html")
    browser.draw(choices)
    assert browser.selects[0, "lang"].get() == "Spanish"
    browser.selects[0, "lang"].current(0)
    browser._reflow()
    browser.submit(0)
    assert sent[-1] == ("https://example.org/?lang=en", None)
    # Inline data: image (Google footer leaf) decodes without network.
    leaf = Page(b"<img src='data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8Xw8AAwMCAO+ip1sAAAAASUVORK5CYII='>",
                "200", "https://example.org/", "text/html")
    got = {}
    fetch_images(leaf, browser.jar, lambda src, raw: got.__setitem__(src, raw))
    assert list(got.values())[0].startswith(b"\x89PNG"), got
    video_page = Page(
        b"<video controls poster='/p.jpg' src='/v.mp4'></video>",
        "200", "https://example.org/watch", "text/html")
    videos = [n for n in video_page.tree.root.children
              if getattr(n, "tag", "") == "video"]
    assert videos and videos[0].media == "https://example.org/v.mp4", videos
    assert videos[0].url == "https://example.org/p.jpg"
    assert "controls" in videos[0].kind.split()
    visual_test(browser)
    print("OK: JS, widgets, GET, POST, links, location, session, layout, SVG, video")


def visual_test(browser):
    html = b"""<style>body{margin:0} nav{display:flex;justify-content:flex-end;gap:12px}
        input[name=q]{width:420px;padding:4px 8px} a{font:14px/24px sans-serif}
        </style><body><nav><a href="/news">News</a><a href="/tools">
        <svg viewBox="0 0 16 16"><path d="M1 1L15 1L8 15Z"/></svg></a></nav>
        <center><form><table><tr><td width="25%"></td><td align="center">
        <input name="q"><br><input type="submit" name="internal" value="Send">
        </td><td width="25%"><a href="/help">Help</a></td></tr></table></form></center></body>"""
    page = Page(html, "200", "https://example.org/", "text/html")
    browser.draw(page)
    canvas = browser.canvas
    assert len(canvas.find_withtag("svg")) == 1
    assert len(browser.links) == 3
    assert browser.links[0][2] < browser.links[1][0]
    assert browser.buttons[0].label == "Send"
    assert "[ " not in "".join(canvas.itemcget(i, "text") for i in canvas.find_withtag("text"))
    browser.inputs[0, "q"].insert(0, "typed")
    original = browser.viewport
    try:
        for width in (960, 440):
            browser.viewport = lambda: (width, 500)
            browser._reflow()
            fields = [canvas.bbox(i) for i in canvas.find_all() if canvas.type(i) == "window"]
            assert len(fields) == len(canvas.winfo_children()) == 2
            assert fields[0][3] <= fields[1][1]
            assert abs((fields[0][0] + fields[0][2])/2 - width/2) <= 3
            assert browser.inputs[0, "q"].get() == "typed"
    finally:
        browser.viewport = original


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
