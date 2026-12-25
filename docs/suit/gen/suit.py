"""SUIT envelope and COSE construction for the comparison samples.

Codepoints come from draft-ietf-suit-manifest-38 Appendix A and the
extension drafts in ../ (update-management-17, firmware-encryption-26,
trust-domains-12).  COSE algorithm identifiers are from the IANA COSE
registry (../iana/cose-algorithms.csv).

firmware-encryption-26 still carries suit-parameter-encryption-info
as TBD19 with 19 as the proposed value; 19 is used here.
"""

from __future__ import annotations

import hashlib
import os
from dataclasses import dataclass, field

import cbor2
from cryptography.hazmat.primitives import hashes
from cryptography.hazmat.primitives.asymmetric import ec, ed25519, padding, rsa, x25519
from cryptography.hazmat.primitives.asymmetric.utils import decode_dss_signature
from cryptography.hazmat.primitives.ciphers import Cipher, algorithms, modes
from cryptography.hazmat.primitives.kdf.hkdf import HKDF
from cryptography.hazmat.primitives.keywrap import aes_key_wrap
from cryptography.hazmat.primitives.serialization import Encoding, PublicFormat

from edn import BW, C, K, Seq, encode

# ----------------------------------------------------------------------
# Labels

# Envelope (manifest-38 A, trust-domains-12)
ENV_DELEGATION = K(1, "delegation")
ENV_AUTH = K(2, "authentication-wrapper")
ENV_MANIFEST = K(3, "manifest")

# Manifest
M_VERSION = K(1, "manifest-version")
M_SEQ = K(2, "manifest-sequence-number")
M_COMMON = K(3, "common")
M_SET_VERSION = K(6, "set-version")          # update-management
M_VALIDATE = K(7, "validate")
M_LOAD = K(8, "load")
M_INVOKE = K(9, "invoke")
M_COSWID = K(14, "coswid")                   # update-management
M_INSTALL = K(20, "install")

# Common
CO_COMPONENTS = K(2, "components")
CO_SHARED = K(4, "shared-sequence")

# Conditions
c_vendor = K(1, "condition-vendor-identifier")
c_class = K(2, "condition-class-identifier")
c_image_match = K(3, "condition-image-match")
c_slot = K(5, "condition-component-slot")
c_version = K(28, "condition-version")       # update-management

# Directives
d_set_index = K(12, "directive-set-component-index")
d_try_each = K(15, "directive-try-each")
d_override = K(20, "directive-override-parameters")
d_copy = K(22, "directive-copy")
d_invoke = K(23, "directive-invoke")
d_swap = K(31, "directive-swap")

# Parameters
p_vendor = K(1, "vendor-id")
p_class = K(2, "class-id")
p_digest = K(3, "image-digest")
p_slot = K(5, "slot")
p_size = K(14, "image-size")
p_source = K(22, "source-component")
p_enc_info = K(19, "encryption-info")         # firmware-encryption (TBD19)
p_version = K(28, "version")                  # update-management

# Reporting policies, as in the manifest-38 examples
REP_COND = 15   # all four record/sysinfo bits
REP_DIR = 2     # record on failure
REP_SLOT = 5

# Version comparison types (update-management)
CMP_GE = C(2, "greater-equal")

# COSE header labels
H_ALG = K(1, "alg")
H_KID = K(4, "kid")
H_IV = K(5, "IV")
H_KCCS = K(14, "kccs")
H_EPHEMERAL = K(-1, "ephemeral key")

# COSE algorithms
ALG = {
    "sha256": C(-16, '"sha256"'),
    "sha384": C(-43, '"sha384"'),
    "sha512": C(-44, '"sha512"'),
    "ESP256": C(-9, '"ESP256"'),
    "ESP384": C(-51, '"ESP384"'),
    "Ed25519": C(-19, '"Ed25519"'),
    "PS256": C(-37, '"PS256"'),
    "A128KW": C(-3, '"A128KW"'),
    "A256KW": C(-5, '"A256KW"'),
    "ECDH-ES+A128KW": C(-29, '"ECDH-ES + A128KW"'),
    "ECDH-ES+A256KW": C(-31, '"ECDH-ES + A256KW"'),
    "RSAES-OAEP-256": C(-41, '"RSAES-OAEP w/ SHA-256"'),
    "A128CTR": C(-65534, '"A128CTR"'),
    "A256CTR": C(-65532, '"A256CTR"'),
}

HASHES = {"sha256": hashlib.sha256, "sha384": hashlib.sha384,
          "sha512": hashlib.sha512}


def suit_digest(alg: str, data: bytes):
    return [K(ALG[alg], "algorithm-id"),
            K(HASHES[alg](data).digest(), "digest-bytes")]


