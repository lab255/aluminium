#!/usr/bin/env python3
"""Generate data.rs (bundled fallback icon path data) from lucide-static.

Usage: python3 -I generate.py <path/to/lucide-static/icons>

Reads the Lucide SVGs named in ICONS, flattens every element to absolute
MoveTo / LineTo / CubicTo / Close commands and writes data.rs next to this
script. Standard library only.
"""

import math
import os
import re
import sys
import xml.etree.ElementTree as ET

# Toolkit icon name -> Lucide icon name.
ICONS = [
    ("add", "plus"),
    ("remove", "minus"),
    ("close", "x"),
    ("check", "check"),
    ("delete", "trash-2"),
    ("edit", "pencil"),
    ("search", "search"),
    ("settings", "settings"),
    ("share", "share"),
    ("refresh", "refresh-cw"),
    ("download", "download"),
    ("upload", "upload"),
    ("copy", "copy"),
    ("cut", "scissors"),
    ("paste", "clipboard-paste"),
    ("undo", "undo-2"),
    ("redo", "redo-2"),
    ("save", "save"),
    ("print", "printer"),
    ("filter", "funnel"),
    ("sort", "arrow-up-down"),
    ("more", "ellipsis"),
    ("more-vertical", "ellipsis-vertical"),
    ("menu", "menu"),
    ("sidebar", "panel-left"),
    ("inspector", "panel-right"),
    ("chevron-left", "chevron-left"),
    ("chevron-right", "chevron-right"),
    ("chevron-up", "chevron-up"),
    ("chevron-down", "chevron-down"),
    ("arrow-left", "arrow-left"),
    ("arrow-right", "arrow-right"),
    ("arrow-up", "arrow-up"),
    ("arrow-down", "arrow-down"),
    ("home", "house"),
    ("info", "info"),
    ("warning", "triangle-alert"),
    ("error", "circle-x"),
    ("success", "circle-check"),
    ("help", "circle-question-mark"),
    ("star", "star"),
    ("heart", "heart"),
    ("bookmark", "bookmark"),
    ("flag", "flag"),
    ("tag", "tag"),
    ("folder", "folder"),
    ("folder-open", "folder-open"),
    ("file", "file"),
    ("document", "file-text"),
    ("image", "image"),
    ("link", "link"),
    ("external-link", "external-link"),
    ("mail", "mail"),
    ("send", "send"),
    ("calendar", "calendar"),
    ("clock", "clock"),
    ("user", "user"),
    ("users", "users"),
    ("lock", "lock"),
    ("unlock", "lock-open"),
    ("key", "key-round"),
    ("eye", "eye"),
    ("eye-off", "eye-off"),
    ("bell", "bell"),
    ("play", "play"),
    ("pause", "pause"),
    ("stop", "square"),
    ("skip-forward", "skip-forward"),
    ("skip-back", "skip-back"),
    ("volume", "volume-2"),
    ("volume-off", "volume-x"),
    ("microphone", "mic"),
    ("camera", "camera"),
    ("location", "map-pin"),
    ("globe", "globe"),
    ("cloud", "cloud"),
    ("sun", "sun"),
    ("moon", "moon"),
    ("grid", "layout-grid"),
    ("list", "list"),
    ("zoom-in", "zoom-in"),
    ("zoom-out", "zoom-out"),
    ("fullscreen", "maximize-2"),
    ("exit-fullscreen", "minimize-2"),
    ("pin", "pin"),
    ("terminal", "terminal"),
    ("code", "code"),
    ("bug", "bug"),
    ("power", "power"),
    ("log-out", "log-out"),
    ("attachment", "paperclip"),
    ("chat", "message-square"),
    ("phone", "phone"),
    ("wifi", "wifi"),
    ("bolt", "zap"),
]

# Bezier handle length for a quarter circle of radius 1.
KAPPA = 4.0 * (math.sqrt(2.0) - 1.0) / 3.0

NUM_RE = re.compile(r"[+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?")
ARGC = {"M": 2, "L": 2, "H": 1, "V": 1, "C": 6, "S": 4, "Q": 4, "T": 2, "A": 7, "Z": 0}


class PathError(Exception):
    pass


