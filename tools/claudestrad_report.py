#!/usr/bin/env python3
"""Builds the page that sets bemu's screens against the photos of real CPCs, for CLAUDESTRAD's tests.

    (cd ../rust.cpcdemotools && cargo build --release -p cpclib-ocr --example ocr_dump)   # cpclib's OCR
    cargo test --release --test it claudestrad:: -- --include-ignored     # bemu's screens: target/claudestrad/
    python3 tools/claudestrad_report.py [OUT_DIR] [--fragment]       # default: target/claudestrad_report

With --fragment the page is only the title, the style and <main> (no <html>, <head> or <body>), the
form a page host that adds its own skeleton wants (the artifact page of the project is published so).

Needs Python 3 with Pillow, and ffmpeg (to read the AVIF photos). Writes OUT_DIR/index.html (one
block per program: the photos, bemu's screens, CLAUDESTRAD's, the transcribed lines against what bemu
printed), OUT_DIR/img/ (the pictures it uses) and OUT_DIR/data.json.

The verdicts (green: the real screen and bemu agree, red: they differ, grey: not compared) are written
by hand in tests/fixtures/claudestrad/report/verdicts.json, with the page's introduction and a note
per program:
  "verdicts": {"CASE|crtcN": ["ok" | "bad" | "unclear" | "none", "why"], ...}
  "notes":    {"CASE": "text under the program's title"}
  "intro":    ["paragraph", ...]
  "skip":     ["CASE", ...]   (references that are not a program of the suite)
A photo is judged by the verdict of the machine it names (`crtcN`, `6128plus`). Without one, a
photo or a tile is grey ("not compared").
"""
import html, json, os, re, subprocess, sys
from PIL import Image, ImageOps

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
FIX = ROOT + '/tests/fixtures/claudestrad'
PH, REF, TR = FIX + '/photos', FIX + '/refs', FIX + '/truth'
OUR = ROOT + '/target/claudestrad'
# cpclib-ocr's example, built in the sibling cpclib checkout
OCR = os.path.join(os.path.dirname(ROOT), 'rust.cpcdemotools', 'target', 'release', 'examples', 'ocr_dump')
ARGS = [a for a in sys.argv[1:] if not a.startswith('--')]
FRAGMENT = '--fragment' in sys.argv
OUT = ARGS[0] if ARGS else ROOT + '/target/claudestrad_report'
JS = json.load(open(FIX + '/report/verdicts.json'))
V, NOTES, INTRO = JS['verdicts'], JS['notes'], JS['intro']
COL = {'ok': (31, 157, 85), 'bad': (217, 45, 32), 'none': (138, 143, 152)}
LAB = {'ok': 'Matches bemu', 'bad': 'Does not match bemu', 'none': 'Not compared'}
MACHINES = ('crtc0', 'crtc1', 'crtc2', '6128plus')
e = html.escape


def state(s):
    return s if s in ('ok', 'bad') else 'none'


def machine_of(name):
    m = re.match(r'(crtc\d|6128plus)(_sans_m4|_m4)?', name)
    if not m:
        return 'machine not named'
    return m.group(1).upper().replace('CRTC', 'CRTC ') + (' + M4' if m.group(2) == '_m4' else (' no M4' if m.group(2) else ''))


def verdict(case, machine):
    """The verdict of `case` on `machine` (`crtcN`, `6128plus`), or `?` for a photo that names none."""
    v = V.get(f'{case}|{machine}')
    if v:
        return v[0], v[1]
    q = V.get(f'{case}|?')
    if q and len(q) > 2 and q[2] == machine:
        return q[0], q[1]
    return 'none', 'No photo of this machine, or not compared.'


def photo_verdict(case, name):
    m = re.search(r'crtc(\d)', name)
    machine = ('crtc' + m.group(1)) if m else ('6128plus' if '6128plus' in name else '?')
    if machine == '?':
        q = V.get(f'{case}|?')
        return (q[0], q[1]) if q else ('none', 'Not compared.')
    return verdict(case, machine)


def ocr(path):
    out = subprocess.run([OCR, path], capture_output=True, text=True).stdout.split('\n')
    return out[1:]


def squash(line):
    return ' '.join(line.split())


def near(line, got):
    if not got:
        return None
    for g in got:
        if g.startswith(line[:8]):
            return g
    key = line.split(' ')[0]
    for g in got:
        if g.startswith(key):
            return g
    return None


