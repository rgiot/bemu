"""Draw an egui mesh dump of bemu-ui (crates/bemu-ui/src/ui/render_dump.rs) to a PNG, without a GPU.

BEMU_UI_DUMP=/tmp/ui cargo test -p bemu-ui --lib render_dump -- --ignored
python3 tools/render_ui_dump.py /tmp/ui/disassembly disassembly.png
"""
import json, sys, glob, os, re
import numpy as np
from PIL import Image

d, out = sys.argv[1], sys.argv[2]
data = json.load(open(os.path.join(d, 'meshes.json')))
scale = data.get('scale', 1)
W, H = (round(side * scale) for side in data['size'])
tex = {}
for f in glob.glob(os.path.join(d, 'tex*.rgba')):
    m = re.search(r'tex(\d+)_(\d+)x(\d+)', f)
    i, w, h = map(int, m.groups())
    tex[i] = np.frombuffer(open(f, 'rb').read(), np.uint8).reshape(h, w, 4).astype(np.float32) / 255
img = np.zeros((H, W, 3), np.float32)
# what the host clears the window to: the picture's place has nothing drawn over it
img[:] = np.array(data['surround'], np.float32) / 255
for mesh in data['meshes']:
    t = tex.get(mesh['texture'])
    v = np.array(mesh['vertices'], np.float32).reshape(-1, 8)
    v[:, :2] *= scale
    idx = np.array(mesh['indices'], np.int64).reshape(-1, 3)
    cx0, cy0, cx1, cy1 = (side * scale for side in mesh['clip'])
    for a, b, c in idx:
        p = v[[a, b, c]]
        xs, ys = p[:, 0], p[:, 1]
        x0 = int(max(np.floor(xs.min()), cx0, 0)); x1 = int(min(np.ceil(xs.max()), cx1, W))
        y0 = int(max(np.floor(ys.min()), cy0, 0)); y1 = int(min(np.ceil(ys.max()), cy1, H))
        if x0 >= x1 or y0 >= y1:
            continue
        gx, gy = np.meshgrid(np.arange(x0, x1) + 0.5, np.arange(y0, y1) + 0.5)
        (ax, ay), (bx, by), (qx, qy) = p[:, :2]
        den = (by - qy) * (ax - qx) + (qx - bx) * (ay - qy)
        if abs(den) < 1e-9:
            continue
        l1 = ((by - qy) * (gx - qx) + (qx - bx) * (gy - qy)) / den
        l2 = ((qy - ay) * (gx - qx) + (ax - qx) * (gy - qy)) / den
        l3 = 1 - l1 - l2
        inside = (l1 >= -1e-4) & (l2 >= -1e-4) & (l3 >= -1e-4)
        if not inside.any():
            continue
        L = np.stack([l1, l2, l3], -1)[inside]
        col = L @ p[:, 4:8] / 255
        uv = L @ p[:, 2:4]
        if t is not None:
            th, tw = t.shape[:2]
            u = np.clip((uv[:, 0] * tw).astype(int), 0, tw - 1)
            vv = np.clip((uv[:, 1] * th).astype(int), 0, th - 1)
            col = col * t[vv, u]
        alpha = col[:, 3:4]
        region = img[y0:y1, x0:x1]
        region[inside] = col[:, :3] + region[inside] * (1 - alpha)  # premultiplied
picture = Image.fromarray((np.clip(img, 0, 1) * 255).astype(np.uint8))
# a window drawn inside the main one: it alone
crop = os.path.join(d, 'crop.json')
if os.path.exists(crop):
    picture = picture.crop([round(side * scale) for side in json.load(open(crop))])
picture.save(out)