def tokenize(d):
    """Yield (command letter, [args]) with implicit repeats expanded."""
    i, n = 0, len(d)
    cmd = None
    out = []

    def skip_sep(i):
        while i < n and (d[i] in " \t\r\n,"):
            i += 1
        return i

    def number(i):
        m = NUM_RE.match(d, i)
        if not m:
            raise PathError("expected number at %d in %r" % (i, d))
        return float(m.group(0)), m.end()

    def flag(i):
        if i < n and d[i] in "01":
            return float(d[i]), i + 1
        raise PathError("expected arc flag at %d in %r" % (i, d))

    i = skip_sep(i)
    while i < n:
        c = d[i]
        if c.isalpha():
            if c.upper() not in ARGC:
                raise PathError("unknown command %r" % c)
            cmd = c
            i += 1
            if cmd.upper() == "Z":
                out.append((cmd, []))
                i = skip_sep(i)
                continue
        elif cmd is None:
            raise PathError("path data must start with a command: %r" % d)
        elif cmd.upper() == "Z":
            raise PathError("numbers after Z in %r" % d)
        # Read one argument group for `cmd`.
        args = []
        for k in range(ARGC[cmd.upper()]):
            i = skip_sep(i)
            if cmd.upper() == "A" and k in (3, 4):
                v, i = flag(i)
            else:
                v, i = number(i)
            args.append(v)
        out.append((cmd, args))
        # Implicit repeats after M/m are L/l.
        if cmd == "M":
            cmd = "L"
        elif cmd == "m":
            cmd = "l"
        i = skip_sep(i)
    return out


def arc_to_cubics(x1, y1, rx, ry, phi_deg, fa, fs, x2, y2):
    """SVG endpoint arc -> list of cubic segments (c1x, c1y, c2x, c2y, x, y)."""
    if x1 == x2 and y1 == y2:
        return []
    rx, ry = abs(rx), abs(ry)
    if rx == 0 or ry == 0:
        return None  # treat as a straight line
    phi = math.radians(phi_deg % 360.0)
    cp, sp = math.cos(phi), math.sin(phi)
    dx2, dy2 = (x1 - x2) / 2.0, (y1 - y2) / 2.0
    x1p = cp * dx2 + sp * dy2
    y1p = -sp * dx2 + cp * dy2
    # Correct out-of-range radii.
    lam = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry)
    if lam > 1:
        s = math.sqrt(lam)
        rx *= s
        ry *= s
    num = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p
    den = rx * rx * y1p * y1p + ry * ry * x1p * x1p
    coef = math.sqrt(max(0.0, num / den)) if den else 0.0
    if fa == fs:
        coef = -coef
    cxp = coef * rx * y1p / ry
    cyp = -coef * ry * x1p / rx
    cx = cp * cxp - sp * cyp + (x1 + x2) / 2.0
    cy = sp * cxp + cp * cyp + (y1 + y2) / 2.0

    def angle(ux, uy, vx, vy):
        a = math.atan2(ux * vy - uy * vx, ux * vx + uy * vy)
        return a

    ux, uy = (x1p - cxp) / rx, (y1p - cyp) / ry
    vx, vy = (-x1p - cxp) / rx, (-y1p - cyp) / ry
    theta1 = angle(1.0, 0.0, ux, uy)
    dtheta = angle(ux, uy, vx, vy)
    if not fs and dtheta > 0:
        dtheta -= 2 * math.pi
    elif fs and dtheta < 0:
        dtheta += 2 * math.pi

    segs = max(1, int(math.ceil(abs(dtheta) / (math.pi / 2) - 1e-9)))
    delta = dtheta / segs
    t = 4.0 / 3.0 * math.tan(delta / 4.0)
    out = []

    def pt(a):
        ca, sa = math.cos(a), math.sin(a)
        return (cx + rx * ca * cp - ry * sa * sp, cy + rx * ca * sp + ry * sa * cp)

    def deriv(a):
        ca, sa = math.cos(a), math.sin(a)
        return (-rx * sa * cp - ry * ca * sp, -rx * sa * sp + ry * ca * cp)

    a = theta1
    px, py = x1, y1
    for k in range(segs):
        b = a + delta
        d1x, d1y = deriv(a)
        ex, ey = pt(b)
        if k == segs - 1:
            ex, ey = x2, y2
        d2x, d2y = deriv(b)
        out.append((px + t * d1x, py + t * d1y, ex - t * d2x, ey - t * d2y, ex, ey))
        px, py = ex, ey
        a = b
    return out


