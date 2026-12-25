"""Generate side-by-side MCUboot TLV / SUIT envelope samples.

For each configuration:
  * imgtool signs a fixed test payload, and the resulting header and
    TLV areas are decoded (mcuboot.txt);
  * an equivalent SUIT envelope is built from the same payload and the
    same keys (suit.edn, suit.cbor, suit.hex);
  * compare.md puts the two next to each other with a mapping table.

Run from the suit/ directory:  uv run python gen/generate.py
"""

from __future__ import annotations

import base64
import hashlib
import shutil
import sys
from dataclasses import dataclass, field
from pathlib import Path
from typing import Callable

import cbor2
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import padding, rsa, x25519
from cryptography.hazmat.primitives.ciphers import Cipher, algorithms, modes
from cryptography.hazmat.primitives.keywrap import aes_key_unwrap

import mcuboot
import slotimage
import suit as S
from edn import BW, C, K, Seq, edn, encode, hexdump

HERE = Path(__file__).resolve().parent
OUT = HERE.parent / "samples"
ROOT = mcuboot.ROOT
VERSION = "1.2.3+4"
PAYLOAD_SIZE = 4096


def det_bytes(label: bytes, n: int) -> bytes:
    out = b""
    i = 0
    while len(out) < n:
        out += hashlib.sha256(label + i.to_bytes(4, "little")).digest()
        i += 1
    return out[:n]


def random_payload() -> bytes:
    return det_bytes(b"payload", PAYLOAD_SIZE)


def compressible_payload() -> bytes:
    # Looks a little like code: a small set of repeating words with
    # some variation, so LZMA2 has something to work with.
    words = det_bytes(b"words", 256)
    noise = det_bytes(b"noise", PAYLOAD_SIZE)
    return bytes(words[(i * 7 + noise[i] % 4) % 256] if noise[i] < 200
                 else noise[i] for i in range(PAYLOAD_SIZE))


def load_key(name: str):
    return serialization.load_pem_private_key((ROOT / name).read_bytes(),
                                              password=None)


def load_pub(name: str):
    return serialization.load_pem_public_key((ROOT / name).read_bytes())


def load_kek(name: str) -> bytes:
    return base64.b64decode((ROOT / name).read_text())


# ----------------------------------------------------------------------
# Context handed to each SUIT builder

@dataclass
class Ctx:
    payload: bytes
    img: mcuboot.McubootImage
    key_file: str | None
    digest_override: str | None = None

    @property
    def digest_alg(self) -> str:
        if self.digest_override:
            return self.digest_override
        for name in ("SHA256", "SHA384", "SHA512"):
            if self.img.tlv(name):
                return name.lower()
        # Pure signatures carry no hash TLV; SUIT still needs a digest.
        return "sha256"

    def image_digest(self, data: bytes | None = None):
        return S.digest_param(self.digest_alg,
                              self.payload if data is None else data)

    def signer(self, alg: str, kid: bool = True, kccs: bool = False):
        key = load_key(self.key_file)
        kh = self.img.tlv("KEYHASH")
        return S.Signer(alg, key,
                        kid=kh.value if (kid and kh) else None,
                        kccs=S.kccs(key.public_key()) if kccs else None)

    def set_version(self):
        v = self.img.version
        return BW(C([v[0], v[1], v[2], 0],
                    f"{v[0]}.{v[1]}.{v[2]} final; build +{v[3]} dropped"))


@dataclass
class Result:
    manifest: dict
    signer: S.Signer | None
    extra: dict = field(default_factory=dict)
    notes: list = field(default_factory=list)
    files: dict = field(default_factory=dict)    # extra output files
    slot_body: bytes | None = None   # body stored in the slot, if not payload


@dataclass
class Config:
    slug: str
    title: str
    group: str
    imgtool: list
    build: Callable[[Ctx], Result]
    mapping: list                      # (MCUboot item, SUIT element)
    key_file: str | None = "root-ec-p256.pem"
    payload: Callable[[], bytes] = random_payload
    profile: str = "suit-sha256-esp256-* (auth part)"
    suit_digest: str | None = None     # override the MCUboot hash choice


# ----------------------------------------------------------------------
# Manifest shapes

# Component identifiers are [image index, slot].  Slot 0 is primary,
# 1 secondary, 2 a RAM load region.  The envelope travels with the
# image, and the bootloader runs install-path checks for whatever sits
# in the secondary slot and validate for the primary, so slot-named
# components stay correct across swaps.
PRIMARY = S.component(b"\x00", b"\x00", note="image 0, primary slot")
SECONDARY = S.component(b"\x00", b"\x01", note="image 0, secondary slot")


def common(components, shared):
    return BW({S.CO_COMPONENTS: components, S.CO_SHARED: BW(Seq(shared))})


def secure_boot(ctx: Ctx, *, seq=0, params=None, conds=(), validate_pre=(),
                members=None, invoke=True):
    """One component, Example 0 shape: check digest, then boot."""
    p = {S.p_digest: ctx.image_digest(), S.p_size: len(ctx.payload)}
    if params:
        p.update(params)
    m = {
        S.M_VERSION: 1,
        S.M_SEQ: seq,
        S.M_COMMON: common([PRIMARY], [(S.d_override, p), *conds]),
        S.M_SET_VERSION: ctx.set_version(),
        S.M_VALIDATE: BW(Seq([*validate_pre,
                              (S.c_image_match, S.REP_COND)])),
    }
    if invoke:
        m[S.M_INVOKE] = BW(Seq([(S.d_invoke, S.REP_DIR)]))
    if members:
        m.update(members)
    return m


