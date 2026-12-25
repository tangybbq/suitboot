# 12-enc-x25519: ECIES X25519 (Ed25519 signature)

MCUboot command: `imgtool sign --header-size 0x200 --pad-header --align 4 --slot-size 0x20000 --version 1.2.3+4 --key root-ed25519.pem --encrypt enc-x25519-pub.pem payload.bin mcuboot-signed.bin`

| | MCUboot | SUIT |
|---|---:|---:|
| Metadata size (bytes) | 260 | 372 |
| of which signed metadata | 32 (header + protected TLVs) | 215 (manifest bstr) |
| of which signature block | 104 | 111 (COSE_Sign1 bstr) |
| Slot image, header padded to 0x200 | 4836 | 4988 |
| SUIT MTI profile | | suit-sha256-ed25519-ecdh-a128ctr |

## Mapping

| MCUboot | SUIT |
|---|---|
| header `ih_magic`, `ih_hdr_size`, `ih_protect_tlv_size` | none: CBOR is self-delimiting |
| header `ih_img_size` | `image-size` parameter |
| header `ih_ver` (major.minor.revision+build) | `set-version` (update-management), build number dropped |
| (none) | `manifest-sequence-number` (mandatory; 0 here) |
| header flag `ENCRYPTED_AES128` | presence of `encryption-info` |
| `SHA256`/`SHA384` TLV over header+image+protected TLVs | `image-digest` over the image only; the authentication wrapper's digest covers the manifest |
| `KEYHASH` TLV (unprotected) | COSE `kid` in the unprotected header |
| `ED25519` TLV | COSE_Sign1 |
| `ENC_X25519` TLV (unprotected): 32-byte key + 32-byte HMAC + 16-byte encrypted key | `encryption-info` (signed): ECDH-ES + A128KW recipient, OKP X25519 ephemeral key + 24-byte wrapped CEK |

## Notes

- The encryption info is a manifest parameter, so it is covered by the signature. MCUboot keeps the matching `ENC_*` TLV in the unprotected area; tampering there is caught only because a wrong key decrypts to an image whose hash fails.
- Ciphertext is detached (`payload.enc`), as with MCUboot, where the encrypted body sits in the secondary slot. The CEK, IV and ephemeral key are derived from a fixed seed so the samples are reproducible; the MCUboot side uses fresh randomness.

## Slot image layout

MCUboot today (`mcuboot-signed.bin`):

| Offset | Size | Contents | Signed |
|---:|---:|---|---|
| 0x0000 | 32 | image_header: magic 0x96f3b83d, version 1.2.3+4, flags 0x4 | yes (in image hash) |
| 0x0020 | 480 | padding | yes (in image hash) |
| 0x0200 | 4096 | image body | yes (digest) |
| 0x1200 | 228 | unprotected TLV area | no |

Proposed: unsigned locator header plus SUIT envelope (`suit-image.bin`, see `../../design-embedded-suit.md`):

| Offset | Size | Contents | Signed |
|---:|---:|---|---|
| 0x0000 | 12 | suit_image_header: magic 0x96f3b83e, hdr_size 0x200, img_size 4096 | no (locator only) |
| 0x000c | 500 | padding | no |
| 0x0200 | 4096 | image body | yes (digest) |
| 0x1200 | 8 | suit_envelope_info: magic 0x54495553, len 372 | no (locator only) |
| 0x1208 | 372 | SUIT_Envelope | manifest signed; signature and kid not |

## MCUboot header and TLVs