def path_commands(d):
    out = []
    cx = cy = 0.0
    sx = sy = 0.0
    last_c2 = None  # last cubic control point (for S)
    last_q = None  # last quadratic control point (for T)
    after_close = False
    for cmd, a in tokenize(d):
        up = cmd.upper()
        rel = cmd != up and bool(out)  # a leading m is absolute
        ox, oy = (cx, cy) if rel else (0.0, 0.0)
        if after_close and up != "M":
            out.append(("M", sx, sy))
        after_close = False
        prev_c2, prev_q = last_c2, last_q
        last_c2 = last_q = None
        if up == "M":
            cx, cy = a[0] + ox, a[1] + oy
            sx, sy = cx, cy
            out.append(("M", cx, cy))
        elif up == "L":
            cx, cy = a[0] + ox, a[1] + oy
            out.append(("L", cx, cy))
        elif up == "H":
            cx = a[0] + ox
            out.append(("L", cx, cy))
        elif up == "V":
            cy = a[0] + oy
            out.append(("L", cx, cy))
        elif up == "C":
            c1 = (a[0] + ox, a[1] + oy)
            c2 = (a[2] + ox, a[3] + oy)
            cx, cy = a[4] + ox, a[5] + oy
            out.append(("C",) + c1 + c2 + (cx, cy))
            last_c2 = c2
        elif up == "S":
            c1 = (2 * cx - prev_c2[0], 2 * cy - prev_c2[1]) if prev_c2 else (cx, cy)
            c2 = (a[0] + ox, a[1] + oy)
            cx, cy = a[2] + ox, a[3] + oy
            out.append(("C",) + c1 + c2 + (cx, cy))
            last_c2 = c2
        elif up in ("Q", "T"):
            if up == "Q":
                q = (a[0] + ox, a[1] + oy)
                ex, ey = a[2] + ox, a[3] + oy
            else:
                q = (2 * cx - prev_q[0], 2 * cy - prev_q[1]) if prev_q else (cx, cy)
                ex, ey = a[0] + ox, a[1] + oy
            c1 = (cx + 2.0 / 3.0 * (q[0] - cx), cy + 2.0 / 3.0 * (q[1] - cy))
            c2 = (ex + 2.0 / 3.0 * (q[0] - ex), ey + 2.0 / 3.0 * (q[1] - ey))
            out.append(("C",) + c1 + c2 + (ex, ey))
            cx, cy = ex, ey
            last_q = q
        elif up == "A":
            ex, ey = a[5] + ox, a[6] + oy
            segs = arc_to_cubics(cx, cy, a[0], a[1], a[2], a[3] != 0, a[4] != 0, ex, ey)
            if segs is None:
                out.append(("L", ex, ey))
            else:
                for s in segs:
                    out.append(("C",) + s)
            cx, cy = ex, ey
        elif up == "Z":
            out.append(("Z",))
            cx, cy = sx, sy
            after_close = True
    return out


def ellipse_commands(cx, cy, rx, ry):
    kx, ky = rx * KAPPA, ry * KAPPA
    return [
        ("M", cx + rx, cy),
        ("C", cx + rx, cy + ky, cx + kx, cy + ry, cx, cy + ry),
        ("C", cx - kx, cy + ry, cx - rx, cy + ky, cx - rx, cy),
        ("C", cx - rx, cy - ky, cx - kx, cy - ry, cx, cy - ry),
        ("C", cx + kx, cy - ry, cx + rx, cy - ky, cx + rx, cy),
        ("Z",),
    ]


def rect_commands(x, y, w, h, rx, ry):
    if rx is None and ry is None:
        rx = ry = 0.0
    elif rx is None:
        rx = ry
    elif ry is None:
        ry = rx
    rx = min(abs(rx), w / 2.0)
    ry = min(abs(ry), h / 2.0)
    if rx == 0 or ry == 0:
        return [("M", x, y), ("L", x + w, y), ("L", x + w, y + h), ("L", x, y + h), ("Z",)]
    kx, ky = rx * KAPPA, ry * KAPPA
    r, b = x + w, y + h
    out = [("M", x + rx, y)]
    if w > 2 * rx:
        out.append(("L", r - rx, y))
    out.append(("C", r - rx + kx, y, r, y + ry - ky, r, y + ry))
    if h > 2 * ry:
        out.append(("L", r, b - ry))
    out.append(("C", r, b - ry + ky, r - rx + kx, b, r - rx, b))
    if w > 2 * rx:
        out.append(("L", x + rx, b))
    out.append(("C", x + rx - kx, b, x, b - ry + ky, x, b - ry))
    if h > 2 * ry:
        out.append(("L", x, y + ry))
    out.append(("C", x, y + ry - ky, x + rx - kx, y, x + rx, y))
    out.append(("Z",))
    return out


def points(s):
    v = [float(t) for t in NUM_RE.findall(s)]
    return list(zip(v[0::2], v[1::2]))


