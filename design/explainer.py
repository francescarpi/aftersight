"""AfterSight explainer (`docs/explainer.mp4`): a hand-drawn sketch of the review flow with a
coding agent, drawn frame by frame with cairo and encoded with ffmpeg.

Needs `pip install cairocffi`, ffmpeg, and the fonts Kalam and Caveat (npm `@fontsource/kalam`,
`@fontsource/caveat`, converted to TTF) and Fira Code (`assets/fonts/`) installed.

python3 design/explainer.py frame T out.png     draw one frame
python3 design/explainer.py chunk A B out.mp4   render seconds [A, B) to a video file

The whole video is chunks 0-14, 14-28, 28-43, 43-57, 57-71 and 71-77, joined with ffmpeg's
concat demuxer (`-c copy`).
"""
import math
import subprocess
import sys

import cairocffi as cairo

W, H, FPS = 1920, 1080, 30
PAPER = (0.98, 0.968, 0.94)
INK = (0.16, 0.16, 0.2)
SOFT = (0.45, 0.45, 0.5)
VIOLET = (0.49, 0.33, 0.9)
GREEN = (0.1, 0.6, 0.3)
RED = (0.85, 0.2, 0.2)
AMBER = (0.88, 0.55, 0.05)
BLUE = (0.15, 0.4, 0.85)

HAND = "Kalam"
NOTE = "Caveat"
CODE = "Fira Code"

c = None  # the cairo context of the frame being drawn


# ---------- time ----------

def clamp(x, a=0.0, b=1.0):
    return max(a, min(b, x))


def seg(t, a, b):
    return clamp((t - a) / (b - a))


def ease(x):
    x = clamp(x)
    return x * x * (3 - 2 * x)


def pop(x):
    """Ease out with a little overshoot."""
    x = clamp(x)
    s = 1.7
    x -= 1
    return 1 + x * x * ((s + 1) * x + s)


def lerp(a, b, p):
    return a + (b - a) * p


# ---------- rough strokes ----------

def _seed(key):
    h = 2166136261
    for ch in str(key):
        h = ((h ^ ord(ch)) * 16777619) & 0xFFFFFFFF
    return h


def _noise(seed, d):
    a = (seed % 1000) / 159.0
    b = ((seed >> 10) % 1000) / 159.0
    return 0.6 * math.sin(d / 37.0 + a) + 0.4 * math.sin(d / 13.0 + b)


def dense(pts, closed=False):
    """Points every few pixels along a polyline."""
    if closed:
        pts = pts + [pts[0]]
    out = [pts[0]]
    for (x0, y0), (x1, y1) in zip(pts, pts[1:]):
        n = max(1, int(math.hypot(x1 - x0, y1 - y0) / 6))
        for i in range(1, n + 1):
            out.append((lerp(x0, x1, i / n), lerp(y0, y1, i / n)))
    return out


def rough(key, pts, width=3.0, color=INK, alpha=1.0, progress=1.0, closed=False, amp=1.6, smooth=False):
    if progress <= 0 or alpha <= 0:
        return
    p = pts if smooth else dense(pts, closed)
    seed = _seed(key)
    for pass_, (w, a, sd) in enumerate(((width, alpha, seed), (width * 0.55, alpha * 0.35, seed * 7 + 3))):
        line = []
        d = 0.0
        for i, (x, y) in enumerate(p):
            if i:
                d += math.hypot(x - p[i - 1][0], y - p[i - 1][1])
            j = p[min(i + 1, len(p) - 1)]
            k = p[max(i - 1, 0)]
            dx, dy = j[0] - k[0], j[1] - k[1]
            n = math.hypot(dx, dy) or 1
            off = amp * _noise(sd, d) + (0.8 if pass_ else 0)
            line.append((x - dy / n * off, y + dx / n * off, d))
        total = line[-1][2] or 1
        keep = [(x, y) for x, y, dd in line if dd <= total * progress]
        if len(keep) < 2:
            continue
        c.set_source_rgba(*color, a)
        c.set_line_width(w)
        c.set_line_cap(cairo.LINE_CAP_ROUND)
        c.set_line_join(cairo.LINE_JOIN_ROUND)
        c.move_to(*keep[0])
        for q in keep[1:]:
            c.line_to(*q)
        c.stroke()


def rect_pts(x, y, w, h, r=10):
    pts = []
    for cx, cy, a0 in ((x + w - r, y + r, -90), (x + w - r, y + h - r, 0), (x + r, y + h - r, 90), (x + r, y + r, 180)):
        for i in range(7):
            a = math.radians(a0 + i * 15)
            pts.append((cx + r * math.cos(a), cy + r * math.sin(a)))
    return pts


def rrect(key, x, y, w, h, r=12, **kw):
    rough(key, rect_pts(x, y, w, h, r), closed=True, **kw)


def fill(x, y, w, h, color, alpha=1.0, r=10):
    if alpha <= 0:
        return
    c.set_source_rgba(*color, alpha)
    c.move_to(*rect_pts(x, y, w, h, r)[0])
    for q in rect_pts(x, y, w, h, r)[1:]:
        c.line_to(*q)
    c.close_path()
    c.fill()


