# SPDX-License-Identifier: Apache-2.0
"""Writes the media helpers' fixtures (spec F11, A-F11-25): small files of every accepted format,
made here from numbers, so that every byte of them is ours.

Run once; the files are committed. Python 3 and Pillow.
"""
import io
import math
import os
import struct
import sys

from PIL import Image

out = sys.argv[1]
os.makedirs(out, exist_ok=True)


def write(name, data):
    with open(os.path.join(out, name), "wb") as f:
        f.write(data)


# ── a tone: 440 Hz, a quarter of a second ───────────────────────────────────────
def tone(rate, seconds=0.25, channels=1):
    n = int(rate * seconds)
    frames = []
    for i in range(n):
        v = 0.5 * math.sin(2 * math.pi * 440 * i / rate)
        frames.append([v * (1 if c == 0 else 0.5) for c in range(channels)])
    return frames


def wav_int16(rate, channels):
    frames = tone(rate, channels=channels)
    data = b"".join(struct.pack("<" + "h" * channels, *[int(round(s * 32767)) for s in f]) for f in frames)
    fmt = struct.pack("<HHIIHH", 1, channels, rate, rate * channels * 2, channels * 2, 16)
    return riff(fmt, data)


def wav_float32(rate, channels):
    frames = tone(rate, channels=channels)
    data = b"".join(struct.pack("<" + "f" * channels, *f) for f in frames)
    fmt = struct.pack("<HHIIHH", 3, channels, rate, rate * channels * 4, channels * 4, 32)
    return riff(fmt, data)


def riff(fmt, data, declared=None):
    body = b"WAVE" + b"fmt " + struct.pack("<I", len(fmt)) + fmt
    body += b"data" + struct.pack("<I", len(data) if declared is None else declared) + data
    return b"RIFF" + struct.pack("<I", len(body)) + body


write("tone-int16-stereo-44100.wav", wav_int16(44100, 2))
write("tone-float32-mono-48000.wav", wav_float32(48000, 1))
# A header that promises ten hours of 16 kHz mono, with a quarter of a second behind it.
short = wav_int16(16000, 1)
fmt = struct.pack("<HHIIHH", 1, 1, 16000, 32000, 2, 16)
data = short[44:]
write("ten-hours.wav", riff(fmt, data, declared=10 * 3600 * 32000))


# ── FLAC, written with verbatim subframes ──────────────────────────────────────
def crc8(data):
    crc = 0
    for b in data:
        crc ^= b
        for _ in range(8):
            crc = ((crc << 1) ^ 0x07) & 0xFF if crc & 0x80 else (crc << 1) & 0xFF
    return crc


def crc16(data):
    crc = 0
    for b in data:
        crc ^= b << 8
        for _ in range(8):
            crc = ((crc << 1) ^ 0x8005) & 0xFFFF if crc & 0x8000 else (crc << 1) & 0xFFFF
    return crc


class Bits:
    def __init__(self):
        self.bits = []

    def put(self, value, count):
        for i in range(count - 1, -1, -1):
            self.bits.append((value >> i) & 1)

    def bytes(self):
        while len(self.bits) % 8:
            self.bits.append(0)
        return bytes(int("".join(map(str, self.bits[i:i + 8])), 2) for i in range(0, len(self.bits), 8))


def utf8_number(n):
    if n < 0x80:
        return bytes([n])
    if n < 0x800:
        return bytes([0xC0 | (n >> 6), 0x80 | (n & 0x3F)])
    return bytes([0xE0 | (n >> 12), 0x80 | ((n >> 6) & 0x3F), 0x80 | (n & 0x3F)])


