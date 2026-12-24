"""Print an image's kind and size without third-party packages: "png 80 160". Usage: image_size.py <path>"""
import struct
import sys

data = open(sys.argv[1], "rb").read()
if data[:8] == b"\x89PNG\r\n\x1a\n":
    print("png", *struct.unpack(">II", data[16:24]))
elif data[:2] == b"\xff\xd8":
    at = 2
    while at < len(data):
        kind, size = data[at + 1], struct.unpack(">H", data[at + 2:at + 4])[0]
        # The start of the picture: C0 to CF, but for three that are tables.
        if 0xC0 <= kind <= 0xCF and kind not in (0xC4, 0xC8, 0xCC):
            h, w = struct.unpack(">HH", data[at + 5:at + 9])
            print("jpeg", w, h)
            break
        at += 2 + size
else:
    print("other")