def install_flow(ctx: Ctx, *, directive=S.d_copy, enc_info=None,
                 extra_source_params=None, candidate_digest=None):
    """Two components: verify the secondary slot, then copy or swap it
    into the primary slot, as MCUboot does on upgrade."""
    plain = {S.p_digest: ctx.image_digest(), S.p_size: len(ctx.payload)}
    install = []
    if enc_info is None and candidate_digest is None:
        # Same bytes in both slots: one parameter set covers both.
        shared = [(S.d_set_index, C(True, "all components")),
                  (S.d_override, plain)]
        install += [(S.d_set_index, 1), (S.c_image_match, S.REP_COND)]
    else:
        shared = [(S.d_set_index, 0), (S.d_override, plain)]
        if candidate_digest is not None:
            install += [(S.d_set_index, 1),
                        (S.d_override, candidate_digest),
                        (S.c_image_match, S.REP_COND)]
    src = {S.p_source: C(1, "secondary slot")}
    if enc_info is not None:
        src[S.p_enc_info] = BW(enc_info)
    if extra_source_params:
        src.update(extra_source_params)
    install += [(S.d_set_index, 0), (S.d_override, src),
                (directive, S.REP_DIR), (S.c_image_match, S.REP_COND)]
    return {
        S.M_VERSION: 1,
        S.M_SEQ: 0,
        S.M_COMMON: common([PRIMARY, SECONDARY], shared),
        S.M_SET_VERSION: ctx.set_version(),
        S.M_INSTALL: BW(Seq(install)),
        S.M_VALIDATE: BW(Seq([(S.d_set_index, 0),
                              (S.c_image_match, S.REP_COND)])),
        S.M_INVOKE: BW(Seq([(S.d_set_index, 0), (S.d_invoke, S.REP_DIR)])),
    }


# Rows shared by most mapping tables
MAP_HEADER = [
    ("header `ih_magic`, `ih_hdr_size`, `ih_protect_tlv_size`",
     "none: CBOR is self-delimiting"),
    ("header `ih_img_size`", "`image-size` parameter"),
    ("header `ih_ver` (major.minor.revision+build)",
     "`set-version` (update-management), build number dropped"),
    ("(none)", "`manifest-sequence-number` (mandatory; 0 here)"),
]
MAP_HASH = ("`SHA256`/`SHA384` TLV over header+image+protected TLVs",
            "`image-digest` over the image only; the authentication "
            "wrapper's digest covers the manifest")
MAP_KEYHASH = ("`KEYHASH` TLV (unprotected)",
               "COSE `kid` in the unprotected header")


def ecdsa_p256_map():
    return MAP_HEADER + [
        MAP_HASH, MAP_KEYHASH,
        ("`ECDSA_SIG` TLV (DER, 70-72 bytes)",
         "COSE_Sign1, ESP256, raw r||s (64 bytes)"),
    ]


# ----------------------------------------------------------------------
# Builders

def b_hash_only(ctx):
    return Result(secure_boot(ctx), None, notes=[
        "SUIT_Authentication allows zero authentication blocks in the "
        "CDDL, but manifest-38 8.3 says the Manifest Processor requires "
        "one, so a conforming processor rejects this envelope. MCUboot "
        "accepts hash-only images when built without a signature "
        "algorithm.",
    ])


def b_sig(alg, **kw):
    def build(ctx):
        return Result(secure_boot(ctx), ctx.signer(alg, **kw))
    return build


def b_pubkey(ctx):
    return Result(secure_boot(ctx), ctx.signer("ESP256", kid=False,
                                               kccs=True), notes=[
        "COSE has no plain \"public key\" header parameter. The closest "
        "registered one is `kccs` (14, RFC 9528): a CWT Claims Set whose "
        "`cnf` claim holds a COSE_Key. As with MCUboot's PUBKEY TLV, the "
        "recipient must still match the key against a provisioned trust "
        "anchor, so it can sit in the unprotected bucket (it is a hint, "
        "like `kid`).",
    ])


def b_pure(ctx):
    r = Result(secure_boot(ctx), ctx.signer("Ed25519"))
    r.notes.append(
        "MCUboot's pure mode signs the whole image (header, body and "
        "protected TLVs) with PureEdDSA. imgtool still emits a SHA-512 "
        "hash TLV (its comment says the hash TLV is not present), and the "
        "bootloader ignores it under MCUBOOT_SIGN_PURE, so it is 68 dead "
        "bytes. KEYHASH is SHA-512 of the key here (64 bytes). SUIT has "
        "no equivalent: the signature always covers the manifest digest, "
        "and the manifest binds the image by `image-digest`. So this "
        "envelope is identical in shape to the ed25519 one.")
    return r


def b_encrypted(method, recipient, keylen=16, sig="ESP256"):
    def build(ctx):
        if method in ("A128KW", "A256KW"):
            rk = load_kek(recipient)
        else:
            rk = load_pub(recipient)
        enc = S.encrypt_payload(method, rk, ctx.payload,
                                seed=ctx.img.tlv("SHA256").value
                                if ctx.img.tlv("SHA256") else b"",
                                keylen=keylen)
        check_decrypt(method, recipient, enc, ctx.payload)
        r = Result(install_flow(ctx, enc_info=enc.info), ctx.signer(sig),
                   notes=list(enc.notes),
                   files={"payload.enc": enc.ciphertext},
                   slot_body=enc.ciphertext)
        r.notes.append(
            "The encryption info is a manifest parameter, so it is covered "
            "by the signature. MCUboot keeps the matching `ENC_*` TLV in "
            "the unprotected area; tampering there is caught only because "
            "a wrong key decrypts to an image whose hash fails.")
        r.notes.append(
            "Ciphertext is detached (`payload.enc`), as with MCUboot, where "
            "the encrypted body sits in the secondary slot. The CEK, IV and "
            "ephemeral key are derived from a fixed seed so the samples are "
            "reproducible; the MCUboot side uses fresh randomness.")
        return r
    return build