def circle_pts(x, y, r, n=40, start=0.0, turns=1.0):
    return [(x + r * math.cos(start + turns * 2 * math.pi * i / n), y + r * math.sin(start + turns * 2 * math.pi * i / n)) for i in range(n + 1)]


def dot(x, y, r, color, alpha=1.0):
    c.set_source_rgba(*color, alpha)
    c.arc(x, y, r, 0, 2 * math.pi)
    c.fill()


def check(key, x, y, s, color=GREEN, progress=1.0, width=4):
    rough(key, [(x - s, y), (x - s * 0.3, y + s * 0.7), (x + s, y - s * 0.8)], width=width, color=color, progress=progress, amp=0.8)


def arrow(key, pts, progress=1.0, color=INK, width=3.5):
    curve = bezier(*pts)
    rough(key, curve, width=width, color=color, progress=progress, smooth=True)
    if progress >= 0.98:
        (x0, y0), (x1, y1) = curve[-4], curve[-1]
        a = math.atan2(y1 - y0, x1 - x0)
        for da in (2.6, -2.6):
            rough(key + str(da), [(x1, y1), (x1 + 22 * math.cos(a + da), y1 + 22 * math.sin(a + da))], width=width, color=color, amp=0.5)


def bezier(p0, p1, p2, n=60):
    return [((1 - t) ** 2 * p0[0] + 2 * (1 - t) * t * p1[0] + t * t * p2[0],
             (1 - t) ** 2 * p0[1] + 2 * (1 - t) * t * p1[1] + t * t * p2[1]) for t in (i / n for i in range(n + 1))]


# ---------- text ----------

def font(face, size, bold=False):
    c.select_font_face(face, cairo.FONT_SLANT_NORMAL, cairo.FONT_WEIGHT_BOLD if bold else cairo.FONT_WEIGHT_NORMAL)
    c.set_font_size(size)


def text(s, x, y, size=28, face=HAND, bold=False, color=INK, alpha=1.0, anchor="l", reveal=1.0):
    if alpha <= 0 or not s:
        return 0
    font(face, size, bold)
    width = c.text_extents(s)[4]
    shown = s[: int(round(len(s) * clamp(reveal)))]
    if anchor == "c":
        x -= width / 2
    elif anchor == "r":
        x -= width
    c.set_source_rgba(*color, alpha)
    c.move_to(x, y)
    c.show_text(shown)
    return width


def text_w(s, size=28, face=HAND, bold=False):
    font(face, size, bold)
    return c.text_extents(s)[4]


# ---------- the story ----------

ROUND2 = 52.5
STEPS = [
    (5.0, 14.0, 1, "Your coding agent changes the code"),
    (14.0, 22.0, 2, "Then it asks you for a review, and waits"),
    (22.0, 34.0, 3, "Read each diff. Comment where you want a change"),
    (34.0, 43.0, 4, "Press  Space  when a file looks good"),
    (43.0, 52.0, 5, "Done? Close and notify the agent"),
    (52.0, 63.0, 6, "Next round: only what it touched comes back"),
    (63.0, 71.0, 7, "Nothing left to change? It suggests the commit"),
]

TERM = [
    (5.8, "prompt", "add retries to the HTTP client"),
    (8.4, "tool", "Editing src/client.rs"),
    (9.5, "tool", "Editing src/retry.rs"),
    (10.6, "tool", "Editing tests/retry.rs"),
    (12.0, "text", "Done. Let's get it reviewed."),
    (14.6, "call", "request_review"),
    (15.4, "wait", "Waiting for your review..."),
    (47.6, "mail", "1 comment on src/client.rs, line 4:"),
    (48.2, "quote", "\u201cUse a constant instead of 3\u201d"),
    (49.2, "tool", "Editing src/retry.rs"),
    (50.1, "tool", "Editing src/client.rs"),
    (51.4, "call", "request_review"),
    (52.1, "wait", "Waiting for your review..."),
    (65.0, "ok", "Review approved, no comments"),
    (66.2, "text", "Ready to commit:"),
    (66.9, "code", "feat: retry HTTP requests"),
    (68.0, "ask", "Shall I commit it?"),
]

FILES = {
    "client": ("M", "client.rs", "src/", AMBER),
    "retry": ("A", "retry.rs", "src/", GREEN),
    "tests": ("A", "retry.rs", "tests/", GREEN),
}
ORDER = ["client", "retry", "tests"]

# (time, reviewed files, selected file)
REVIEW = [
    (0.0, set(), "client"),
    (35.0, {"client"}, "retry"),
    (38.0, {"client", "retry"}, "tests"),
    (41.0, {"client", "retry", "tests"}, "tests"),
    (ROUND2, {"tests"}, "client"),
    (57.0, {"tests", "client"}, "retry"),
    (60.0, {"tests", "client", "retry"}, "retry"),
]
KEYS = [35.0, 38.0, 41.0, 57.0, 60.0]
# When "Close and notify agent" is clicked, and when there is something to tell the agent
# (a comment, or every file reviewed), so it can be.
END_CLICKS = [44.1, 63.1]
CAN_END = [(30.0, ROUND2), (60.0, 1e9)]

