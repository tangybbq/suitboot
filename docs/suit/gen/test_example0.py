"""Known-answer test against draft-ietf-suit-manifest-38 Appendix B.1.

Rebuilds Example 0 with the edn/suit helpers and checks that the
envelope bytes match the draft, then verifies the draft's ES256
signature using the same Sig_structure construction the generator
uses.  If this passes, the encoder, map ordering, bstr wrapping and
detached-payload signing all agree with the draft.
"""

import uuid

import cbor2
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.hazmat.primitives.asymmetric.utils import encode_dss_signature

import suit as S
from edn import BW, C, K, Seq, encode

UNSIGNED = bytes.fromhex(
    "d86ba2025827815824822f58206658ea560262696dd1f13b782239a064da"
    "7c6c5cbaf52fded428a6fc83c7e5af035871a50101020003585fa2028181"
    "41000458568614a40150fa6b4a53d5ad5fdfbe9de663e4d41ffe02501492"
    "af1425695e48bf429b2d51f2ab45035824822f5820001122334455667788"
    "99aabbccddeeff0123456789abcdeffedcba98765432100e1987d0010f02"
    "0f074382030f0943821702")

SIGNED = bytes.fromhex(
    "d86ba2025873825824822f58206658ea560262696dd1f13b782239a064da"
    "7c6c5cbaf52fded428a6fc83c7e5af584ad28443a10126a0f65840408d08"
    "16f9b510749bf6a51b066951e08a4438f849eb092a1ac768eed9de696c1b"
    "1dd35d82ef149e6a73a61976ad2cfe78444b8064293350a122f332cb49f0"
    "da035871a50101020003585fa202818141000458568614a40150fa6b4a53"
    "d5ad5fdfbe9de663e4d41ffe02501492af1425695e48bf429b2d51f2ab45"
    "035824822f582000112233445566778899aabbccddeeff0123456789abcd"
    "effedcba98765432100e1987d0010f020f074382030f0943821702")

PUBKEY = b"""-----BEGIN PUBLIC KEY-----
MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEhJaBGq4LqqvSYVcYnuzaJr6qi/Eb
bz/m4rVlnIXbwK07HypLbAmBMcCjbazR14vTgdzfsJwFLbM5kdtzOLSolg==
-----END PUBLIC KEY-----
"""


def example0_manifest():
    image_digest = [K(S.ALG["sha256"], "algorithm-id"),
                    K(bytes.fromhex("00112233445566778899aabbccddeeff"
                                    "0123456789abcdeffedcba9876543210"),
                      "digest-bytes")]
    return {
        S.M_VERSION: 1,
        S.M_SEQ: 0,
        S.M_COMMON: BW({
            S.CO_COMPONENTS: [[b"\x00"]],
            S.CO_SHARED: BW(Seq([
                (S.d_override, {
                    S.p_vendor: uuid.UUID(
                        "fa6b4a53-d5ad-5fdf-be9d-e663e4d41ffe").bytes,
                    S.p_class: uuid.UUID(
                        "1492af14-2569-5e48-bf42-9b2d51f2ab45").bytes,
                    S.p_digest: BW(image_digest),
                    S.p_size: 34768,
                }),
                (S.c_vendor, S.REP_COND),
                (S.c_class, S.REP_COND),
            ])),
        }),
        S.M_VALIDATE: BW(Seq([(S.c_image_match, S.REP_COND)])),
        S.M_INVOKE: BW(Seq([(S.d_invoke, S.REP_DIR)])),
    }


def test_unsigned_envelope_matches_draft():
    _, b = S.envelope(example0_manifest(), "sha256", None)
    assert b == UNSIGNED, (b.hex(), UNSIGNED.hex())


def test_draft_signature_verifies():
    env = cbor2.loads(SIGNED)
    auth = cbor2.loads(env.value[2])
    digest_bytes = auth[0]
    sign1 = cbor2.loads(auth[1])
    assert sign1.tag == 18
    prot, unprot, payload, sig = sign1.value
    assert payload is None
    tbs = cbor2.dumps(["Signature1", prot, b"", digest_bytes])
    pub = serialization.load_pem_public_key(PUBKEY)
    der = encode_dss_signature(int.from_bytes(sig[:32], "big"),
                               int.from_bytes(sig[32:], "big"))
    pub.verify(der, tbs, ec.ECDSA(hashes.SHA256()))
    # And our manifest digest is the one that was signed.
    _, ours = S.envelope(example0_manifest(), "sha256", None)
    assert cbor2.loads(cbor2.loads(ours).value[2])[0] == digest_bytes


if __name__ == "__main__":
    test_unsigned_envelope_matches_draft()
    test_draft_signature_verifies()
    print("example 0: unsigned envelope matches, draft signature verifies")