def check_decrypt(method, recipient, enc, payload):
    """Unwrap the CEK with the repo's private key and decrypt."""
    info = cbor2.loads(encode(enc.info))
    rec = info.value[3][0]
    if method in ("A128KW", "A256KW"):
        cek = aes_key_unwrap(load_kek(recipient), rec[2])
    elif method == "RSAES-OAEP-256":
        priv = load_key(recipient.replace("-pub", "-priv"))
        cek = priv.decrypt(rec[2], padding.OAEP(
            mgf=padding.MGF1(hashes.SHA256()), algorithm=hashes.SHA256(),
            label=None))
    else:
        priv = load_key(recipient.replace("-pub", "-priv"))
        eph = rec[1][-1]
        if eph[1] == 1:
            z = priv.exchange(x25519.X25519PublicKey.from_public_bytes(eph[-2]))
        else:
            from cryptography.hazmat.primitives.asymmetric import ec
            pub = ec.EllipticCurvePublicNumbers(
                int.from_bytes(eph[-2], "big"), int.from_bytes(eph[-3], "big"),
                ec.SECP256R1()).public_key()
            z = priv.exchange(ec.ECDH(), pub)
        kw_alg, bits = (-3, 128) if method.endswith("A128KW") else (-5, 256)
        from cryptography.hazmat.primitives.kdf.hkdf import HKDF
        kek = HKDF(algorithm=hashes.SHA256(), length=bits // 8, salt=None,
                   info=S._kdf_context(kw_alg, bits, rec[0])).derive(z)
        cek = aes_key_unwrap(kek, rec[2])
    assert cek == enc.cek
    d = Cipher(algorithms.AES(cek), modes.CTR(info.value[1][5])).decryptor()
    assert d.update(enc.ciphertext) + d.finalize() == payload


def b_sec_cnt(ctx):
    cnt = int.from_bytes(ctx.img.tlv("SEC_CNT").value, "little")
    return Result(secure_boot(ctx, seq=C(cnt, "MCUboot SEC_CNT")),
                  ctx.signer("ESP256"), notes=[
        "SUIT's anti-rollback value is the manifest sequence number. It "
        "is mandatory and always inside the signed manifest, so it can "
        "never be found in an unprotected location.",
    ])


def b_uuid(ctx):
    vid = ctx.img.tlv("UUID_VID").value
    cid = ctx.img.tlv("UUID_CID").value
    return Result(secure_boot(
        ctx,
        params={S.p_vendor: C(vid, "UUID5(DNS, \"example.com\")"),
                S.p_class: C(cid, "UUID5(vendor-id, \"board-x\")")},
        conds=[(S.c_vendor, S.REP_COND), (S.c_class, S.REP_COND)]),
        ctx.signer("ESP256"), notes=[
        "imgtool derives these exactly as manifest-38 8.4.8.2 recommends: "
        "vendor = UUID5(DNS namespace, domain), class = UUID5(vendor, "
        "class info). The 16-byte values are identical on both sides.",
    ])


def b_dependency(ctx):
    dep = ctx.img.tlv("DEPENDENCY").value
    img_id = dep[0]
    maj, mnr, rev, build = dep[4], dep[5], int.from_bytes(dep[6:8], "little"), \
        int.from_bytes(dep[8:12], "little")
    other = S.component(bytes([img_id]), b"\x00",
                        note=f"image {img_id}, primary slot")
    vmatch = BW([S.CMP_GE, C([maj, mnr, rev, 0],
                             f">= {maj}.{mnr}.{rev}, build +{build} dropped")])
    m = {
        S.M_VERSION: 1,
        S.M_SEQ: 0,
        S.M_COMMON: common([PRIMARY, other], [
            (S.d_set_index, 0),
            (S.d_override, {S.p_digest: ctx.image_digest(),
                            S.p_size: len(ctx.payload)})]),
        S.M_SET_VERSION: ctx.set_version(),
        S.M_VALIDATE: BW(Seq([
            (S.d_set_index, img_id),
            (S.d_override, {S.p_version: vmatch}),
            (S.c_version, S.REP_COND),
            (S.d_set_index, 0),
            (S.c_image_match, S.REP_COND)])),
        S.M_INVOKE: BW(Seq([(S.d_set_index, 0), (S.d_invoke, S.REP_DIR)])),
    }
    return Result(m, ctx.signer("ESP256"), notes=[
        "MCUboot's DEPENDENCY TLV is a minimum version of another image "
        "slot. The SUIT equivalent is a version condition "
        "(update-management `version` parameter plus `condition-version`) "
        "on a second component, not a trust-domains dependency, which "
        "would reference another *manifest* by digest.",
        "SUIT version comparison has no build number (update-management "
        "4.4.1 forbids build metadata), while MCUboot can include it "
        "(MCUBOOT_VERSION_CMP_USE_BUILD_NUMBER).",
    ])