DIFFS = {
    ("client", 1): [
        (" ", 1, "use crate::retry::Retry;"),
        (" ", 2, ""),
        (" ", 3, "pub fn get(&self, url: &str) -> Res {"),
        ("-", 4, "    send(url)"),
        ("+", 4, "    Retry::new(3).run(|| send(url))"),
        (" ", 5, "}"),
    ],
    ("retry", 1): [
        ("+", 1, "pub struct Retry { max: u32 }"),
        ("+", 2, ""),
        ("+", 3, "impl Retry {"),
        ("+", 4, "    pub fn new(max: u32) -> Self {"),
        ("+", 5, "        Retry { max }"),
        ("+", 6, "    }"),
        ("+", 7, "    pub fn run<T>(&self, f: F) -> Res<T> {"),
        ("+", 8, "        // try up to `max` times"),
        ("+", 9, "    }"),
        ("+", 10, "}"),
    ],
    ("tests", 1): [
        ("+", 1, "#[test]"),
        ("+", 2, "fn retries_until_it_works() {"),
        ("+", 3, "    let ok = Retry::new(3).run(fail_twice);"),
        ("+", 4, "    assert!(ok.is_ok());"),
        ("+", 5, "}"),
    ],
    ("client", 2): [
        (" ", 1, "use crate::retry::{Retry, MAX_RETRIES};"),
        (" ", 2, ""),
        (" ", 3, "pub fn get(&self, url: &str) -> Res {"),
        ("-", 4, "    Retry::new(3).run(|| send(url))"),
        ("+", 4, "    Retry::new(MAX_RETRIES).run(|| send(url))"),
        (" ", 5, "}"),
    ],
    ("retry", 2): [
        ("+", 1, "pub const MAX_RETRIES: u32 = 3;"),
        ("+", 2, ""),
        (" ", 3, "pub struct Retry { max: u32 }"),
        (" ", 4, ""),
        (" ", 5, "impl Retry {"),
    ],
}

# The window: where it is, and when it is open.
WX, WY, WW, WH = 800, 160, 1060, 770
SIDE = 310
TX, TY, TW, TH = 60, 160, 690, 770
# "Close and notify agent", in the agent's bar.
END_BUTTON = (WX + WW - 260, WY + 72, 244, 37)


def window_shown(t):
    """0..1 open amount, and whether it is the first opening (drawn stroke by stroke)."""
    if t < 15.6:
        return 0.0, True
    if t < 44.6:
        return ease(seg(t, 15.6, 16.6)), True
    if t < 52.6:
        return 1 - ease(seg(t, 44.6, 45.4)), False
    if t < 63.6:
        return ease(seg(t, 52.6, 53.4)), False
    return 1 - ease(seg(t, 63.6, 64.4)), False


def review_state(t):
    i = max(k for k, e in enumerate(REVIEW) if e[0] <= t)
    now = REVIEW[i]
    before = REVIEW[i - 1] if i and now[0] != ROUND2 else now
    p = ease(seg(t, now[0], now[0] + 0.55))
    return before, now, p


def sidebar_layout(reviewed):
    """y of each file row and of the two section headers, relative to the list top."""
    y = 0
    out = {"todo": y}
    y += 8
    for f in ORDER:
        if f not in reviewed:
            out[f] = y
            y += 46
    y += 52
    out["done"] = y
    y += 8
    for f in ORDER:
        if f in reviewed:
            out[f] = y
            y += 46
    return out


# ---------- drawing ----------

def draw_caption(t):
    for a, b, n, s in STEPS:
        if a - 0.1 <= t < b:
            alpha = ease(seg(t, a, a + 0.5)) * (1 - ease(seg(t, b - 0.45, b)))
            dy = (1 - ease(seg(t, a, a + 0.5))) * 16
            cx, cy = 120, 86 + dy
            dot(cx, cy - 2, 34, VIOLET, alpha)
            text(str(n), cx, cy + 14, 44, NOTE, True, (1, 1, 1), alpha, "c")
            if "  Space  " in s:
                left, right = s.split("  Space  ")
                x = 175
                x += text(left, x, cy + 20, 64, NOTE, True, INK, alpha) + 18
                fill(x, cy - 34, 150, 58, (1, 1, 1), alpha, 9)
                rrect("capkey", x, cy - 34, 150, 58, 9, width=3, alpha=alpha)
                text("Space", x + 75, cy + 8, 36, CODE, True, VIOLET, alpha, "c")
                text(right, x + 168, cy + 20, 64, NOTE, True, INK, alpha)
            else:
                text(s, 175, cy + 20, 64, NOTE, True, INK, alpha)


