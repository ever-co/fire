# SPDX-License-Identifier: Apache-2.0
"""Writes an Ogg Vorbis file of silence, one channel at 16 kHz, built from the Vorbis I
specification by hand: one codebook, a floor of type 1 with no partitions, a residue of type 0
that covers nothing, one mapping and one mode, and packets whose one channel is unused — so
that every byte of the fixture is ours. Run once; the file is committed.
"""
import struct
import sys


def ogg_crc(data):
    crc = 0
    for b in data:
        crc ^= b << 24
        for _ in range(8):
            crc = ((crc << 1) ^ 0x04C11DB7) & 0xFFFFFFFF if crc & 0x80000000 else (crc << 1) & 0xFFFFFFFF
    return crc


def page(packets, header_type, granule, serial, sequence):
    lacing = []
    for packet in packets:
        n = len(packet)
        lacing += [255] * (n // 255) + [n % 255]
    assert len(lacing) <= 255
    head = b"OggS" + bytes([0, header_type]) + struct.pack("<qIII", granule, serial, sequence, 0)
    head += bytes([len(lacing)]) + bytes(lacing)
    body = b"".join(packets)
    crc = ogg_crc(head + body)
    return head[:22] + struct.pack("<I", crc) + head[26:] + body


class Bits:
    """Vorbis packs a value from its least significant bit, into each byte from its least."""

    def __init__(self):
        self.out = bytearray()
        self.at = 0

    def put(self, value, count):
        for i in range(count):
            if self.at % 8 == 0:
                self.out.append(0)
            if (value >> i) & 1:
                self.out[-1] |= 1 << (self.at % 8)
            self.at += 1

    def bytes(self):
        return bytes(self.out)


rate, channels = 16000, 1
ident = b"\x01vorbis" + struct.pack("<IBIiii", 0, channels, rate, 0, 0, 0) + bytes([(8 << 4) | 8, 1])
vendor = b"ever fire fixture"
comment = b"\x03vorbis" + struct.pack("<I", len(vendor)) + vendor + struct.pack("<I", 0) + bytes([1])

setup = Bits()
setup.put(0, 8)  # one codebook
setup.put(0x564342, 24)
setup.put(1, 16)  # dimensions
setup.put(2, 24)  # entries
setup.put(0, 1)  # not ordered
setup.put(0, 1)  # not sparse
setup.put(0, 5)  # entry 0: length 1
setup.put(0, 5)  # entry 1: length 1
setup.put(0, 4)  # no lookup
setup.put(0, 6)  # one time placeholder
setup.put(0, 16)
setup.put(0, 6)  # one floor
setup.put(1, 16)  # of type 1
setup.put(0, 5)  # no partitions
setup.put(0, 2)  # multiplier 1
setup.put(8, 4)  # range bits
setup.put(0, 6)  # one residue
setup.put(0, 16)  # of type 0
setup.put(0, 24)  # begin
setup.put(0, 24)  # end
setup.put(0, 24)  # partition size 1
setup.put(0, 6)  # one classification
setup.put(0, 8)  # its book
setup.put(0, 3)  # cascade: low bits
setup.put(0, 1)  # no high bits
setup.put(0, 6)  # one mapping
setup.put(0, 16)  # of type 0
setup.put(0, 1)  # one submap
setup.put(0, 1)  # no coupling
setup.put(0, 2)  # reserved
setup.put(0, 8)  # time placeholder
setup.put(0, 8)  # floor 0
setup.put(0, 8)  # residue 0
setup.put(0, 6)  # one mode
setup.put(0, 1)  # short blocks
setup.put(0, 16)  # window type
setup.put(0, 16)  # transform type
setup.put(0, 8)  # mapping 0
setup.put(1, 1)  # framing
setup_packet = b"\x05vorbis" + setup.bytes()

serial = 0x0F17E
audio = Bits()
audio.put(0, 1)  # an audio packet
audio.put(0, 1)  # its one channel's floor is unused
packet = audio.bytes()
count = 120
stream = page([ident], 0x02, 0, serial, 0)
stream += page([comment, setup_packet], 0x00, 0, serial, 1)
stream += page([packet] * count, 0x04, (count - 1) * 128, serial, 2)
with open(sys.argv[1], "wb") as f:
    f.write(stream)
print(len(stream), "bytes")