def flac(rate, channels, seconds=0.25, block=1024, samples_declared=None):
    frames = tone(rate, seconds, channels)
    total = len(frames)
    pcm = [[int(round(f[c] * 32767)) for f in frames] for c in range(channels)]
    info = Bits()
    info.put(block, 16)
    info.put(block, 16)
    info.put(0, 24)
    info.put(0, 24)
    info.put(rate, 20)
    info.put(channels - 1, 3)
    info.put(15, 5)
    info.put(total if samples_declared is None else samples_declared, 36)
    stream = b"fLaC" + bytes([0x80, 0, 0, 34]) + info.bytes() + bytes(16)
    number = 0
    for start in range(0, total, block):
        size = min(block, total - start)
        head = Bits()
        head.put(0b11111111111110, 14)
        head.put(0, 1)
        head.put(0, 1)
        head.put(0b0111, 4)  # block size: 16 bits at the end of the header, minus one
        head.put(0b0000, 4)  # sample rate: from the stream info
        head.put(channels - 1, 4)  # independent channels
        head.put(0b100, 3)  # 16 bits a sample
        head.put(0, 1)
        header = head.bytes() + utf8_number(number) + struct.pack(">H", size - 1)
        header += bytes([crc8(header)])
        body = Bits()
        for c in range(channels):
            body.put(0, 1)
            body.put(0b000001, 6)  # verbatim
            body.put(0, 1)
            for s in pcm[c][start:start + size]:
                body.put(s & 0xFFFF, 16)
        frame = header + body.bytes()
        frame += struct.pack(">H", crc16(frame))
        stream += frame
        number += 1
    return stream


write("tone-stereo-22050.flac", flac(22050, 2))
write("ten-hours.flac", flac(16000, 1, samples_declared=10 * 3600 * 16000))


# ── MP3: MPEG-1 Layer III frames of silence, mono, 44.1 kHz, 128 kbit/s ────────
def mp3(frames=12):
    header = bytes([0xFF, 0xFB, 0x90, 0xC4])
    size = 144 * 128000 // 44100
    frame = header + bytes(size - 4)
    return frame * frames


write("silence-mono-44100.mp3", mp3())


# ── formats that are not converted ─────────────────────────────────────────────
# AAC in its ADTS frames: the sync, then a layer of nought.
write("not-converted.aac", bytes([0xFF, 0xF1, 0x50, 0x80, 0x02, 0x1F, 0xFC]) + bytes(64))
# An MP4 audio file's first box.
write("not-converted.m4a", struct.pack(">I", 24) + b"ftypM4A " + bytes(4) + b"M4A isom" + bytes(64))
# Opus in Ogg: the first page's first packet.
write("not-converted.opus", b"OggS" + bytes([0, 2]) + bytes(20) + bytes([1, 19]) + b"OpusHead" + bytes([1, 1, 0, 0, 0x80, 0x3E, 0, 0, 0, 0, 0]))


# ── images: a gradient of 16 by 12 pixels with alpha ───────────────────────────
def gradient(mode="RGBA"):
    image = Image.new(mode, (16, 12))
    for x in range(16):
        for y in range(12):
            value = (x * 16, y * 20, 128, 200) if mode == "RGBA" else (x * 16, y * 20, 128)
            image.putpixel((x, y), value)
    return image


def saved(image, kind, **options):
    buffer = io.BytesIO()
    image.save(buffer, kind, **options)
    return buffer.getvalue()


write("gradient.png", saved(gradient(), "PNG"))
write("gradient.jpg", saved(gradient("RGB"), "JPEG", quality=90))
write("gradient.webp", saved(gradient(), "WEBP", lossless=True))
write("gradient.bmp", saved(gradient("RGB"), "BMP"))
first, second = gradient("RGB").convert("P"), Image.new("RGB", (16, 12), (255, 0, 0)).convert("P")
buffer = io.BytesIO()
first.save(buffer, "GIF", save_all=True, append_images=[second], duration=100, loop=0)
write("gradient-two-frames.gif", buffer.getvalue())
# A PNG whose header states 100,000 by 100,000 pixels, and nothing behind it but its first chunk.
png = saved(gradient(), "PNG")
ihdr = bytearray(png[:33])
ihdr[16:24] = struct.pack(">II", 100000, 100000)
import zlib

ihdr[29:33] = struct.pack(">I", zlib.crc32(bytes(ihdr[12:29])) & 0xFFFFFFFF)
write("ten-gigapixels.png", bytes(ihdr) + png[33:])
# A format with no reader here.
write("not-converted.tiff", saved(gradient("RGB"), "TIFF"))
print("written", sorted(os.listdir(out)))