def logo(x, y, s, progress=1.0, alpha=1.0):
    """The eye, sketched."""
    k = s / 100
    top = bezier((x - 46 * k, y), (x, y - 44 * k), (x + 46 * k, y), 30)
    bottom = bezier((x + 46 * k, y), (x, y + 44 * k), (x - 46 * k, y), 30)
    rough("eye-top" + str(s), top, width=3.5 * k + 1, color=VIOLET, alpha=alpha, progress=progress * 2, smooth=True)
    rough("eye-bot" + str(s), bottom, width=3.5 * k + 1, color=VIOLET, alpha=alpha, progress=progress * 2 - 1, smooth=True)
    rough("iris" + str(s), circle_pts(x, y, 15 * k), width=3 * k + 1, color=BLUE, alpha=alpha, progress=progress * 2 - 0.6, smooth=True)
    if progress > 0.8:
        dot(x, y, 6 * k, INK, alpha * seg(progress, 0.8, 1))


def draw_title(t):
    if t >= 5:
        return
    out = 1 - ease(seg(t, 4.2, 4.9))
    logo(960, 390, 180, ease(seg(t, 0.2, 1.6)), out)
    a = ease(seg(t, 1.2, 1.9)) * out
    text("AfterSight", 960, 590 + (1 - a) * 20, 120, NOTE, True, INK, a, "c")
    b = ease(seg(t, 2.0, 2.7)) * out
    text("See what your coding agent did, before you commit", 960, 690, 44, HAND, False, SOFT, b, "c")
    rough("title-line", bezier((700, 618), (960, 628), (1220, 612)), width=5, color=VIOLET, alpha=out * 0.8,
          progress=ease(seg(t, 1.7, 2.4)), smooth=True)


def draw_terminal(t):
    if t < 5.0 or t > 71.0:
        return
    a = ease(seg(t, 5.0, 5.5)) * (1 - ease(seg(t, 70.4, 71.0)))
    p = ease(seg(t, 5.0, 6.0))
    fill(TX, TY, TW, TH, (1, 1, 1), a * 0.85, 14)
    rrect("term", TX, TY, TW, TH, 14, width=3.5, alpha=a, progress=p)
    rough("term-bar", [(TX, TY + 56), (TX + TW, TY + 56)], width=2.5, alpha=a, progress=p)
    for i, col in enumerate((RED, AMBER, GREEN)):
        dot(TX + 30 + i * 26, TY + 28, 8, col, a * 0.8)
    text("Coding agent", TX + TW / 2, TY + 38, 30, HAND, True, SOFT, a, "c")

    lh = 40
    visible = [(i, line) for i, line in enumerate(TERM) if line[0] <= t]
    top = TY + 100
    rows = 16
    # Scroll so the newest line stays in sight.
    target = 0.0
    for i, (at, _, _) in visible:
        if i >= rows:
            target = lerp(target, (i - rows + 1) * lh, ease(seg(t, at, at + 0.35)))
    c.save()
    c.rectangle(TX + 4, TY + 60, TW - 8, TH - 64)
    c.clip()
    for i, (at, kind, s) in visible:
        y = top + i * lh - target
        la = a * ease(seg(t, at, at + 0.25))
        x = TX + 36
        if kind == "prompt":
            text(">", x, y, 30, CODE, True, VIOLET, la)
            text(s, x + 32, y, 30, HAND, True, INK, la, reveal=seg(t, at, at + 1.6))
        elif kind == "tool":
            dot(x + 8, y - 9, 6, AMBER, la)
            text(s, x + 30, y, 28, HAND, False, INK, la)
        elif kind == "text":
            text(s, x, y, 28, HAND, False, INK, la)
        elif kind == "call":
            dot(x + 8, y - 9, 6, VIOLET, la)
            text(s, x + 30, y, 25, CODE, False, VIOLET, la)
            text("(AfterSight)", x + 30 + text_w(s, 25, CODE) + 12, y, 26, HAND, False, SOFT, la)
        elif kind == "wait":
            nxt = next((n for n, _, _ in TERM if n > at), 1e9)
            if t < nxt:
                spin = t * 5
                rough("spin", circle_pts(x + 8, y - 9, 9, 20, spin, 0.7), width=3, color=VIOLET, alpha=la, smooth=True, amp=0.3)
            else:
                check("w" + str(i), x + 8, y - 9, 9, GREEN, 1, 3)
            text(s, x + 30, y, 28, HAND, False, SOFT if t >= nxt else INK, la)
        elif kind == "mail":
            envelope(x + 8, y - 10, 0.55, la)
            text(s, x + 30, y, 28, HAND, True, INK, la)
        elif kind == "quote":
            text(s, x + 30, y, 28, HAND, False, VIOLET, la)
        elif kind == "ok":
            check("ok", x + 8, y - 10, 11, GREEN, ease(seg(t, at, at + 0.5)), 4)
            text(s, x + 30, y, 28, HAND, True, GREEN, la)
        elif kind == "code":
            text(s, x + 30, y, 25, CODE, False, INK, la)
        elif kind == "ask":
            text(s, x, y, 28, HAND, True, INK, la)
            if int(t * 2) % 2 == 0:
                fill(x + text_w(s, 28, HAND, True) + 10, y - 24, 12, 28, INK, la, 2)
    c.restore()