def digest_param(alg: str, data: bytes):
    return BW(suit_digest(alg, data))


def component(*parts: bytes, note: str | None = None):
    c = list(parts)
    return C(c, note) if note else c


# ----------------------------------------------------------------------
# COSE_Sign1 (detached payload), per manifest-38 8.3

@dataclass
class Signer:
    alg: str            # key into ALG
    key: object         # cryptography private key
    kid: bytes | None = None
    kccs: object | None = None   # annotated COSE_Key for a kccs header

    def sign(self, tbs: bytes) -> bytes:
        k = self.key
        if isinstance(k, ec.EllipticCurvePrivateKey):
            h = hashes.SHA256() if self.alg == "ESP256" else hashes.SHA384()
            der = k.sign(tbs, ec.ECDSA(h, deterministic_signing=True))
            r, s = decode_dss_signature(der)
            n = (k.curve.key_size + 7) // 8
            return r.to_bytes(n, "big") + s.to_bytes(n, "big")
        if isinstance(k, ed25519.Ed25519PrivateKey):
            return k.sign(tbs)
        if isinstance(k, rsa.RSAPrivateKey):
            # COSE PS256: salt length equals the hash length (RFC 8230 2)
            return k.sign(tbs, padding.PSS(mgf=padding.MGF1(hashes.SHA256()),
                                           salt_length=32), hashes.SHA256())
        raise TypeError(type(k))

    def verify(self, tbs: bytes, sig: bytes) -> None:
        pub = self.key.public_key()
        if isinstance(pub, ec.EllipticCurvePublicKey):
            from cryptography.hazmat.primitives.asymmetric.utils import (
                encode_dss_signature)
            n = len(sig) // 2
            der = encode_dss_signature(int.from_bytes(sig[:n], "big"),
                                       int.from_bytes(sig[n:], "big"))
            h = hashes.SHA256() if self.alg == "ESP256" else hashes.SHA384()
            pub.verify(der, tbs, ec.ECDSA(h))
        elif isinstance(pub, ed25519.Ed25519PublicKey):
            pub.verify(sig, tbs)
        else:
            pub.verify(sig, tbs, padding.PSS(mgf=padding.MGF1(hashes.SHA256()),
                                             salt_length=32), hashes.SHA256())


def cose_sign1(signer: Signer, detached: bytes):
    protected = {H_ALG: ALG[signer.alg]}
    unprotected = {}
    if signer.kid is not None:
        unprotected[H_KID] = C(signer.kid, "MCUboot KEYHASH value")
    if signer.kccs is not None:
        unprotected[H_KCCS] = signer.kccs
    prot_bytes = encode(protected)
    tbs = cbor2.dumps(["Signature1", prot_bytes, b"", detached])
    sig = signer.sign(tbs)
    signer.verify(tbs, sig)
    return cbor2.CBORTag(18, [K(BW(protected), "protected"),
                              K(unprotected, "unprotected"),
                              K(None, "payload"),
                              K(sig, "signature")])


# ----------------------------------------------------------------------
# COSE keys

def cose_key(pub) -> dict:
    if isinstance(pub, ec.EllipticCurvePublicKey):
        n = (pub.curve.key_size + 7) // 8
        nums = pub.public_numbers()
        crv = {256: C(1, "P-256"), 384: C(2, "P-384")}[pub.curve.key_size]
        return {K(1, "kty"): C(2, "EC2"), K(-1, "crv"): crv,
                K(-2, "x"): nums.x.to_bytes(n, "big"),
                K(-3, "y"): nums.y.to_bytes(n, "big")}
    if isinstance(pub, x25519.X25519PublicKey):
        return {K(1, "kty"): C(1, "OKP"), K(-1, "crv"): C(4, "X25519"),
                K(-2, "x"): pub.public_bytes(Encoding.Raw, PublicFormat.Raw)}
    if isinstance(pub, ed25519.Ed25519PublicKey):
        return {K(1, "kty"): C(1, "OKP"), K(-1, "crv"): C(6, "Ed25519"),
                K(-2, "x"): pub.public_bytes(Encoding.Raw, PublicFormat.Raw)}
    if isinstance(pub, rsa.RSAPublicKey):
        nums = pub.public_numbers()
        nlen = (pub.key_size + 7) // 8
        return {K(1, "kty"): C(3, "RSA"),
                K(-1, "n"): nums.n.to_bytes(nlen, "big"),
                K(-2, "e"): nums.e.to_bytes(3, "big")}
    raise TypeError(type(pub))


def kccs(pub):
    """CWT Claims Set carrying the key in a cnf claim (RFC 9528 kccs)."""
    return {K(8, "cnf"): {K(1, "COSE_Key"): cose_key(pub)}}


