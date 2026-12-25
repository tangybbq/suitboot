"""Proposed slot image layout: unsigned locator header + SUIT envelope.

See ../design-embedded-suit.md.  All fields are little-endian uint32.

    offset 0          suit_image_header (12 bytes)
                        sh_magic     IMAGE_MAGIC_SUIT
                        sh_hdr_size  offset of the image body
                        sh_img_size  size of the image body
    12 .. hdr_size    padding (erased value)
    hdr_size          image body (the SUIT payload, possibly encrypted
                      or compressed)
    hdr_size+img_size suit_envelope_info (8 bytes)
                        se_magic     ENVELOPE_INFO_MAGIC
                        se_len       envelope length in bytes
                      SUIT_Envelope, se_len bytes of CBOR

Nothing here is covered by a signature.  The fields only locate the
body and the envelope; any tampering shows up as a digest or signature
failure, and after verification sh_img_size must equal the manifest's
image-size for the component the body belongs to.

The magic values are placeholders, not allocated anywhere.
"""

from __future__ import annotations

import struct
from dataclasses import dataclass

IMAGE_MAGIC_SUIT = 0x96f3b83e       # next to IMAGE_MAGIC (0x96f3b83d)
ENVELOPE_INFO_MAGIC = 0x54495553    # "SUIT" in little-endian byte order

HEADER = struct.Struct("<III")
INFO = struct.Struct("<II")
ERASED = 0xff


@dataclass
class SlotImage:
    hdr_size: int
    body: bytes
    envelope: bytes

    @property
    def header_bytes(self) -> bytes:
        return HEADER.pack(IMAGE_MAGIC_SUIT, self.hdr_size, len(self.body))

    def to_bytes(self) -> bytes:
        hdr = self.header_bytes
        pad = bytes([ERASED]) * (self.hdr_size - len(hdr))
        info = INFO.pack(ENVELOPE_INFO_MAGIC, len(self.envelope))
        return hdr + pad + self.body + info + self.envelope


def parse(b: bytes) -> SlotImage:
    """Locate body and envelope the way a bootloader would."""
    magic, hdr_size, img_size = HEADER.unpack_from(b, 0)
    if magic != IMAGE_MAGIC_SUIT:
        raise ValueError(f"bad image magic {magic:#010x}")
    if hdr_size < HEADER.size or hdr_size + img_size + INFO.size > len(b):
        raise ValueError("header sizes out of range")
    body = b[hdr_size:hdr_size + img_size]
    off = hdr_size + img_size
    imagic, elen = INFO.unpack_from(b, off)
    if imagic != ENVELOPE_INFO_MAGIC:
        raise ValueError(f"bad envelope info magic {imagic:#010x}")
    start = off + INFO.size
    if start + elen > len(b):
        raise ValueError("envelope length out of range")
    return SlotImage(hdr_size, body, b[start:start + elen])


def layout(img: SlotImage) -> list[tuple[int, int, str]]:
    """(offset, size, description) rows for the layout tables."""
    h = img.hdr_size
    n = len(img.body)
    return [
        (0, HEADER.size, f"suit_image_header: magic {IMAGE_MAGIC_SUIT:#010x}, "
                         f"hdr_size {h:#x}, img_size {n}"),
        (HEADER.size, h - HEADER.size, "padding"),
        (h, n, "image body"),
        (h + n, INFO.size, f"suit_envelope_info: magic "
                           f"{ENVELOPE_INFO_MAGIC:#010x}, len "
                           f"{len(img.envelope)}"),
        (h + n + INFO.size, len(img.envelope), "SUIT_Envelope"),
    ]