def envelope(x, y, s, alpha):
    w, h = 44 * s, 30 * s
    fill(x - w / 2, y - h / 2, w, h, (1, 1, 1), alpha, 3)
    rrect("env" + str(s), x - w / 2, y - h / 2, w, h, 3, width=2.5, color=VIOLET, alpha=alpha, amp=0.4)
    rough("envv" + str(s), [(x - w / 2, y - h / 2), (x, y + h * 0.1), (x + w / 2, y - h / 2)], width=2.5, color=VIOLET, alpha=alpha, amp=0.4)


def draw_window(t):
    open_, first = window_shown(t)
    if open_ <= 0:
        return
    if first:
        outline = ease(seg(t, 15.6, 16.9))
        inner = ease(seg(t, 16.4, 17.2))
        scale = 1.0
        alpha = 1.0
    else:
        outline, inner = 1.0, 1.0
        scale = lerp(0.85, 1.0, open_)
        alpha = open_
    c.push_group()
    cx, cy = WX + WW / 2, WY + WH / 2
    c.translate(cx, cy)
    c.scale(scale, scale)
    c.translate(-cx, -cy)
    window_body(t, outline, inner)
    c.pop_group_to_source()
    c.paint_with_alpha(alpha)


def window_body(t, outline, inner):
    round2 = t >= ROUND2
    fill(WX, WY, WW, WH, (1, 1, 1), 0.95 * min(1, outline * 2), 16)
    rrect("win", WX, WY, WW, WH, 16, width=4, progress=outline)
    rough("win-top", [(WX, WY + 64), (WX + WW, WY + 64)], width=2.5, progress=outline)
    a = inner
    # Top bar.
    logo(WX + 46, WY + 32, 40, 1, a)
    text("my-app", WX + 82, WY + 30, 28, HAND, True, INK, a)
    text("main", WX + 82, WY + 54, 20, HAND, False, SOFT, a)
    seg_x = WX + WW - 300
    fill(seg_x, WY + 16, 130, 34, VIOLET, 0.15 * a, 8)
    rrect("segA", seg_x, WY + 16, 270, 34, 8, width=2, color=SOFT, alpha=a, amp=0.6)
    text("Unified", seg_x + 65, WY + 41, 21, HAND, True, VIOLET, a, "c")
    text("Side by side", seg_x + 200, WY + 41, 21, HAND, False, SOFT, a, "c")
    # The agent's bar.
    _, now, _ = review_state(t)
    done = len(now[1]) == 3
    by = WY + 64
    fill(WX + 2, by + 2, WW - 4, 50, VIOLET, 0.12 * a, 0)
    rough("agent-bar", [(WX, by + 52), (WX + WW, by + 52)], width=2, color=VIOLET, alpha=a * 0.6)
    if done:
        msg, sub = "All reviewed", "close to let the agent know"
    elif round2:
        msg, sub = "Agent waiting", "\u201cUse a constant for the retry count\u201d"
    else:
        msg, sub = "Agent waiting", "\u201cAdd retries to the HTTP client\u201d"
    if done:
        check("barcheck", WX + 30, by + 26, 9, GREEN, 1, 3)
    else:
        dot(WX + 30, by + 26, 7 + 1.5 * math.sin(t * 5), VIOLET, a)
    w = text(msg, WX + 50, by + 35, 26, HAND, True, VIOLET, a)
    text(sub, WX + 50 + w + 14, by + 35, 24, HAND, False, INK, a)
    # Faint until there is something to tell the agent.
    bx, y, bw, bh = END_BUTTON
    on = max(ease(seg(t, on, on + 0.4)) for on, off in CAN_END if t < off)
    pressed = any(k <= t < k + 0.2 for k in END_CLICKS)
    fill(bx, y, bw, bh, INK if pressed else VIOLET, a * lerp(0.3, 1.0, on), 8)
    text("Close and notify agent", bx + bw / 2, y + 26, 22, HAND, True, (1, 1, 1), a, "c")

    sidebar(t, a)
    diff_area(t, a)
    keycap(t, a)