def collect():
    os.makedirs(OUT + '/img', exist_ok=True)
    names = set(os.path.basename(f).rsplit('_', 1)[0] for f in os.listdir(REF))
    names |= set(d for d in os.listdir(PH) if os.listdir(PH + '/' + d))
    cases = sorted(names - set(JS.get('skip', [])))
    out = []
    for c in cases:
        files = [f for f in sorted(os.listdir(PH + '/' + c)) if f.lower().endswith(('.avif', '.png'))] if os.path.isdir(PH + '/' + c) else []
        pick, seen = [], set()
        for f in files:  # one photo per machine first, then up to three
            k = machine_of(f)
            if k not in seen:
                seen.add(k)
                pick.append(f)
        pick += [f for f in files if f not in pick][:max(0, 3 - len(pick))]
        photos = []
        for f in pick[:3]:
            stem = os.path.splitext(f)[0]
            dst = f'{OUT}/img/{c}_{stem}.jpg'
            if not os.path.exists(dst):
                subprocess.run(['ffmpeg', '-loglevel', 'error', '-y', '-i', f'{PH}/{c}/{f}', '-vf', 'scale=900:-1', '-q:v', '4', dst], check=True)
            photos.append((machine_of(f), f'img/{os.path.basename(dst)}', stem))

        def strip(dirp, tag, bordered):
            tiles = [(m, f'{dirp}/{c}_{m}.png') for m in MACHINES if os.path.exists(f'{dirp}/{c}_{m}.png')]
            if not tiles:
                return None, []
            w, ims = 520, []
            for m, p in tiles:
                im = Image.open(p).convert('RGB')
                # bemu draws each CPC line once: double the lines to give the monitor's 4:3 picture
                h = int(w * 544 / 768) if im.width == 768 else int(im.height * w / im.width)
                im = im.resize((w, h), Image.NEAREST)
                if bordered:
                    im = ImageOps.expand(im, border=9, fill=COL[state(verdict(c, m)[0])])
                ims.append(im)
            canvas = Image.new('RGB', (sum(i.width for i in ims) + 8 * (len(ims) - 1), max(i.height for i in ims)), (20, 20, 20))
            x = 0
            for im in ims:
                canvas.paste(im, (x, 0))
                x += im.width + 8
            name = f'img/{c}_{tag}.jpg'
            canvas.save(f'{OUT}/{name}', quality=82)
            return name, [m for m, _ in tiles]

        bemu, tiles = strip(OUR, 'bemu', True)
        refstrip, _ = strip(REF, 'claudestrad', False)
        diff = []  # bemu against CLAUDESTRAD, the first machine whose text differs
        for m in tiles:
            r, p = f'{REF}/{c}_{m}.png', f'{OUR}/{c}_{m}.png'
            if not os.path.exists(r):
                continue
            a = [l for l in map(squash, ocr(r)) if l]
            b = [l for l in map(squash, ocr(p)) if l]
            if a == b or len(a) < 4 or sum(1 for l in a if '?' in l) > 2:
                continue
            diff.append((m, [l for l in a if l not in b][:6], [l for l in b if l not in a][:6]))
            break
        truth = []
        for f in sorted(os.listdir(TR)):
            if f.startswith(c + '_') and f.endswith('.txt') and 'profile' not in f:
                lab = f[len(c) + 1:-4]
                p = f'{OUR}/{c}_{lab}.png'
                got = [squash(l) for l in ocr(p)] if os.path.exists(p) else None
                truth.append((lab, [l.strip() for l in open(f'{TR}/{f}') if l.strip()], got))
        out.append(dict(case=c, tilev=[(m,) + verdict(c, m) for m in tiles], photos=photos, strip=bemu,
                        refstrip=refstrip, diff=diff, truth=truth))
    json.dump(out, open(OUT + '/data.json', 'w'), indent=1)
    return out


