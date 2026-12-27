#!/usr/bin/env python3
"""Build tools/webview-test/webview-test.apk: a test app that puts a WebView
in the content view and calls loadData() with a self-contained page (text +
link). It is a test app, not a real third-party app.

The DEX is assembled here (v035, one class, one activity, no resources). The
35c packing follows the repo's decoder (fast.rs / opcode.rs): unit0 holds the
opcode, the register count and the 5th register; unit1 is the method index;
unit2 holds the register nibbles; unit3 is unused.
"""
import hashlib
import struct
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
OUT = HERE / "webview-test.apk"
HTML = (
    "<html><body style='background-color:#ff00ff;color:#00ffff'>"
    "<h1>ASTEROID WEBVIEW</h1>"
    "<p>Texto de prueba con enlace: "
    "<a href='https://example.com/'>enlace de prueba</a></p>"
    "</body></html>"
)


def uleb128(n):
    out = bytearray()
    while True:
        b = n & 0x7F
        n >>= 7
        if n:
            out.append(b | 0x80)
        else:
            out.append(b)
            return bytes(out)


def mutf8(s):
    out = bytearray()
    for ch in s:
        c = ord(ch)
        if c == 0:
            out += b"\xC0\x80"
        elif c < 0x80:
            out.append(c)
        elif c < 0x800:
            out += bytes([0xC0 | (c >> 6), 0x80 | (c & 0x3F)])
        else:
            out += bytes([0xE0 | (c >> 12), 0x80 | ((c >> 6) & 0x3F), 0x80 | (c & 0x3F)])
    return bytes(out)


# ---- DEX types/strings ---------------------------------------------------
VOID = "V"
ACT = "Landroid/app/Activity;"
MAIN = "Les/raul/webtest/MainActivity;"
WEBVIEW = "Landroid/webkit/WebView;"
CONTEXT = "Landroid/content/Context;"
VIEW = "Landroid/view/View;"
STRING = "Ljava/lang/String;"
BUNDLE = "Landroid/os/Bundle;"
OBJ = "Ljava/lang/Object;"

types = [VOID, ACT, MAIN, WEBVIEW, CONTEXT, VIEW, STRING, BUNDLE, OBJ]
tidx = {t: i for i, t in enumerate(types)}

strings = [
    ACT, MAIN, WEBVIEW, CONTEXT, VIEW, STRING, BUNDLE, OBJ, VOID,
    "MainActivity.java",
    "<init>", "onCreate", "loadData", "setContentView",
    "text/html", "UTF-8",
    "LV", "LLLV",
    HTML,
]
sidx = {s: i for i, s in enumerate(strings)}

protos = [
    ("V", VOID, []),                                  # ()V
    ("LV", VOID, [BUNDLE]),                           # (Bundle;)V
    ("LV", VOID, [CONTEXT]),                          # (Context;)V
    ("LLLV", VOID, [STRING, STRING, STRING]),          # (String,String,String)V
    ("LV", VOID, [VIEW]),                             # (View;)V
]

# method ids: (class, proto, name)
methods = [
    (tidx[ACT], 0, "<init>"),                       # Activity.<init>()V (super)
    (tidx[MAIN], 0, "<init>"),                       # MainActivity.<init>()V
    (tidx[MAIN], 1, "onCreate"),                     # MainActivity.onCreate(Bundle;)V
    (tidx[WEBVIEW], 2, "<init>"),                    # WebView.<init>(Context;)V
    (tidx[WEBVIEW], 3, "loadData"),                  # WebView.loadData(...)
    (tidx[ACT], 4, "setContentView"),                # Activity.setContentView(View)V
]
M_SUPER, M_INIT_MAIN, M_ONCREATE, M_INIT_WEBVIEW, M_LOADDATA, M_SETCONTENT = range(6)

INVOKE_VIRTUAL = 0x6E
INVOKE_DIRECT = 0x70


def invoke(op, regs, mid):
    """35c per the repo decoder: u0 opcode|arg4<<8|count<<12, u1 method,
    u2 register nibbles, u3 unused."""
    count = len(regs)
    assert 1 <= count <= 5
    arg4 = regs[4] if count == 5 else 0
    u0 = op | (arg4 << 8) | (count << 12)
    u1 = mid
    u2 = 0
    for i, r in enumerate(regs[:4]):
        u2 |= (r & 0xF) << (4 * i)
    return [u0, u1, u2, 0]