def sidebar(t, a):
    top = WY + 116
    rough("side", [(WX + SIDE, top), (WX + SIDE, WY + WH)], width=2.5, alpha=a)
    before, now, p = review_state(t)
    round2 = t >= ROUND2
    # Progress.
    n = lerp(len(before[1]), len(now[1]), p)
    text(f"{len(now[1]) if p > 0.5 else len(before[1])} of 3 reviewed", WX + 24, top + 40, 24, HAND, True, INK, a)
    bx, bw = WX + 24, SIDE - 48
    fill(bx, top + 54, bw, 12, SOFT, 0.15 * a, 6)
    fill(bx, top + 54, max(12, bw * n / 3), 12, GREEN if n > 2.99 else VIOLET, 0.85 * a, 6)
    # Sections and files.
    l0, l1 = sidebar_layout(before[1]), sidebar_layout(now[1])
    list_top = top + 104
    for key, label in (("todo", "TO REVIEW"), ("done", "REVIEWED")):
        y = list_top + lerp(l0[key], l1[key], p)
        text(label, WX + 24, y, 19, HAND, True, SOFT, a)
    for f in ORDER:
        y = list_top + lerp(l0[f], l1[f], p) + 36
        reviewed = f in now[1] if p > 0.5 else f in before[1]
        selected = (now[2] if p > 0.5 else before[2]) == f
        if selected:
            fill(WX + 12, y - 28, SIDE - 24, 40, VIOLET, 0.13 * a, 8)
        letter, name, folder, col = FILES[f]
        # The round "reviewed" box.
        rough("box" + f, circle_pts(WX + 36, y - 8, 10, 24), width=2.2, color=GREEN if reviewed else SOFT, alpha=a, smooth=True, amp=0.4)
        if reviewed:
            check("rc" + f, WX + 36, y - 8, 6, GREEN, 1, 2.6)
        text(letter, WX + 60, y, 22, CODE, True, col, a)
        w = text(name, WX + 84, y, 24, HAND, not reviewed, SOFT if reviewed else INK, a)
        text(folder, WX + 84 + w + 8, y, 19, HAND, False, SOFT, a)
        # Changed since review (round 2), and a comment on it (round 1).
        if round2 and not reviewed and f in ("client", "retry"):
            dot(WX + SIDE - 34, y - 8, 6, AMBER, a)
        if not round2 and f == "client" and t >= 30.0:
            bubble(WX + SIDE - 36, y - 9, 0.6, a * ease(seg(t, 30.0, 30.4)))


def bubble(x, y, s, alpha):
    if alpha <= 0:
        return
    w, h = 34 * s, 26 * s
    fill(x - w / 2, y - h / 2, w, h, VIOLET, alpha, 6 * s)
    c.set_source_rgba(*VIOLET, alpha)
    c.move_to(x - w * 0.2, y + h / 2 - 1)
    c.line_to(x - w * 0.35, y + h / 2 + 9 * s)
    c.line_to(x + w * 0.05, y + h / 2 - 1)
    c.fill()
    for i in (-1, 0, 1):
        dot(x + i * 8 * s, y, 2.2 * s, (1, 1, 1), alpha)


def diff_area(t, a):
    before, now, p = review_state(t)
    round2 = t >= ROUND2
    rnd = 2 if round2 else 1
    sel_now, sel_before = now[2], before[2]
    # Cross-fade when the selection changes.
    for sel, w in ((sel_before, 1 - p), (sel_now, p)) if sel_before != sel_now else ((sel_now, 1.0),):
        if w > 0.01:
            diff_view(t, sel, rnd, a * w, now, before, p)


def diff_view(t, sel, rnd, a, now, before, p):
    x0 = WX + SIDE + 24
    top = WY + 116
    letter, name, folder, col = FILES[sel]
    text(folder + name, x0, top + 40, 26, CODE, False, INK, a)
    reviewed = sel in now[1] if p > 0.5 else sel in before[1]
    bx = WX + WW - 150
    fill(bx, top + 14, 126, 36, GREEN if reviewed else (1, 1, 1), (0.2 if reviewed else 0.0) * a + 0.001, 8)
    rrect("revbtn" + sel, bx, top + 14, 126, 36, 8, width=2, color=GREEN if reviewed else SOFT, alpha=a, amp=0.5)
    if reviewed:
        check("rb" + sel, bx + 20, top + 32, 6, GREEN, 1, 2.6)
    text("Reviewed", bx + 74, top + 40, 21, HAND, True, GREEN if reviewed else SOFT, a, "c")
    rough("diffhead" + sel, [(WX + SIDE, top + 66), (WX + WW, top + 66)], width=1.8, color=SOFT, alpha=a * 0.6)

    lines = DIFFS[(sel, rnd)]
    lh = 40
    y = top + 112
    comment = sel == "client" and rnd == 1
    box_h = 118
    open_box = ease(seg(t, 26.0, 26.6)) if comment and t < ROUND2 else 0
    hover = comment and 24.8 <= t
    for i, (kind, num, code) in enumerate(lines):
        bg = {"+": GREEN, "-": RED}.get(kind)
        if bg:
            fill(WX + SIDE + 6, y - 28, WW - SIDE - 12, lh - 2, bg, 0.12 * a, 4)
        num_s = str(num)
        text(num_s, x0 + 40, y, 21, CODE, False, SOFT, a, "r")
        if kind != " ":
            text(kind, x0 + 56, y, 22, CODE, True, bg, a)
        text(code, x0 + 80, y, 22, CODE, False, INK, a)
        if comment and i == 4:
            if hover:
                hp = pop(seg(t, 24.8, 25.2))
                fill(x0 - 18, y - 24, 28 * hp, 28 * hp, VIOLET, a, 6)
                text("+", x0 - 4, y - 3, 26 * hp, CODE, True, (1, 1, 1), a, "c")
            if open_box > 0:
                comment_box(t, x0 + 20, y + 16, WX + WW - x0 - 50, box_h * open_box, a, open_box)
            y += (box_h + 10) * open_box
        y += lh


