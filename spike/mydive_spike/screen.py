"""Screen capture in "model space".

Three coordinate spaces exist on macOS:
  physical pixels (Retina, e.g. 3456x2234) -> what mss grabs
  logical points  (e.g. 1728x1117)         -> what pyautogui clicks
  model space     (e.g. 1280x827)          -> what the model sees and answers in

Everything outside this module and executor.py talks in model space.
"""

from __future__ import annotations

import io
import time
from dataclasses import dataclass

import mss
import pyautogui
from PIL import Image


@dataclass
class Shot:
    png: bytes
    width: int  # model space
    height: int
    capture_ms: float
    ax: object | None = None  # ax.AxSnapshot of the frontmost window (hybrid perception)


class Screen:
    def __init__(self, max_long_edge: int = 1280, monitor: int = 1, ax_mode: bool = False):
        self.ax_mode = ax_mode
        self.last_ax = None  # latest AxSnapshot: the ids the model sees refer to it
        self._sct = mss.mss()
        self._mon = self._sct.monitors[monitor]
        self.logical_w, self.logical_h = pyautogui.size()
        scale = min(1.0, max_long_edge / max(self.logical_w, self.logical_h))
        self.model_w = round(self.logical_w * scale)
        self.model_h = round(self.logical_h * scale)

    # --- coordinate conversion -------------------------------------------
    def to_logical(self, x: float, y: float) -> tuple[int, int]:
        x = min(max(x, 0), self.model_w - 1)
        y = min(max(y, 0), self.model_h - 1)
        return (round(x * self.logical_w / self.model_w), round(y * self.logical_h / self.model_h))

    def to_model(self, lx: float, ly: float) -> tuple[int, int]:
        return (round(lx * self.model_w / self.logical_w), round(ly * self.model_h / self.logical_h))

    # --- capture -----------------------------------------------------------
    def _grab(self) -> Image.Image:
        raw = self._sct.grab(self._mon)
        return Image.frombytes("RGB", raw.size, raw.bgra, "raw", "BGRX")

    @staticmethod
    def _encode(img: Image.Image) -> bytes:
        buf = io.BytesIO()
        img.save(buf, format="PNG", compress_level=1)  # speed over size
        return buf.getvalue()

    def capture(self) -> Shot:
        t0 = time.perf_counter()
        img = self._grab().resize((self.model_w, self.model_h), Image.LANCZOS)
        png = self._encode(img)
        snap = None
        if self.ax_mode:
            from . import ax

            snap = ax.snapshot((self.logical_w, self.logical_h))
            if snap is not None:
                snap.to_model, snap.model_size = self.to_model, (self.model_w, self.model_h)
            self.last_ax = snap
        return Shot(png, self.model_w, self.model_h, (time.perf_counter() - t0) * 1000, snap)

    def zoom(self, region: list[float]) -> Shot:
        """region = [x0, y0, x1, y1] in model space; returns that area at full resolution,
        scaled to fit the model-space frame (the toolset's zoom contract)."""
        t0 = time.perf_counter()
        img = self._grab()
        sx, sy = img.width / self.model_w, img.height / self.model_h
        x0, y0, x1, y1 = region
        box = (
            max(0, round(min(x0, x1) * sx)),
            max(0, round(min(y0, y1) * sy)),
            min(img.width, round(max(x0, x1) * sx)),
            min(img.height, round(max(y0, y1) * sy)),
        )
        if box[2] - box[0] < 2 or box[3] - box[1] < 2:
            raise ValueError(f"zoom region too small: {region}")
        crop = img.crop(box)
        crop.thumbnail((self.model_w, self.model_h), Image.LANCZOS)
        png = self._encode(crop)
        return Shot(png, crop.width, crop.height, (time.perf_counter() - t0) * 1000)