def b_boot_record(ctx):
    br = cbor2.loads(ctx.img.tlv("BOOT_RECORD").value)
    kh = ctx.img.tlv("KEYHASH").value
    coswid = {
        K(0, "tag-id"): C(hashlib.sha256(b"tag" + ctx.payload).digest()[:16],
                          "any unique id"),
        K(12, "tag-version"): 0,
        K(1, "software-name"): C(br[1], "boot record sw_type"),
        K(13, "software-version"): C(br[4], "boot record version"),
        K(14, "version-scheme"): C(16384, "semver"),
        # one-or-more<T> is `T / [2* T]`: a single entity or file is
        # the bare map, never a one-element array (RFC 9393 2.10).
        K(2, "entity"): {
            K(31, "entity-name"): "Example signer",
            K(33, "role"): C(1, "tag-creator"),
            K(34, "thumbprint"): C([C(1, "sha-256"), kh],
                                   "boot record signer-id"),
        },
        K(6, "payload"): {K(17, "file"): {
            K(24, "fs-name"): "image0.bin",
            K(20, "size"): len(ctx.payload),
            K(7, "hash"): C([C(1, "sha-256"),
                             hashlib.sha256(ctx.payload).digest()],
                            "boot record measurement"),
        }},
    }
    return Result(secure_boot(ctx, members={S.M_COSWID: BW(coswid)}),
                  ctx.signer("ESP256"), notes=[
        "MCUboot's BOOT_RECORD TLV is a CBOR map (PSA attestation software "
        "component claims) that imgtool builds with a zeroed measurement "
        "for the bootloader to fill in. The nearest SUIT element is "
        "`coswid` (update-management), a CoSWID tag inside the signed "
        "manifest. The bootloader would report the manifest digest, not "
        "a patched record, via suit-report / EAT.",
        f"Decoded MCUboot boot record: {br!r}",
    ])


def b_compression(ctx):
    body = ctx.img.body
    cand = {S.p_digest: S.digest_param(ctx.digest_alg, body),
            S.p_size: C(len(body), "compressed size")}
    vendor = {K(-1, "vendor: content transform"): "lzma2"}
    m = install_flow(ctx, candidate_digest=cand,
                     extra_source_params=vendor)
    return Result(m, ctx.signer("ESP256"), files={"payload.lzma2": body},
                  slot_body=body,
                  notes=[
        "SUIT has no standard compression parameter yet (manifest-38 4: "
        "\"may be standardized in the future\"). This sample uses a "
        "negative, application-specific parameter label, as manifest-38 "
        "8.1 allows.",
        "MCUboot needs DECOMP_SIZE, DECOMP_SHA and a second signature "
        "(DECOMP_SIGNATURE) because the decompressed image in the primary "
        "slot must carry its own self-validating TLVs. In SUIT one signed "
        "manifest holds both digests (compressed candidate and "
        "decompressed result), so one signature covers both.",
    ])


def b_custom(ctx):
    t = next(t for t in ctx.img.tlvs if t.name == "VENDOR")
    return Result(secure_boot(ctx, params={
        K(-1, f"custom parameter (MCUboot TLV {t.type:#06x})"): t.value}),
        ctx.signer("ESP256"), notes=[
        "Vendor TLVs (types xxA0-xxFF) are protected and opaque per-image "
        "data. The SUIT equivalent is `suit-parameter-custom`: any "
        "negative parameter key, with an int, bool, tstr or bstr value, "
        "set on the component in the signed shared sequence. The base "
        "CDDL accepts it as is.",
        "A vendor *manifest member* with a negative key would not "
        "validate against the base CDDL: SUIT_Manifest only accepts "
        "extensions declared through `$$SUIT_Manifest_Extensions`, so an "
        "application would have to publish its own CDDL extension.",
    ])


def b_install(directive, note):
    def build(ctx):
        return Result(install_flow(ctx, directive=directive),
                      ctx.signer("ESP256"), notes=[note])
    return build


def b_direct_xip(ctx):
    slot = 1
    return Result(secure_boot(
        ctx, params={S.p_slot: C(slot, f"slot B, linked for "
                                       f"{ctx.img.load_addr:#x}")},
        validate_pre=[(S.c_slot, S.REP_SLOT)]),
        ctx.signer("ESP256"), notes=[
        "MCUboot's ROM_FIXED flag plus `ih_load_addr` says which flash "
        "address the image was linked for. SUIT has no address field; "
        "the manifest names a slot (`component-slot`) and the device maps "
        "slots to addresses. In direct-xip MCUboot chooses between slots "
        "by version; the SUIT A/B template (manifest-38 7.7) uses one "
        "manifest with `try-each` over both slots.",
    ])


def b_ram_load(ctx):
    addr = ctx.img.load_addr
    ram = S.component(b"\x00", b"\x02", addr.to_bytes(4, "big"),
                      note=f"image 0, RAM load region at {addr:#010x}")
    m = {
        S.M_VERSION: 1,
        S.M_SEQ: 0,
        S.M_COMMON: common([PRIMARY, ram], [
            (S.d_set_index, C(True, "all components")),
            (S.d_override, {S.p_digest: ctx.image_digest(),
                            S.p_size: len(ctx.payload)})]),
        S.M_SET_VERSION: ctx.set_version(),
        S.M_VALIDATE: BW(Seq([(S.d_set_index, 0),
                              (S.c_image_match, S.REP_COND)])),
        S.M_LOAD: BW(Seq([(S.d_set_index, 1),
                          (S.d_override, {S.p_source: C(0, "flash slot")}),
                          (S.d_copy, S.REP_DIR),
                          (S.c_image_match, S.REP_COND)])),
        S.M_INVOKE: BW(Seq([(S.d_set_index, 1), (S.d_invoke, S.REP_DIR)])),
    }
    return Result(m, ctx.signer("ESP256"), notes=[
        "MCUboot's RAM_LOAD flag plus `ih_load_addr` becomes a `load` "
        "command sequence that copies the flash component into a RAM "
        "component (manifest-38 Example 4). SUIT has no load-address "
        "parameter; here the address is put in the RAM component's "
        "identifier, which the manifest signs.",
    ])