def comment_box(t, x, y, w, h, a, p):
    fill(x, y, w, h, (1, 0.99, 0.95), a, 10)
    rrect("cbox", x, y, w, h, 10, width=2.5, color=VIOLET, alpha=a, progress=p)
    if p < 0.95:
        return
    text("Comment on line 4", x + 18, y + 34, 21, HAND, True, VIOLET, a)
    typed = seg(t, 26.9, 29.2)
    msg = "Use a constant instead of 3"
    text(msg, x + 18, y + 74, 30, HAND, False, INK, a, reveal=typed)
    if typed < 1 and int(t * 3) % 2 == 0:
        fill(x + 22 + text_w(msg[: int(len(msg) * typed)], 30), y + 48, 3, 32, INK, a, 1)
    saved = t >= 30.0
    if not saved:
        flash = 1 + 0.12 * pop(seg(t, 29.6, 30.0)) * (1 - seg(t, 29.8, 30.0))
        bw = 92 * flash
        fill(x + w - bw - 18, y + h - 48, bw, 34, VIOLET, a, 8)
        text("Save", x + w - bw / 2 - 18, y + h - 24, 22, HAND, True, (1, 1, 1), a, "c")
    else:
        text("Draft: sent when you close and notify", x + w - 18, y + h - 22, 21, HAND, False, SOFT, a, "r")


def keycap(t, a):
    for k in KEYS:
        if k - 0.05 <= t < k + 1.3:
            s = pop(seg(t, k, k + 0.35))
            fade = 1 - seg(t, k + 0.9, k + 1.3)
            x, y = WX + WW - 120, WY + WH - 110
            c.save()
            c.translate(x, y)
            c.scale(s, s)
            fill(-85, -38, 170, 76, (1, 1, 1), a * fade, 14)
            rrect("key" + str(k), -85, -38, 170, 76, 14, width=3.5, color=VIOLET, alpha=a * fade)
            text("Space", 0, 14, 42, CODE, True, VIOLET, a * fade, "c")
            c.restore()
            text("reviewed!", x, y + 76, 30, NOTE, True, GREEN, a * fade, "c")


def cursor(t):
    """The mouse: for the comment, and to end each review."""
    for k in END_CLICKS:
        if k - 1.5 <= t < k + 0.6:
            p = ease(seg(t, k - 1.5, k - 0.3))
            bx, by, bw, bh = END_BUTTON
            x, y = lerp(1600, bx + bw * 0.6, p), lerp(800, by + bh * 0.6, p)
            pointer(x, y, ease(seg(t, k - 1.5, k - 1.1)) * (1 - ease(seg(t, k + 0.3, k + 0.6))), t, [k])
    keys = [(23.2, (1700, 980)), (24.6, (WX + SIDE + 32, WY + 116 + 112 + 4 * 40 - 12)), (30.0, (WX + SIDE + 32, WY + 116 + 112 + 4 * 40 - 12)),
            (29.0, None)]
    if not (23.2 <= t < 31.5):
        return
    start, (x1, y1) = keys[0]
    (t2, (x2, y2)) = keys[1]
    # Move to the "+", click, stay while typing, then to Save and away.
    save = (WX + WW - 100, WY + 116 + 112 + 4 * 40 + 16 + 118 - 31)
    if t < t2:
        p = ease(seg(t, start, t2))
        x, y = lerp(x1, x2, p), lerp(y1, y2, p) - math.sin(p * math.pi) * 60
    elif t < 28.9:
        x, y = x2, y2
    else:
        p = ease(seg(t, 28.9, 29.6))
        x, y = lerp(x2, save[0], p), lerp(y2, save[1], p)
    alpha = ease(seg(t, 23.2, 23.6)) * (1 - ease(seg(t, 30.6, 31.4)))
    pointer(x, y, alpha, t, (25.6, 29.8))


def pointer(x, y, alpha, t, clicks):
    """The arrow, with a ring that spreads at each click."""
    for click in clicks:
        if click <= t < click + 0.5:
            r = 10 + 40 * seg(t, click, click + 0.5)
            rough("click" + str(click), circle_pts(x, y, r, 30), width=3, color=VIOLET, alpha=alpha * (1 - seg(t, click, click + 0.5)), smooth=True, amp=0.5)
    pts = [(x, y), (x, y + 38), (x + 10, y + 29), (x + 18, y + 45), (x + 24, y + 42), (x + 16, y + 27), (x + 29, y + 26)]
    c.set_source_rgba(1, 1, 1, alpha)
    c.move_to(*pts[0])
    for q in pts[1:]:
        c.line_to(*q)
    c.close_path()
    c.fill()
    rough("cursor", pts, width=2.8, alpha=alpha, closed=True, amp=0.4)