# ----------------------------------------------------------------------
# Payload encryption, per firmware-encryption-26 sections 5 and 6

@dataclass
class Encrypted:
    info: object          # annotated SUIT_Encryption_Info
    ciphertext: bytes
    cek: bytes
    iv: bytes
    notes: list = field(default_factory=list)


def _ctr(cek: bytes, iv: bytes, data: bytes) -> bytes:
    e = Cipher(algorithms.AES(cek), modes.CTR(iv)).encryptor()
    return e.update(data) + e.finalize()


def _kdf_context(kw_alg: int, bits: int, protected: bytes) -> bytes:
    # firmware-encryption-26 Figure 7
    return cbor2.dumps([kw_alg, [None, None, None], [None, None, None],
                        [bits, protected, b"SUIT Payload Encryption"]])


def encrypt_payload(method: str, recipient_pub, payload: bytes, seed: bytes,
                    keylen: int = 16) -> Encrypted:
    """Encrypt payload with a fresh CEK and wrap it for one recipient.

    The CEK, IV and ephemeral key are derived from seed so that the
    samples are reproducible.  Real tooling must use fresh randomness.
    """
    cek = hashlib.sha256(b"cek" + seed).digest()[:keylen]
    iv = hashlib.sha256(b"iv" + seed).digest()[:16]
    ctr_alg = "A128CTR" if keylen == 16 else "A256CTR"
    ct = _ctr(cek, iv, payload)
    notes = []

    if method in ("A128KW", "A256KW"):
        recipient = [K(b"", "protected"),
                     K({H_ALG: ALG[method]}, "unprotected"),
                     K(aes_key_wrap(recipient_pub, cek), "wrapped CEK")]
    elif method in ("ECDH-ES+A128KW", "ECDH-ES+A256KW"):
        kw_alg, bits = (-3, 128) if method == "ECDH-ES+A128KW" else (-5, 256)
        eph_seed = hashlib.sha256(b"eph" + seed).digest()
        if isinstance(recipient_pub, x25519.X25519PublicKey):
            eph = x25519.X25519PrivateKey.from_private_bytes(eph_seed)
            z = eph.exchange(recipient_pub)
        else:
            eph = ec.derive_private_key(
                int.from_bytes(eph_seed, "big") % (2**255), ec.SECP256R1())
            z = eph.exchange(ec.ECDH(), recipient_pub)
        protected = {H_ALG: ALG[method]}
        prot_bytes = encode(protected)
        kek = HKDF(algorithm=hashes.SHA256(), length=bits // 8, salt=None,
                   info=_kdf_context(kw_alg, bits, prot_bytes)).derive(z)
        recipient = [K(BW(protected), "protected"),
                     K({H_EPHEMERAL: cose_key(eph.public_key())},
                       "unprotected"),
                     K(aes_key_wrap(kek, cek), "wrapped CEK")]
    elif method == "RSAES-OAEP-256":
        wrapped = recipient_pub.encrypt(
            cek, padding.OAEP(mgf=padding.MGF1(hashes.SHA256()),
                              algorithm=hashes.SHA256(), label=None))
        recipient = [K(b"", "protected"),
                     K({H_ALG: ALG[method]}, "unprotected"),
                     K(wrapped, "encrypted CEK")]
        notes.append("RSAES-OAEP key transport is valid COSE (RFC 8230) "
                     "but is not in any SUIT MTI profile.")
    else:
        raise ValueError(method)

    info = cbor2.CBORTag(96, [
        K(b"", "protected"),
        K({H_ALG: ALG[ctr_alg], H_IV: iv}, "unprotected"),
        K(None, "detached ciphertext"),
        K([recipient], "recipients"),
    ])
    return Encrypted(info=info, ciphertext=ct, cek=cek, iv=iv, notes=notes)


# ----------------------------------------------------------------------
# Envelope

def envelope(manifest: dict, digest_alg: str, signer: Signer | None,
             extra: dict | None = None):
    """Build a tagged SUIT_Envelope; returns (annotated, encoded bytes)."""
    manifest_bw = BW(manifest)
    manifest_bytes = encode(manifest_bw)   # the bstr-wrapped manifest
    dig = suit_digest(digest_alg, manifest_bytes)
    dig_bytes = encode(dig)
    auth = [K(BW(dig), "digest")]
    if signer is not None:
        auth.append(K(BW(cose_sign1(signer, dig_bytes)), "signature"))
    env = {ENV_AUTH: BW(auth), ENV_MANIFEST: manifest_bw}
    if extra:
        env.update(extra)
    tagged = cbor2.CBORTag(107, env)
    return tagged, encode(tagged)