```
MCUboot image metadata

Image header: 32 bytes (padded to hdr_size 0x200)
  ih_load_addr        0x00000000
  ih_hdr_size         0x200
  ih_protect_tlv_size 0
  ih_img_size         4096
  ih_flags            0x00000004 ENCRYPTED_AES128
  ih_ver              1.2.3+4

Protected TLV area: absent

Unprotected TLV area: 228 bytes (info magic 0x6907, 4-byte info header)
  0x0010 SHA256             len  32  (+4 header)
      7b2361a32660d55eed997541041da62d271e1a802ee4b476ba09cee3eeabd4d7
  0x0001 KEYHASH            len  32  (+4 header)
      c1907fa4eac7fae3840a78902b6f0710b037e9968e5c6274a12a28790c7d4e3c
  0x0024 ED25519            len  64  (+4 header)
      7439cccc24dbadd17c0b989b2ffd2e4e1c12d50e03f992e43e8f70391fd10394
      f731100a033d4815cd7a713cadca7a32ed7987372b4fdfa065afdae22073a80a
  0x0033 ENC_X25519         len  80  (+4 header)
      dd7e072b1c62a697ed0946590353d68a9b8d3f34b0341c59eccfd820a48b607a
      bc6c03431e642d70fbc4a7dccc44871dbe4c12da528c8eea2d96881858526745
      4b3d5aa7ecbb80231fcd043878a3655a

Total metadata: 260 bytes (32 header + 0 protected + 228 unprotected)
```

## SUIT envelope (EDN)

```
107({
    / authentication-wrapper / 2: << [
        / digest / << [
            / algorithm-id / -16 / "sha256" /,
            / digest-bytes / h'58459c192aaaed666ec8a809c5b084df296d1c6ec91f54e16985977f416d45d7'
        ] >>,
        / signature / << 18([
            / protected / << {
                / alg / 1: -19 / "Ed25519" /
            } >>,
            / unprotected / {
                / kid / 4: h'c1907fa4eac7fae3840a78902b6f0710b037e9968e5c6274a12a28790c7d4e3c' / MCUboot KEYHASH value /
            },
            / payload / null,
            / signature / h'
                c67987644b9b4e60c7c5f4c5d40cdb5edd4e1c2ab5aaa5b141f4b61b86481b7e
                c22ba0ca832118ce200f4446932323ef5245334dd61c195673d1f41aaed9960b'
        ]) >>
    ] >>,
    / manifest / 3: << {
        / manifest-version / 1: 1,
        / manifest-sequence-number / 2: 0,
        / common / 3: << {
            / components / 2: [
                [h'00', h'00'] / image 0, primary slot /,
                [h'00', h'01'] / image 0, secondary slot /
            ],
            / shared-sequence / 4: << [
                / directive-set-component-index / 12, 0,
                / directive-override-parameters / 20, {
                    / image-digest / 3: << [
                        / algorithm-id / -16 / "sha256" /,
                        / digest-bytes / h'49c8c2f454ff22a1bb741060486e0573dbe533be429d95cadc38d8a666c59bed'
                    ] >>,
                    / image-size / 14: 4096
                }
            ] >>
        } >>,
        / set-version / 6: << [1, 2, 3, 0] / 1.2.3 final; build +4 dropped / >>,
        / validate / 7: << [
            / directive-set-component-index / 12, 0,
            / condition-image-match / 3, 15
        ] >>,
        / invoke / 9: << [
            / directive-set-component-index / 12, 0,
            / directive-invoke / 23, 2
        ] >>,
        / install / 20: << [
            / directive-set-component-index / 12, 0,
            / directive-override-parameters / 20, {
                / encryption-info / 19: << 96([
                    / protected / h'',
                    / unprotected / {
                        / alg / 1: -65534 / "A128CTR" /,
                        / IV / 5: h'036caf419f999f407e4f06b81e1bb649'
                    },
                    / detached ciphertext / null,
                    / recipients / [
                        [
                            / protected / << {
                                / alg / 1: -29 / "ECDH-ES + A128KW" /
                            } >>,
                            / unprotected / {
                                / ephemeral key / -1: {
                                    / kty / 1: 1 / OKP /,
                                    / crv / -1: 4 / X25519 /,
                                    / x / -2: h'9328c585d794d94ab001fd7576360893bc90d1674b682da4007075a5eac5da07'
                                }
                            },
                            / wrapped CEK / h'aae735421f5dcfe751adf6a0c714f83d384d5bcb0314ce8b'
                        ]
                    ]
                ]) >>,
                / source-component / 22: 1 / secondary slot /
            },
            / directive-copy / 22, 2,
            / condition-image-match / 3, 15
        ] >>
    } >>
})
```