# ----------------------------------------------------------------------
# The configuration matrix

P256 = "root-ec-p256.pem"
ED = "root-ed25519.pem"

CONFIGS = [
    # --- signature and key handling
    Config("01-hash-only", "Hash only (no signature)", "Signature", [],
           b_hash_only, MAP_HEADER + [MAP_HASH], key_file=None,
           profile="none (no authentication)"),
    Config("02-ecdsa-p256", "ECDSA P-256, key hash", "Signature",
           ["--key", P256], b_sig("ESP256"), ecdsa_p256_map(),
           profile="suit-sha256-esp256-* (auth part)"),
    Config("03-ecdsa-p256-pubkey", "ECDSA P-256, embedded public key",
           "Signature", ["--key", P256, "--public-key-format", "full"],
           b_pubkey, MAP_HEADER + [
               MAP_HASH,
               ("`PUBKEY` TLV (unprotected, DER SubjectPublicKeyInfo)",
                "COSE `kccs` header (unprotected) holding a COSE_Key"),
               ("`ECDSA_SIG` TLV", "COSE_Sign1, ESP256")]),
    Config("04-ecdsa-p384", "ECDSA P-384 with SHA-384", "Signature",
           ["--key", "root-ec-p384.pem"], b_sig("ESP384"), MAP_HEADER + [
               ("`SHA384` TLV", "`image-digest` with SHA-384 (-43)"),
               MAP_KEYHASH,
               ("`ECDSA_SIG` TLV (DER)", "COSE_Sign1, ESP384, raw r||s "
                "(96 bytes)")],
           key_file="root-ec-p384.pem", profile="none (not in MTI)"),
    Config("05-ed25519", "Ed25519 over the image hash", "Signature",
           ["--key", ED], b_sig("Ed25519"), MAP_HEADER + [
               MAP_HASH, MAP_KEYHASH,
               ("`ED25519` TLV", "COSE_Sign1, Ed25519 (-19)")],
           key_file=ED, profile="suit-sha256-ed25519-* (auth part)"),
    Config("06-ed25519-pure", "Ed25519 pure (signs whole image)",
           "Signature", ["--key", ED, "--pure"], b_pure, MAP_HEADER + [
               ("`SHA512` TLV, emitted by imgtool but ignored by the "
                "bootloader under `MCUBOOT_SIGN_PURE`",
                "`image-digest` (SHA-256 here, per the Ed25519 MTI "
                "profile)"),
               ("`SIG_PURE` TLV (unprotected)", "no equivalent"),
               MAP_KEYHASH,
               ("`ED25519` TLV over the whole image",
                "COSE_Sign1, Ed25519, over the manifest digest")],
           key_file=ED, profile="suit-sha256-ed25519-* (auth part)",
           suit_digest="sha256"),
    Config("07-rsa-2048", "RSA-2048 PSS", "Signature",
           ["--key", "root-rsa-2048.pem"], b_sig("PS256"), MAP_HEADER + [
               MAP_HASH, MAP_KEYHASH,
               ("`RSA2048_PSS` TLV", "COSE_Sign1, PS256 (-37)")],
           key_file="root-rsa-2048.pem", profile="none (not in MTI)"),
    Config("08-rsa-3072", "RSA-3072 PSS", "Signature",
           ["--key", "root-rsa-3072.pem"], b_sig("PS256"), MAP_HEADER + [
               MAP_HASH, MAP_KEYHASH,
               ("`RSA3072_PSS` TLV", "COSE_Sign1, PS256 (-37)")],
           key_file="root-rsa-3072.pem", profile="none (not in MTI)"),

    # --- encryption
    Config("09-enc-kw128", "AES-128 key wrap, AES-128-CTR", "Encryption",
           ["--key", P256, "--encrypt", "enc-aes128kw.b64"],
           b_encrypted("A128KW", "enc-aes128kw.b64"), MAP_HEADER + [
               ("header flag `ENCRYPTED_AES128`",
                "presence of `encryption-info`"),
               MAP_HASH, MAP_KEYHASH, ("`ECDSA_SIG` TLV", "COSE_Sign1"),
               ("`ENC_KW` TLV (unprotected): wrapped key",
                "`encryption-info` (signed): COSE_Encrypt, A128KW recipient"),
               ("AES-CTR, all-zero counter", "A128CTR with explicit IV")],
           profile="hmac-a128kw-a128ctr key/enc part, ESP256 auth"),
    Config("10-enc-kw256", "AES-256 key wrap, AES-256-CTR", "Encryption",
           ["--key", P256, "--encrypt", "enc-aes256kw.b64",
            "--encrypt-keylen", "256"],
           b_encrypted("A256KW", "enc-aes256kw.b64", keylen=32),
           MAP_HEADER + [
               ("header flag `ENCRYPTED_AES256`",
                "presence of `encryption-info`"),
               MAP_HASH, MAP_KEYHASH, ("`ECDSA_SIG` TLV", "COSE_Sign1"),
               ("`ENC_KW` TLV (unprotected)",
                "`encryption-info` (signed), A256KW recipient"),
               ("AES-256-CTR, zero counter", "A256CTR with explicit IV")],
           profile="hsslms-a256kw-a256ctr key/enc part, ESP256 auth"),
    Config("11-enc-ec256", "ECIES P-256", "Encryption",
           ["--key", P256, "--encrypt", "enc-ec256-pub.pem"],
           b_encrypted("ECDH-ES+A128KW", "enc-ec256-pub.pem"),
           MAP_HEADER + [
               ("header flag `ENCRYPTED_AES128`",
                "presence of `encryption-info`"),
               MAP_HASH, MAP_KEYHASH, ("`ECDSA_SIG` TLV", "COSE_Sign1"),
               ("`ENC_EC256` TLV (unprotected): 65-byte point + 32-byte "
                "HMAC + 16-byte AES-CTR-encrypted key",
                "`encryption-info` (signed): ECDH-ES + A128KW recipient, "
                "ephemeral COSE_Key + 24-byte wrapped CEK")],
           profile="suit-sha256-esp256-ecdh-a128ctr"),
    Config("12-enc-x25519", "ECIES X25519 (Ed25519 signature)",
           "Encryption", ["--key", ED, "--encrypt", "enc-x25519-pub.pem"],
           b_encrypted("ECDH-ES+A128KW", "enc-x25519-pub.pem",
                       sig="Ed25519"),
           MAP_HEADER + [
               ("header flag `ENCRYPTED_AES128`",
                "presence of `encryption-info`"),
               MAP_HASH, MAP_KEYHASH, ("`ED25519` TLV", "COSE_Sign1"),
               ("`ENC_X25519` TLV (unprotected): 32-byte key + 32-byte "
                "HMAC + 16-byte encrypted key",
                "`encryption-info` (signed): ECDH-ES + A128KW recipient, "
                "OKP X25519 ephemeral key + 24-byte wrapped CEK")],
           key_file=ED, profile="suit-sha256-ed25519-ecdh-a128ctr"),
    Config("13-enc-rsa2048", "RSA-OAEP-2048 key transport (RSA-2048 "
           "signature)", "Encryption",
           ["--key", "root-rsa-2048.pem", "--encrypt", "enc-rsa2048-pub.pem"],
           b_encrypted("RSAES-OAEP-256", "enc-rsa2048-pub.pem", sig="PS256"),
           MAP_HEADER + [
               ("header flag `ENCRYPTED_AES128`",
                "presence of `encryption-info`"),
               MAP_HASH, MAP_KEYHASH, ("`RSA2048_PSS` TLV",
                                       "COSE_Sign1, PS256"),
               ("`ENC_RSA2048` TLV (unprotected)",
                "`encryption-info` (signed), RSAES-OAEP w/ SHA-256 "
                "recipient")],
           key_file="root-rsa-2048.pem", profile="none (not in MTI)"),

    # --- protected metadata
    Config("14-security-counter", "Security counter", "Protected TLVs",
           ["--key", P256, "--security-counter", "3"], b_sec_cnt,
           MAP_HEADER[:3] + [
               ("`SEC_CNT` TLV (protected)", "`manifest-sequence-number`"),
               MAP_HASH, MAP_KEYHASH, ("`ECDSA_SIG` TLV", "COSE_Sign1")]),
    Config("15-uuid-vid-cid", "Vendor and class UUIDs", "Protected TLVs",
           ["--key", P256, "--vid", "example.com", "--cid", "board-x"],
           b_uuid, MAP_HEADER + [
               ("`UUID_VID` TLV (protected)",
                "`vendor-id` parameter + `condition-vendor-identifier`"),
               ("`UUID_CID` TLV (protected)",
                "`class-id` parameter + `condition-class-identifier`"),
               MAP_HASH, MAP_KEYHASH, ("`ECDSA_SIG` TLV", "COSE_Sign1")]),
    Config("16-dependency", "Dependency on image 1 >= 1.2.0",
           "Protected TLVs",
           ["--key", P256, "--dependencies", "(1, 1.2.0+0)"], b_dependency,
           MAP_HEADER + [
               ("`DEPENDENCY` TLV (protected): image id + min version",
                "second component + `version` parameter + "
                "`condition-version` (update-management)"),
               MAP_HASH, MAP_KEYHASH, ("`ECDSA_SIG` TLV", "COSE_Sign1")]),
    Config("17-boot-record", "Measured boot record", "Protected TLVs",
           ["--key", P256, "--boot-record", "app"], b_boot_record,
           MAP_HEADER + [
               ("`BOOT_RECORD` TLV (protected, CBOR PSA claims)",
                "`coswid` manifest member (update-management)"),
               MAP_HASH, MAP_KEYHASH, ("`ECDSA_SIG` TLV", "COSE_Sign1")]),
    Config("18-compression", "LZMA2 compression", "Protected TLVs",
           ["--key", P256, "--compression", "lzma2"], b_compression,
           MAP_HEADER + [
               ("header flag `COMPRESSED_LZMA2`",
                "vendor parameter (no standard yet)"),
               ("hash TLV over the compressed image",
                "`image-digest` of the candidate (secondary) component"),
               ("`DECOMP_SIZE` TLV (protected)", "`image-size` of primary"),
               ("`DECOMP_SHA` TLV (protected)",
                "`image-digest` of primary"),
               ("`DECOMP_SIGNATURE` TLV (protected)",
                "not needed: one signature covers both digests"),
               MAP_KEYHASH, ("`ECDSA_SIG` TLV", "COSE_Sign1")],
           payload=compressible_payload),
    Config("19-custom-tlv", "Vendor (custom) TLV", "Protected TLVs",
           ["--key", P256, "--custom-tlv", "0xa0", "0x0123456789abcdef"],
           b_custom, MAP_HEADER + [
               ("vendor TLV 0x00a0 (protected)",
                "`suit-parameter-custom` (negative parameter key) in the "
                "shared sequence"),
               MAP_HASH, MAP_KEYHASH, ("`ECDSA_SIG` TLV", "COSE_Sign1")]),

    # --- install and boot modes (bootloader config in MCUboot)
    Config("20-overwrite", "Upgrade by overwrite", "Install mode",
           ["--key", P256], b_install(
               S.d_copy,
               "In MCUboot the upgrade method is a bootloader build option "
               "and is not in the image; the TLVs here are identical to "
               "02-ecdsa-p256. In SUIT the manifest author states it: an "
               "`install` sequence that checks the secondary slot, copies "
               "it, and checks the result."),
           ecdsa_p256_map() + [
               ("bootloader config (overwrite-only)",
                "`install` sequence with `directive-copy`")]),
    Config("21-swap", "Upgrade by swap", "Install mode",
           ["--key", P256], b_install(
               S.d_swap,
               "As 20-overwrite, but with `directive-swap`. MCUboot's "
               "test/confirm/revert state lives in the image trailer and "
               "has no SUIT equivalent; SUIT leaves revert policy to the "
               "device."),
           ecdsa_p256_map() + [
               ("bootloader config (swap-*)",
                "`install` sequence with `directive-swap`"),
               ("trailer: swap state, image-ok, copy-done",
                "none (device-local state)")]),
    Config("22-direct-xip", "Direct XIP, image linked for slot B",
           "Install mode", ["--key", P256, "--rom-fixed", "0x20000"],
           b_direct_xip, ecdsa_p256_map() + [
               ("header flag `ROM_FIXED` + `ih_load_addr`",
                "`slot` parameter + `condition-component-slot`")]),
    Config("23-ram-load", "RAM load", "Install mode",
           ["--key", P256, "--load-addr", "0x20000000"], b_ram_load,
           ecdsa_p256_map() + [
               ("header flag `RAM_LOAD` + `ih_load_addr`",
                "`load` sequence copying into a RAM component")]),
]