def element_commands(el):
    tag = el.tag.rsplit("}", 1)[-1]
    g = el.attrib.get

    def f(k, default=0.0):
        v = g(k)
        return default if v is None else float(v)

    if tag == "path":
        return path_commands(g("d", ""))
    if tag == "circle":
        r = f("r")
        return ellipse_commands(f("cx"), f("cy"), r, r)
    if tag == "ellipse":
        return ellipse_commands(f("cx"), f("cy"), f("rx"), f("ry"))
    if tag == "rect":
        rx = float(g("rx")) if g("rx") is not None else None
        ry = float(g("ry")) if g("ry") is not None else None
        return rect_commands(f("x"), f("y"), f("width"), f("height"), rx, ry)
    if tag == "line":
        return [("M", f("x1"), f("y1")), ("L", f("x2"), f("y2"))]
    if tag in ("polyline", "polygon"):
        pts = points(g("points", ""))
        if not pts:
            return []
        out = [("M",) + pts[0]] + [("L",) + p for p in pts[1:]]
        if tag == "polygon":
            out.append(("Z",))
        return out
    if tag in ("svg", "g", "title", "desc"):
        return []
    raise SystemExit("unsupported SVG element <%s>" % tag)


def svg_commands(path):
    root = ET.parse(path).getroot()
    out = []
    for el in root.iter():
        if el is root:
            continue
        if "transform" in el.attrib:
            raise SystemExit("%s: transforms are not supported" % path)
        out.extend(element_commands(el))
    return out


def num(v):
    s = "%.3f" % v
    s = s.rstrip("0")
    if s.endswith("."):
        s += "0"
    if s in ("-0.0",):
        s = "0.0"
    return s


def fmt(c):
    if c[0] == "Z":
        return "Z"
    return "%s(%s)" % (c[0], ", ".join(num(v) for v in c[1:]))


def lucide_version(icons_dir):
    pkg = os.path.join(icons_dir, os.pardir, "package.json")
    try:
        with open(pkg, encoding="utf-8") as fh:
            m = re.search(r'"version"\s*:\s*"([^"]+)"', fh.read())
            if m:
                return m.group(1)
    except OSError:
        pass
    with open(os.path.join(icons_dir, ICONS[0][1] + ".svg"), encoding="utf-8") as fh:
        m = re.search(r"lucide-static v([0-9A-Za-z.+-]+)", fh.read())
    if not m:
        raise SystemExit("cannot determine lucide-static version")
    return m.group(1)


def main(argv):
    if len(argv) != 2:
        raise SystemExit("usage: python3 -I generate.py <lucide-static/icons>")
    icons_dir = argv[1]
    version = lucide_version(icons_dir)
    lines = []
    for name, lucide in ICONS:
        svg = os.path.join(icons_dir, lucide + ".svg")
        cmds = svg_commands(svg)
        if not cmds:
            raise SystemExit("%s: no drawing commands" % svg)
        lines.append('        "%s" => &[%s],' % (name, ", ".join(fmt(c) for c in cmds)))

    out = []
    out.append("//! Bundled fallback icon path data.")
    out.append("//!")
    out.append("//! Generated by generate.py from lucide-static %s (<https://lucide.dev>)." % version)
    out.append("//! Do not edit by hand. The icons are ISC licensed; see LICENSE-lucide.txt.")
    out.append("//! Each icon is stroke-only: width 2, round caps and joins, 24 x 24 view box.")
    out.append("")
    out.append("/// One drawing command in a 24 × 24 view box.")
    out.append("#[derive(Clone, Copy, Debug, PartialEq)]")
    out.append("pub(crate) enum C {")
    out.append("    M(f32, f32),")
    out.append("    L(f32, f32),")
    out.append("    C(f32, f32, f32, f32, f32, f32),")
    out.append("    Z,")
    out.append("}")
    out.append("")
    out.append("/// The commands of each icon, by the toolkit's icon name.")
    out.append("#[rustfmt::skip]")
    out.append("pub(crate) fn commands(name: &str) -> Option<&'static [C]> {")
    out.append("    use self::C::*;")
    out.append("    Some(match name {")
    out.extend(lines)
    out.append("        _ => return None,")
    out.append("    })")
    out.append("}")
    out.append("")

    dest = os.path.join(os.path.dirname(os.path.abspath(__file__)), "data.rs")
    with open(dest, "w", encoding="utf-8", newline="\n") as fh:
        fh.write("\n".join(out))
    print("wrote %d icons to %s" % (len(ICONS), dest))


if __name__ == "__main__":
    main(sys.argv)