def build_dex():
    n_strings = len(strings)
    n_types = len(types)
    n_protos = len(protos)
    n_methods = len(methods)

    string_data = bytearray()
    string_offsets = []
    for s in strings:
        string_offsets.append(len(string_data))
        b = s.encode("utf-16-le")
        string_data += uleb128(len(b) // 2)
        string_data += mutf8(s)
        string_data += b"\x00"

    type_lists = bytearray()
    type_list_offsets = []
    for _, _, params in protos:
        type_list_offsets.append(len(type_lists) if params else 0)
        if params:
            type_lists += struct.pack("<I", len(params))
            for p in params:
                type_lists += struct.pack("<H", tidx[p])
    while len(type_lists) % 4:
        type_lists += b"\x00"

    code_items = bytearray()
    code_offsets = []

    def add_code(regs, ins, ins_size):
        code_offsets.append(len(code_items))
        total = sum(len(i) for i in ins)
        body = bytearray()
        for i in ins:
            for u in i:
                body += struct.pack("<H", u)
        code_items.extend(struct.pack("<HHHHII", regs, ins_size, 0, 0, 0, total))
        code_items.extend(body)
        while len(code_items) % 4:
            code_items.extend(b"\x00")

    html_id = sidx[HTML]
    text_html_id = sidx["text/html"]
    utf8_id = sidx["UTF-8"]

    # <init> MainActivity: invoke-direct {v0}, Activity.<init>()V
    add_code(1, [invoke(INVOKE_DIRECT, [0], M_SUPER), [0x0E]], 1)
    # onCreate: registers 6 (v0..v5); p0=v4 this, p1=v5 bundle
    add_code(
        6,
        [
            [0x1A | (0 << 8), html_id],                  # const-string v0, HTML
            [0x22 | (1 << 8), tidx[WEBVIEW]],             # new-instance v1, WebView
            invoke(INVOKE_DIRECT, [1, 4], M_INIT_WEBVIEW),  # invoke-direct {v1,v4} WebView.<init>
            [0x1A | (2 << 8), text_html_id],               # const-string v2, "text/html"
            [0x1A | (3 << 8), utf8_id],                    # const-string v3, "UTF-8"
            invoke(INVOKE_VIRTUAL, [1, 0, 2, 3], M_LOADDATA),  # loadData(v1,v0,v2,v3)
            invoke(INVOKE_VIRTUAL, [4, 1], M_SETCONTENT),     # setContentView(this, webview)
            [0x0E],
        ],
        2,
    )

    header_size = 112
    string_ids_off = header_size
    type_ids_off = string_ids_off + n_strings * 4
    proto_ids_off = type_ids_off + n_types * 4
    method_ids_off = proto_ids_off + n_protos * 12
    class_defs_off = method_ids_off + n_methods * 8
    data_off = class_defs_off + 32
    code_base = data_off + len(string_data) + len(type_lists)

    # encoded_method code offsets are absolute uleb128 offsets into the data section.
    class_data = bytearray()
    class_data += uleb128(0)   # static fields
    class_data += uleb128(0)   # instance fields
    class_data += uleb128(2)   # direct methods
    class_data += uleb128(0)   # virtual methods
    class_data += uleb128(1) + uleb128(0x1) + uleb128(code_base + code_offsets[0])
    class_data += uleb128(1) + uleb128(0x1) + uleb128(code_base + code_offsets[1])

    data_len = len(string_data) + len(type_lists) + len(code_items) + len(class_data)
    file_size = data_off + data_len
    out = bytearray(file_size)
    out[0:8] = b"dex\n035\x00"

    def put32(off, v):
        out[off:off + 4] = struct.pack("<I", v)

    def put16(off, v):
        out[off:off + 2] = struct.pack("<H", v)

    for i, off in enumerate(string_offsets):
        put32(string_ids_off + i * 4, data_off + off)
    for i, t in enumerate(types):
        put32(type_ids_off + i * 4, sidx[t])
    for i, (shorty, ret, params) in enumerate(protos):
        base = proto_ids_off + i * 12
        put32(base, sidx[shorty])
        put32(base + 4, tidx[ret])
        put32(base + 8, data_off + len(string_data) + type_list_offsets[i] if params else 0)
    for i, (cls, proto, name) in enumerate(methods):
        base = method_ids_off + i * 8
        put16(base, cls)
        put16(base + 2, proto)
        put32(base + 4, sidx[name])
    cd = class_defs_off
    put32(cd + 0, tidx[MAIN])
    put32(cd + 4, 0x1)
    put32(cd + 8, tidx[ACT])
    put32(cd + 12, 0)
    put32(cd + 16, 0)
    put32(cd + 20, 0)
    put32(cd + 24, data_off + len(string_data) + len(type_lists) + len(code_items))
    put32(cd + 28, 0)

    p = data_off
    out[p:p + len(string_data)] = string_data
    p += len(string_data)
    out[p:p + len(type_lists)] = type_lists
    p += len(type_lists)
    out[p:p + len(code_items)] = code_items
    p += len(code_items)
    out[p:p + len(class_data)] = class_data

    put32(32, file_size)
    put32(36, header_size)
    put32(40, 0x12345678)
    put32(52, 0)
    put32(56, n_strings)
    put32(60, string_ids_off)
    put32(64, n_types)
    put32(68, type_ids_off)
    put32(72, n_protos)
    put32(76, proto_ids_off)
    put32(80, 0)
    put32(84, 0)
    put32(88, n_methods)
    put32(92, method_ids_off)
    put32(96, 1)
    put32(100, class_defs_off)
    put32(104, data_len)
    put32(108, data_off)

    import zlib
    # signature = sha1 of the header with the signature field zeroed (12..32)
    out[12:32] = b"\x00" * 20
    out[12:32] = hashlib.sha1(bytes(out[0:32])).digest()
    # checksum = adler32 of the file except the checksum field (covers signature)
    put32(8, zlib.adler32(bytes(out[12:])) & 0xFFFFFFFF)
    return bytes(out)


# ---- AXML manifest -------------------------------------------------------
def string_pool(strings):
    offsets = []
    data = b""
    for s in strings:
        offsets.append(len(data))
        utf16_len = len(s.encode("utf-16-le")) // 2
        utf8 = s.encode("utf-8")

        def enc_len(n):
            return bytes([n]) if n < 0x80 else bytes([0x80 | (n >> 8), n & 0xFF])

        data += enc_len(utf16_len) + enc_len(len(utf8)) + utf8 + b"\x00"
    while len(data) % 4:
        data += b"\x00"
    header_size = 28
    strings_start = header_size + 4 * len(strings)
    size = strings_start + len(data)
    out = struct.pack("<HHI", 0x0001, header_size, size)
    out += struct.pack("<IIIII", len(strings), 0, 1 << 8, strings_start, 0)
    for off in offsets:
        out += struct.pack("<I", off)
    return out + data


def manifest_axml():
    strings = []

    def idx(s):
        if s not in strings:
            strings.append(s)
        return strings.index(s)

    NS = "http://schemas.android.com/apk/res/android"
    tree = (
        "manifest",
        [("package", "es.raul.webtest", "str"),
         ("versionCode", 1, "int"),
         ("versionName", "1.0", "str")],
        [
            ("uses-sdk", [("minSdkVersion", 5, "int"),
                          ("targetSdkVersion", 10, "int")], []),
            ("application", [("label", "WebViewTest", "str")], [
                ("activity", [("name", ".MainActivity", "str"),
                              ("label", "WebViewTest", "str")], [
                    ("intent-filter", [], [
                        ("action", [("name", "android.intent.action.MAIN", "str")], []),
                        ("category", [("name", "android.intent.category.LAUNCHER", "str")], []),
                    ]),
                ]),
            ]),
        ],
    )

    def collect(node):
        idx(node[0])
        for name, value, _ in node[1]:
            idx(name)
            if isinstance(value, str):
                idx(value)
        for child in node[2]:
            collect(child)

    idx(NS)
    collect(tree)
    pool = string_pool(strings)

    def start(node):
        name, attrs, _ = node
        out = struct.pack("<HHI", 0x0102, 16, 36 + 20 * len(attrs))
        out += struct.pack("<II", 0, 0xFFFFFFFF)
        out += struct.pack("<II", 0xFFFFFFFF, idx(name))
        out += struct.pack("<HHHHHH", 20, 20, len(attrs), 0, 0, 0)
        for attr, value, kind in attrs:
            raw = idx(value) if kind == "str" else 0xFFFFFFFF
            data_type = 0x03 if kind == "str" else 0x10
            data = idx(value) if kind == "str" else value
            out += struct.pack("<IIIHBBI", idx(NS), idx(attr), raw, 8, 0, data_type, data)
        return out

    def end(node):
        return (struct.pack("<HHI", 0x0103, 16, 24)
                + struct.pack("<II", 0, 0xFFFFFFFF)
                + struct.pack("<II", 0xFFFFFFFF, idx(node[0])))

    def emit(node):
        out = start(node)
        for child in node[2]:
            out += emit(child)
        return out + end(node)

    body = pool + emit(tree)
    return struct.pack("<HHI", 0x0003, 8, 8 + len(body)) + body


def main():
    dex = build_dex()
    with zipfile.ZipFile(OUT, "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr("AndroidManifest.xml", manifest_axml())
        z.writestr("classes.dex", dex)
    print(f"built {OUT} ({OUT.stat().st_size} bytes)")


if __name__ == "__main__":
    main()