# ----------------------------------------------------------------------

def run(cfg: Config, work: Path) -> dict:
    d = OUT / cfg.slug
    if d.exists():
        shutil.rmtree(d)
    d.mkdir(parents=True)

    payload = cfg.payload()
    (d / "payload.bin").write_bytes(payload)
    img = mcuboot.sign(d / "payload.bin", d / "mcuboot-signed.bin",
                       ["--version", VERSION, *cfg.imgtool])
    mc_txt = mcuboot.describe(img)
    (d / "mcuboot.txt").write_text(mc_txt)

    ctx = Ctx(payload, img, cfg.key_file, cfg.suit_digest)
    res = cfg.build(ctx)
    env, env_bytes = S.envelope(res.manifest, ctx.digest_alg, res.signer,
                                res.extra)
    for name, data in res.files.items():
        (d / name).write_bytes(data)
    # Round trip: our bytes must decode back to the same structure.
    assert cbor2.dumps(cbor2.loads(env_bytes)) == env_bytes
    env_edn = edn(env)
    (d / "suit.cbor").write_bytes(env_bytes)
    (d / "suit.edn").write_text(env_edn + "\n")
    (d / "suit.hex").write_text(hexdump(env_bytes) + "\n")

    # The proposed slot image: locator header + body + envelope.
    body = res.slot_body if res.slot_body is not None else payload
    slot = slotimage.SlotImage(mcuboot.HEADER_SIZE, body, env_bytes)
    slot_bytes = slot.to_bytes()
    (d / "suit-image.bin").write_bytes(slot_bytes)
    back = slotimage.parse(slot_bytes)
    assert back.envelope == env_bytes and back.body == body
    # After verification the bootloader checks the header's img_size
    # against the manifest; the body must be one of the declared sizes.
    assert len(body) in image_sizes(res.manifest), (len(body),
                                                    image_sizes(res.manifest))
    slot_rows = slotimage.layout(slot)
    (d / "suit-image.txt").write_text(layout_text(
        "Proposed SUIT slot image", slot_rows, len(slot_bytes)))
    mc_rows = mcuboot_layout(img)

    auth = cbor2.loads(cbor2.loads(env_bytes).value[2])
    sig_block = len(cbor2.dumps(auth[1])) if len(auth) > 1 else 0
    manifest_len = len(cbor2.dumps(cbor2.loads(env_bytes).value[3]))
    row = dict(slug=cfg.slug, title=cfg.title, group=cfg.group,
               mcuboot=img.metadata_size, prot=img.prot_area,
               unprot=img.unprot_area, suit=len(env_bytes),
               manifest=manifest_len, sigblock=sig_block,
               profile=cfg.profile, mc_image=len(img.raw),
               suit_image=len(slot_bytes))

    cmd = " ".join(["imgtool sign", "--header-size 0x200 --pad-header",
                    "--align 4 --slot-size 0x20000", "--version", VERSION,
                    *cfg.imgtool, "payload.bin", "mcuboot-signed.bin"])
    md = [f"# {cfg.slug}: {cfg.title}", "",
          f"MCUboot command: `{cmd}`", "",
          "| | MCUboot | SUIT |", "|---|---:|---:|",
          f"| Metadata size (bytes) | {img.metadata_size} | "
          f"{len(env_bytes)} |",
          f"| of which signed metadata | {32 + img.prot_area} "
          f"(header + protected TLVs) | {manifest_len} (manifest bstr) |",
          f"| of which signature block | {sig_block_mcuboot(img)} | "
          f"{sig_block} (COSE_Sign1 bstr) |",
          f"| Slot image, header padded to {mcuboot.HEADER_SIZE:#x} | "
          f"{len(img.raw)} | {len(slot_bytes)} |"]
    if cfg.profile:
        md.append(f"| SUIT MTI profile | | {cfg.profile} |")
    md += ["", "## Mapping", "", "| MCUboot | SUIT |", "|---|---|"]
    md += [f"| {a} | {b} |" for a, b in cfg.mapping]
    if res.notes:
        md += ["", "## Notes", ""]
        for n in res.notes:
            md.append(f"- {n}")
    md += ["", "## Slot image layout", "",
           "MCUboot today (`mcuboot-signed.bin`):", "",
           *layout_table(mc_rows, False), "",
           "Proposed: unsigned locator header plus SUIT envelope "
           "(`suit-image.bin`, see `../../design-embedded-suit.md`):", "",
           *layout_table(slot_rows, True)]
    md += ["", "## MCUboot header and TLVs", "", "```", mc_txt.rstrip(),
           "```", "", "## SUIT envelope (EDN)", "", "```", env_edn, "```",
           ""]
    (d / "compare.md").write_text("\n".join(md))
    return row


