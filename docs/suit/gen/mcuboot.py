"""Produce MCUboot images with imgtool and decode their metadata."""

from __future__ import annotations

import os
import struct
import subprocess
import sys
from dataclasses import dataclass
from pathlib import Path

# The MCUboot checkout, for imgtool and the test keys.  By default it is
# next to the suitboot checkout.
ROOT = Path(os.environ.get(
    "MCUBOOT_DIR", Path(__file__).resolve().parents[4] / "mcuboot")).resolve()
IMGTOOL = ROOT / "scripts" / "imgtool.py"

HEADER_SIZE = 0x200

TLV_NAMES = {
    0x01: "KEYHASH", 0x02: "PUBKEY",
    0x10: "SHA256", 0x11: "SHA384", 0x12: "SHA512",
    0x20: "RSA2048_PSS", 0x22: "ECDSA_SIG", 0x23: "RSA3072_PSS",
    0x24: "ED25519", 0x25: "SIG_PURE",
    0x30: "ENC_RSA2048", 0x31: "ENC_KW", 0x32: "ENC_EC256",
    0x33: "ENC_X25519", 0x34: "ENC_X25519_SHA512",
    0x40: "DEPENDENCY", 0x50: "SEC_CNT", 0x60: "BOOT_RECORD",
    0x70: "DECOMP_SIZE", 0x71: "DECOMP_SHA", 0x72: "DECOMP_SIGNATURE",
    0x73: "COMP_DEC_SIZE", 0x74: "UUID_VID", 0x75: "UUID_CID",
}

FLAG_NAMES = {
    0x4: "ENCRYPTED_AES128", 0x8: "ENCRYPTED_AES256",
    0x10: "NON_BOOTABLE", 0x20: "RAM_LOAD", 0x100: "ROM_FIXED",
    0x200: "COMPRESSED_LZMA1", 0x400: "COMPRESSED_LZMA2",
    0x800: "COMPRESSED_ARM_THUMB",
}


@dataclass
class Tlv:
    type: int
    value: bytes
    protected: bool

    @property
    def name(self) -> str:
        if self.type in TLV_NAMES:
            return TLV_NAMES[self.type]
        if 0xa0 <= (self.type & 0xff):
            return "VENDOR"
        return "UNKNOWN"


@dataclass
class McubootImage:
    raw: bytes
    load_addr: int
    hdr_size: int
    prot_tlv_size: int
    img_size: int
    flags: int
    version: tuple
    prot_area: int       # bytes, including the info header, 0 if absent
    unprot_area: int
    tlvs: list

    def tlv(self, name: str) -> Tlv | None:
        for t in self.tlvs:
            if t.name == name:
                return t
        return None

    @property
    def body(self) -> bytes:
        return self.raw[self.hdr_size:self.hdr_size + self.img_size]

    @property
    def metadata_size(self) -> int:
        """Header struct plus both TLV areas (header padding excluded)."""
        return 32 + self.prot_area + self.unprot_area


def sign(payload: Path, out: Path, args: list[str]) -> McubootImage:
    cmd = [sys.executable, str(IMGTOOL), "sign",
           "--header-size", hex(HEADER_SIZE), "--pad-header",
           "--align", "4", "--slot-size", "0x20000",
           *args, str(payload), str(out)]
    r = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True)
    if r.returncode != 0:
        raise RuntimeError(f"imgtool failed: {' '.join(cmd)}\n{r.stderr}")
    return parse(out.read_bytes())


def parse(b: bytes) -> McubootImage:
    (magic, load_addr, hdr_size, prot_size, img_size, flags,
     vmaj, vmin, vrev, vbuild, _pad) = struct.unpack_from("<IIHHIIBBHII", b)
    assert magic == 0x96f3b83d, hex(magic)
    off = hdr_size + img_size
    tlvs = []
    prot_area = unprot_area = 0
    for expect_prot in (True, False):
        if off + 4 > len(b):
            break
        tmagic, tot = struct.unpack_from("<HH", b, off)
        is_prot = tmagic == 0x6908
        if tmagic not in (0x6907, 0x6908) or is_prot != expect_prot:
            continue
        if is_prot:
            prot_area = tot
            assert tot == prot_size, (tot, prot_size)
        else:
            unprot_area = tot
        end = off + tot
        p = off + 4
        while p < end:
            t, ln = struct.unpack_from("<HH", b, p)
            tlvs.append(Tlv(t, b[p + 4:p + 4 + ln], is_prot))
            p += 4 + ln
        off = end
    return McubootImage(b, load_addr, hdr_size, prot_size, img_size, flags,
                        (vmaj, vmin, vrev, vbuild), prot_area, unprot_area,
                        tlvs)


def describe(img: McubootImage) -> str:
    flags = [n for bit, n in FLAG_NAMES.items() if img.flags & bit]
    v = img.version
    out = [
        "MCUboot image metadata",
        "",
        f"Image header: 32 bytes (padded to hdr_size {img.hdr_size:#x})",
        f"  ih_load_addr        {img.load_addr:#010x}",
        f"  ih_hdr_size         {img.hdr_size:#x}",
        f"  ih_protect_tlv_size {img.prot_tlv_size}",
        f"  ih_img_size         {img.img_size}",
        f"  ih_flags            {img.flags:#010x} {' '.join(flags)}".rstrip(),
        f"  ih_ver              {v[0]}.{v[1]}.{v[2]}+{v[3]}",
        "",
    ]
    for prot, area, magic in ((True, img.prot_area, 0x6908),
                              (False, img.unprot_area, 0x6907)):
        label = "Protected" if prot else "Unprotected"
        if not area:
            out += [f"{label} TLV area: absent", ""]
            continue
        out.append(f"{label} TLV area: {area} bytes "
                   f"(info magic {magic:#06x}, 4-byte info header)")
        for t in (t for t in img.tlvs if t.protected == prot):
            out.append(f"  {t.type:#06x} {t.name:<18} len {len(t.value):>3}  "
                       f"(+4 header)")
            h = t.value.hex()
            for i in range(0, len(h), 64):
                out.append(f"      {h[i:i + 64]}")
        out.append("")
    out.append(f"Total metadata: {img.metadata_size} bytes "
               f"(32 header + {img.prot_area} protected + "
               f"{img.unprot_area} unprotected)")
    return "\n".join(out) + "\n"