def draw_flights(t):
    # Step 2: the request goes from the agent to the window.
    if 14.8 <= t < 18.0:
        p = ease(seg(t, 14.8, 15.6))
        fade = 1 - seg(t, 17.2, 18.0)
        c.push_group()
        arrow("req", ((505, TY + 100 + 5 * 40 - 8), (700, 600), (WX + 36, WY + 96)), p, VIOLET, 4)
        text("opens AfterSight", 560, 640, 40, NOTE, True, VIOLET, p, "c")
        c.pop_group_to_source()
        c.paint_with_alpha(fade)
    # Step 5: the comment goes to the agent.
    if 45.2 <= t < 47.8:
        p = ease(seg(t, 45.2, 47.6))
        path = bezier((WX + WW / 2, WY + WH / 2), (1000, 120), (TX + 120, TY + 100 + 7 * 40 - 10), 80)
        x, y = path[int(p * (len(path) - 1))]
        s = 2.4 - 1.6 * p
        rough("trail", path[: int(p * (len(path) - 1)) + 1], width=2.5, color=VIOLET, alpha=0.35 * (1 - seg(t, 47.2, 47.8)), smooth=True, amp=0.3)
        envelope(x, y, s, 1 - seg(t, 47.4, 47.8))
    if 45.3 <= t < 51.6:
        a = ease(seg(t, 45.3, 45.9)) * (1 - ease(seg(t, 51.0, 51.6)))
        text("The window closes", WX + WW / 2, WY + WH / 2 + 120, 48, NOTE, True, SOFT, a, "c")
        text("and your comments go to the agent", WX + WW / 2, WY + WH / 2 + 175, 40, NOTE, False, SOFT, a, "c")
    # Step 7: approved.
    if 64.6 <= t < 71.0:
        a = 1 - ease(seg(t, 70.4, 71.0))
        p = ease(seg(t, 64.6, 65.6))
        cx, cy = 1330, 520
        rough("bigcircle", circle_pts(cx, cy, 150, 60, -1.6, 1.05), width=6, color=GREEN, alpha=a, progress=p, smooth=True, amp=2.5)
        check("bigcheck", cx, cy + 10, 80, GREEN, ease(seg(t, 65.3, 66.0)), 10)
        text("Approved", cx, cy + 230, 64, NOTE, True, GREEN, a * ease(seg(t, 65.6, 66.2)), "c")


def draw_end(t):
    if t < 71.0:
        return
    a = ease(seg(t, 71.0, 71.7)) * (1 - ease(seg(t, 76.4, 77.0)))
    logo(960, 260, 120, ease(seg(t, 71.0, 72.2)), a)
    text("Set it up once:", 960, 450, 56, NOTE, True, INK, a, "c")
    cmd = "aftersight mcp install"
    w = text_w(cmd, 44, CODE) + 80
    fill(960 - w / 2, 490, w, 90, (1, 1, 1), a, 14)
    rrect("cmd", 960 - w / 2, 490, w, 90, 14, width=3.5, color=VIOLET, alpha=a, progress=ease(seg(t, 71.6, 72.4)))
    text(cmd, 960, 550, 44, CODE, False, INK, a, "c", reveal=seg(t, 72.2, 73.4))
    text("Claude Code, Codex, opencode, Gemini CLI, Copilot CLI, Cursor", 960, 650, 32, HAND, False, SOFT,
         a * ease(seg(t, 73.4, 74.0)), "c")
    text("github.com/francescarpi/aftersight", 960, 800, 44, HAND, True, VIOLET, a * ease(seg(t, 74.0, 74.6)), "c")


DURATION = 77.0


def frame(surface, t):
    global c
    c = cairo.Context(surface)
    c.set_source_rgb(*PAPER)
    c.paint()
    draw_title(t)
    draw_caption(t)
    draw_terminal(t)
    draw_window(t)
    draw_flights(t)
    cursor(t)
    draw_end(t)


def main():
    surface = cairo.ImageSurface(cairo.FORMAT_RGB24, W, H)
    if sys.argv[1] == "frame":
        frame(surface, float(sys.argv[2]))
        surface.write_to_png(sys.argv[3])
        return
    a, b, out = float(sys.argv[2]), float(sys.argv[3]), sys.argv[4]
    tmp = out[:-4] + ".part.mp4"
    ff = subprocess.Popen(
        ["ffmpeg", "-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "bgr0", "-s", f"{W}x{H}", "-r", str(FPS), "-i", "-",
         "-c:v", "libx264", "-preset", "veryfast", "-crf", "18", "-pix_fmt", "yuv420p", tmp],
        stdin=subprocess.PIPE,
    )
    for i in range(round(a * FPS), round(b * FPS)):
        frame(surface, i / FPS)
        surface.flush()
        ff.stdin.write(bytes(surface.get_data()))
    ff.stdin.close()
    if ff.wait() == 0:
        import os
        os.replace(tmp, out)
    else:
        sys.exit("ffmpeg failed")


if __name__ == "__main__":
    main()