def image_sizes(x) -> set[int]:
    """All image-size parameter values in an annotated manifest."""
    out: set[int] = set()
    if isinstance(x, (K, C)):
        out |= image_sizes(x.n if isinstance(x, K) else x.v)
    elif isinstance(x, BW):
        out |= image_sizes(x.v)
    elif isinstance(x, Seq):
        for cmd, arg in x.pairs:
            out |= image_sizes(arg)
    elif isinstance(x, list):
        for v in x:
            out |= image_sizes(v)
    elif isinstance(x, dict):
        for k, v in x.items():
            key = k.n if isinstance(k, K) else k
            if key == 14 and isinstance(k, K) and k.name == "image-size":
                val = v.v if isinstance(v, C) else v
                out.add(val)
            else:
                out |= image_sizes(v)
    return out


def mcuboot_layout(img) -> list[tuple[int, int, str]]:
    v = img.version
    h, n = img.hdr_size, img.img_size
    rows = [(0, 32, f"image_header: magic 0x96f3b83d, version "
                    f"{v[0]}.{v[1]}.{v[2]}+{v[3]}, flags {img.flags:#x}"),
            (32, h - 32, "padding"),
            (h, n, "image body")]
    off = h + n
    if img.prot_area:
        rows.append((off, img.prot_area, "protected TLV area"))
        off += img.prot_area
    rows.append((off, img.unprot_area, "unprotected TLV area"))
    return rows


