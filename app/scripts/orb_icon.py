# Render the orb as the app icon. --layer=orb (transparent, the circle alone) is the one in icons/AppIcon.icon and, through npx tauri icon, in the .icns.
import sys, math
FULL = '--full-bleed' in sys.argv  # an opaque square: macOS 26+ masks it to its own shape
LAYER = next((a.split('=')[1] for a in sys.argv if a.startswith('--layer=')), '')  # bg or orb, for an Icon Composer document
import numpy as np
from PIL import Image, ImageDraw, ImageFilter

N = 1024; SS = 2; W = N * SS
c = W / 2
y, x = np.mgrid[0:W, 0:W].astype(np.float32) + 0.5
dx, dy = x - c, y - c
r = np.hypot(dx, dy)

def hexc(h): return np.array([int(h[i:i + 2], 16) for i in (1, 3, 5)], np.float32)
def lerp(a, b, t): return a + (b - a) * t[..., None]

# Squircle tile (macOS grid: 824 px content in 1024), background like the canvas preview.
half = 412 * SS; n = 5.0
sq = (np.abs(dx) / half) ** n + (np.abs(dy) / half) ** n
tile = np.ones_like(sq) if FULL or LAYER else np.clip((1 - sq) * half / 3, 0, 1)
t = np.clip(np.hypot(dx, dy + 0.16 * W) / (0.62 * W), 0, 1)
bg = np.where(t[..., None] < 0.55, lerp(hexc("#2d1f45"), hexc("#1a1129"), t / 0.55), lerp(hexc("#1a1129"), hexc("#120a1f"), (t - 0.55) / 0.45))
img = np.dstack([bg, tile * 255 * (LAYER != 'orb')])
if LAYER == 'bg':
    Image.fromarray(np.clip(img, 0, 255).astype(np.uint8), "RGBA").resize((N, N), Image.LANCZOS).save(sys.argv[1]); sys.exit()

def over(base, rgb, a):
    a = a[..., None]
    out_a = a + base[..., 3:4] / 255 * (1 - a)
    out_rgb = (rgb * a + base[..., :3] * base[..., 3:4] / 255 * (1 - a)) / np.maximum(out_a, 1e-6)
    return np.dstack([out_rgb, out_a[..., 0] * 255])

R = (340 if FULL or LAYER else 300) * SS                       # orb radius (600 px orb, canvas proportions)
lil, pink = hexc("#8a8af0"), hexc("#ff4f8b")
ang = (np.arctan2(dx, -dy) / (2 * math.pi)) % 1.0
cone = lerp(lil, pink, 1 - np.abs(ang * 2 - 1))
# Halo: a soft glow just outside the ring.
glow = np.exp(-((r - R * 0.98) / (R * 0.09)) ** 2) * 0.75
img = over(img, cone, glow * tile)
# Ring: 12/300 of the radius pair.
ring_w = R * 2 * 12 / 300
ring = np.clip(R - r, 0, 1) * np.clip(r - (R - ring_w), 0, 1)
img = over(img, cone, ring)
# Core: inset 20/300, radial gradient lit from above.
Rc = R - R * 2 * 20 / 300
tc = np.clip(np.hypot(dx, dy + 0.36 * Rc) / (1.36 * Rc), 0, 1)
core_rgb = np.where(tc[..., None] < 0.62, lerp(hexc("#36254f"), hexc("#1c1230"), tc / 0.62), lerp(hexc("#1c1230"), hexc("#120a1f"), (tc - 0.62) / 0.38))
shade = 1 - 0.55 * np.clip((r - Rc * 0.8) / (Rc * 0.2), 0, 1) ** 2
img = over(img, core_rgb * shade[..., None], np.clip(Rc - r, 0, 1))

pil = Image.fromarray(np.clip(img, 0, 255).astype(np.uint8), "RGBA")
# Thinking icon: viewBox 200 drawn at 160/260 of the core.
s = (2 * Rc * 160 / 260) / 200; ox = c - 100 * s; oy = c - 100 * s
P = lambda vx, vy: (ox + vx * s, oy + vy * s)
d = ImageDraw.Draw(pil)
for k in range(0, 360, 17):       # dashed ring, dash 4 gap 12 on r=54 (about 21 dashes)
    a0 = math.radians(k); px, py = P(100 + 54 * math.cos(a0), 100 + 54 * math.sin(a0))
    w = 2.4 * s; d.ellipse([px - w, py - w, px + w, py + w], fill=(138, 138, 240, 120))
dots = [((100, 46), 11, (255, 79, 139)), ((147, 127), 8, (237, 183, 220)), ((53, 127), 6, (138, 138, 240))]
rot = math.radians(-24)
for (vx, vy), rr, col in dots:
    ax, ay = vx - 100, vy - 100
    vx, vy = 100 + ax * math.cos(rot) - ay * math.sin(rot), 100 + ax * math.sin(rot) + ay * math.cos(rot)
    px, py = P(vx, vy); w = rr * s
    glow = Image.new("RGBA", pil.size, (0, 0, 0, 0)); ImageDraw.Draw(glow).ellipse([px - w * 1.9, py - w * 1.9, px + w * 1.9, py + w * 1.9], fill=col + (120,))
    pil = Image.alpha_composite(pil, glow.filter(ImageFilter.GaussianBlur(w * 0.9)))
    ImageDraw.Draw(pil).ellipse([px - w, py - w, px + w, py + w], fill=col + (255,))
pil.resize((N, N), Image.LANCZOS).save(sys.argv[1])