CSS = '''
:root{--bg:#f6f5f2;--fg:#1d2128;--mut:#5a6270;--line:#d9d6cf;--card:#fff;--ok:#1f9d55;--bad:#d92d20;--grey:#8a8f98;--okbg:#e4f3e9;--badbg:#fbe7e5;--link:#1a56b0;--font:"IBM Plex Sans",system-ui,sans-serif;--mono:"IBM Plex Mono",ui-monospace,monospace}
@media (prefers-color-scheme:dark){:root:not([data-theme="light"]){--bg:#14171c;--fg:#e6e8ec;--mut:#9aa3b0;--line:#2b313a;--card:#1b2028;--okbg:#17301f;--badbg:#3a1b19;--link:#8ab4ff;color-scheme:dark}}
:root[data-theme="dark"]{--bg:#14171c;--fg:#e6e8ec;--mut:#9aa3b0;--line:#2b313a;--card:#1b2028;--okbg:#17301f;--badbg:#3a1b19;--link:#8ab4ff;color-scheme:dark}
body{background:var(--bg);color:var(--fg);font-family:var(--font);font-size:15px;line-height:1.5;padding-block:24px;padding-left:max(16px,env(safe-area-inset-left,0px));padding-right:max(16px,env(safe-area-inset-right,0px))}
main{max-width:1200px;margin:0 auto}
h1{font-size:28px;margin:0 0 8px;text-wrap:balance}
header p{max-width:70ch;color:var(--mut);margin:4px 0}
nav{display:flex;flex-wrap:wrap;gap:6px;margin:18px 0 8px}
nav a{font-family:var(--mono);font-size:12px;padding:3px 8px;border:1px solid var(--line);border-radius:4px;color:var(--link);text-decoration:none;background:var(--card)}
section{border-top:1px solid var(--line);padding-block:28px;display:flex;flex-direction:column;gap:14px;min-width:0}
h2{font-family:var(--mono);font-size:20px;margin:0}
h4{margin:10px 0 0;font-size:14px}
.note{margin:0;max-width:80ch}
.photos{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,340px),1fr));gap:12px}
figure{margin:0;min-width:0}
figure img{display:block;width:100%;height:auto;border:1px solid var(--line);border-radius:4px;background:#000}
figure.ok img{border:6px solid var(--ok)}figure.bad img{border:6px solid var(--bad)}figure.none img{border:6px solid var(--grey)}
.tag{display:inline-block;font-size:11px;padding:1px 6px;border-radius:3px;font-weight:600;margin-right:4px;color:#fff}
.tag.ok{background:var(--ok)}.tag.bad{background:var(--bad)}.tag.none{background:var(--grey)}
.legend{display:flex;flex-wrap:wrap;gap:10px;margin:12px 0}
figcaption{font-size:13px;color:var(--mut);margin-top:4px;overflow-wrap:anywhere}
figcaption span{font-family:var(--mono);font-size:11px}
.strip img{image-rendering:pixelated}
table{border-collapse:collapse;width:100%;font-family:var(--mono);font-size:12.5px;display:block;overflow-x:auto}
th,td{text-align:left;padding:4px 10px;border-bottom:1px solid var(--line);white-space:pre}
th{color:var(--mut);font-weight:500}
tr.ok td:last-child{color:var(--ok)}tr.bad td{background:var(--badbg)}tr.bad td:last-child{color:var(--bad)}tr.ok td{background:var(--okbg)}
.na{color:var(--mut)}
'''