def layout_table(rows, suit_format: bool) -> list[str]:
    out = ["| Offset | Size | Contents | Signed |", "|---:|---:|---|---|"]
    for off, size, what in rows:
        signed = signed_status(what, suit_format)
        out.append(f"| {off:#06x} | {size} | {what} | {signed} |")
    return out


def signed_status(what: str, suit_format: bool) -> str:
    if what.startswith("image_header"):
        return "yes (in image hash)"
    if what.startswith("suit_"):
        return "no (locator only)"
    if what == "padding":
        return "no" if suit_format else "yes (in image hash)"
    if what == "image body":
        return "yes (digest)"
    if what.startswith("protected"):
        return "yes (in image hash)"
    if what.startswith("unprotected"):
        return "no"
    if what == "SUIT_Envelope":
        return "manifest signed; signature and kid not"
    return ""


def layout_text(title, rows, total) -> str:
    lines = [title, ""]
    for off, size, what in rows:
        lines.append(f"  {off:#07x} {size:>6}  {what}")
    lines.append(f"\nTotal: {total} bytes")
    return "\n".join(lines) + "\n"


def sig_block_mcuboot(img) -> int:
    sig_names = {"ECDSA_SIG", "ED25519", "RSA2048_PSS", "RSA3072_PSS",
                 "KEYHASH", "PUBKEY", "SIG_PURE"}
    return sum(4 + len(t.value) for t in img.tlvs
               if t.name in sig_names and not t.protected)


def summary(rows: list[dict]) -> str:
    out = ["# MCUboot TLV vs SUIT envelope samples", "",
           "Generated by `gen/generate.py`; do not edit by hand. Each "
           "directory has `compare.md` (side by side), `mcuboot.txt`, "
           "`suit.edn`, `suit.cbor`, `suit.hex`, the test payload, the "
           "imgtool-signed image and the proposed SUIT slot image "
           "(`suit-image.bin`, `suit-image.txt`).", "",
           "Sizes are metadata only, in bytes. MCUboot counts the 32-byte "
           "header struct plus both TLV areas (not the header padding). "
           "SUIT counts the whole envelope, excluding the payload, which "
           "is detached in every sample.", "",
           "The last two columns are whole slot images with the header "
           "padded to 0x200 and a 4096-byte body: `mcuboot-signed.bin` "
           "and the proposed `suit-image.bin` (12-byte locator header, "
           "8-byte envelope info, envelope). See "
           "`../design-embedded-suit.md`.", "",
           "| Sample | Group | MCUboot | SUIT | SUIT manifest | "
           "SUIT signature | MTI profile | MCUboot image | SUIT image |",
           "|---|---|---:|---:|---:|---:|---|---:|---:|"]
    for r in rows:
        out.append(f"| [{r['slug']}]({r['slug']}/compare.md) {r['title']} "
                   f"| {r['group']} | {r['mcuboot']} | {r['suit']} | "
                   f"{r['manifest']} | {r['sigblock']} | {r['profile']} | "
                   f"{r['mc_image']} | {r['suit_image']} |")
    return "\n".join(out) + "\n"


def main(argv):
    only = set(argv[1:])
    rows = []
    work = OUT / ".work"
    for cfg in CONFIGS:
        if only and cfg.slug not in only:
            continue
        rows.append(run(cfg, work))
        r = rows[-1]
        print(f"{r['slug']:<24} mcuboot {r['mcuboot']:>4}  "
              f"suit {r['suit']:>4}")
    if not only:
        (OUT / "README.md").write_text(summary(rows))


if __name__ == "__main__":
    main(sys.argv)
