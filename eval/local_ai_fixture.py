"""Synthetic PNG input for local AI workers."""
import struct
import zlib


def red_square(side):
    def chunk(name, data):
        return struct.pack(">I", len(data)) + name + data + struct.pack(">I", zlib.crc32(name + data))

    header = struct.pack(">IIBBBBB", side, 128, 8, 2, 0, 0, 0)
    pixels = (b"\0" + b"\xff\0\0" * side) * 128
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
            + chunk(b"IDAT", zlib.compress(pixels)) + chunk(b"IEND", b""))
