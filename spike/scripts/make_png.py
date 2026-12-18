"""Write a solid-color PNG without third-party packages. Usage: make_png.py <path> <width> <height>"""
import struct
import sys
import zlib


def chunk(kind: bytes, data: bytes) -> bytes:
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))


path, w, h = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
row = b"\x00" + b"\x30\x80\xd0" * w  # filter byte + RGB pixels
png = (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
       + chunk(b"IDAT", zlib.compress(row * h)) + chunk(b"IEND", b""))
with open(path, "wb") as f:
    f.write(png)