def page(data):
    blocks = []
    for d in data:
        c = d['case']
        photos = ''.join(
            f'<figure class="{state(photo_verdict(c, n)[0])}"><a href="{p}" target="_blank"><img loading="lazy" src="{p}" alt="Photo of a real CPC running {c}"></a>'
            f'<figcaption><b class="tag {state(photo_verdict(c, n)[0])}">{LAB[state(photo_verdict(c, n)[0])]}</b> <b>Real:</b> {e(m)}<br>{e(photo_verdict(c, n)[1])}<br><span>{e(n)}</span></figcaption></figure>'
            for m, p, n in d['photos']) or '<p class="na">No photo of a real machine for this program.</p>'
        strip = ''
        if d['strip']:
            tags = ' '.join(f'<span class="tag {state(s)}">{e(m.upper().replace("CRTC", "CRTC "))}: {LAB[state(s)].lower()}</span>' for m, s, t in d['tilev'])
            notes = ' '.join(e(f'{m.upper().replace("CRTC", "CRTC ")}: {t}') for m, s, t in d['tilev'] if s in ('ok', 'bad', 'unclear'))
            strip = f'<figure class="strip"><a href="{d["strip"]}" target="_blank"><img loading="lazy" src="{d["strip"]}" alt="bemu screens for {c}"></a><figcaption><b>bemu</b>, tiles left to right: {tags}<br>{notes}</figcaption></figure>'
        else:
            strip = '<p class="na">No bemu screen: this program was not replayed.</p>'
        if d['refstrip']:
            strip += f'<figure class="strip"><a href="{d["refstrip"]}" target="_blank"><img loading="lazy" src="{d["refstrip"]}" alt="CLAUDESTRAD screens for {c}"></a><figcaption><b>CLAUDESTRAD</b> (an emulator, not a real machine): same machines</figcaption></figure>'
        truth = ''
        for lab, lines, got in d['truth']:
            rows = ''
            for l in lines:
                g = near(l, got)
                same = g is not None and squash(g) == squash(l.lstrip('~').replace(' ...', ''))
                if l.startswith('~') or l.endswith('...'):
                    same = g is not None  # a tolerance or prefix line: `cargo test` is the judge
                rows += f'<tr class="{"ok" if same else "bad"}"><td>{e(l)}</td><td>{e(g) if g else "line not found"}</td><td>{"same" if same else "differs"}</td></tr>'
            truth += f'<h4>Read from the photo ({e(lab.replace("_m4", " + M4"))}) and bemu</h4><table><tr><th>Real machine</th><th>bemu</th><th></th></tr>{rows}</table>'
        diff = ''
        for m, ra, rb in d['diff']:
            rows = ''.join(f'<tr><td>{e(a)}</td><td>{e(b) if b else ""}</td></tr>' for a, b in zip(ra + [''] * (len(rb) - len(ra)), rb + [''] * (len(ra) - len(rb))))
            diff += f'<h4>bemu against the CLAUDESTRAD screen ({m.upper().replace("CRTC", "CRTC ")})</h4><table><tr><th>CLAUDESTRAD</th><th>bemu</th></tr>{rows}</table>'
        blocks.append(f'<section id="{c}"><h2>{c}</h2><p class="note">{e(NOTES.get(c, "Compare what the real screen shows with what bemu drew."))}</p><div class="photos">{photos}</div>{strip}{truth}{diff}</section>')
    nav = ''.join(f'<a href="#{d["case"]}">{d["case"]}</a>' for d in data)
    intro = ''.join(f'<p>{e(p)}</p>' for p in INTRO)
    legend = '<div class="legend"><span class="tag ok">Green border: the real screen and bemu agree</span><span class="tag bad">Red border: they differ</span><span class="tag none">Grey border: not compared (no real photo, other moment, or not comparable)</span></div>'
    if FRAGMENT:
        return (f'<title>Bemu against real CPCs</title>\n<style>{CSS}</style>\n'
                f'<link rel="stylesheet" href="https://fonts.googleapis.com/css2?family=IBM+Plex+Mono&amp;family=IBM+Plex+Sans:wght@400;600&amp;display=swap">\n'
                f'<main><header><h1>Bemu against real CPCs</h1>{intro}{legend}</header><nav>{nav}</nav>{"".join(blocks)}</main>')
    return (f'<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">'
            f'<title>Bemu against real CPCs</title><style>{CSS}</style>'
            f'<link rel="stylesheet" href="https://fonts.googleapis.com/css2?family=IBM+Plex+Mono&amp;family=IBM+Plex+Sans:wght@400;600&amp;display=swap"></head><body>'
            f'<main><header><h1>Bemu against real CPCs</h1>{intro}{legend}</header><nav>{nav}</nav>{"".join(blocks)}</main></body></html>')


if __name__ == '__main__':
    if not os.path.exists(OCR):
        sys.exit('build the OCR first: cd ../rust.cpcdemotools && cargo build --release -p cpclib-ocr --example ocr_dump')
    if not os.path.isdir(OUR):
        sys.exit('no bemu screens in target/claudestrad: run cargo test --release --test it claudestrad:: -- --include-ignored')
    data = collect()
    open(OUT + '/index.html', 'w').write(page(data))
    count = {k: sum(1 for d in data for m, s, t in d['tilev'] if state(s) == k) for k in ('ok', 'bad', 'none')}
    print(f'{OUT}/index.html: {len(data)} programs, {sum(len(d["photos"]) for d in data)} photos, tiles {count}')
