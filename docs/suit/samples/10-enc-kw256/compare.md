# 10-enc-kw256: AES-256 key wrap, AES-256-CTR

MCUboot command: `imgtool sign --header-size 0x200 --pad-header --align 4 --slot-size 0x20000 --version 1.2.3+4 --key root-ec-p256.pem --encrypt enc-aes256kw.b64 --encrypt-keylen 256 payload.bin mcuboot-signed.bin`

| | MCUboot | SUIT |
|---|---:|---:|
| Metadata size (bytes) | 227 | 345 |
| of which signed metadata | 32 (header + protected TLVs) | 188 (manifest bstr) |
| of which signature block | 111 | 111 (COSE_Sign1 bstr) |
| Slot image, header padded to 0x200 | 4803 | 4961 |
| SUIT MTI profile | | hsslms-a256kw-a256ctr key/enc part, ESP256 auth |

## Mapping

| MCUboot | SUIT |
|---|---|
| header `ih_magic`, `ih_hdr_size`, `ih_protect_tlv_size` | none: CBOR is self-delimiting |
| header `ih_img_size` | `image-size` parameter |
| header `ih_ver` (major.minor.revision+build) | `set-version` (update-management), build number dropped |
| (none) | `manifest-sequence-number` (mandatory; 0 here) |
| header flag `ENCRYPTED_AES256` | presence of `encryption-info` |
| `SHA256`/`SHA384` TLV over header+image+protected TLVs | `image-digest` over the image only; the authentication wrapper's digest covers the manifest |
| `KEYHASH` TLV (unprotected) | COSE `kid` in the unprotected header |
| `ECDSA_SIG` TLV | COSE_Sign1 |
| `ENC_KW` TLV (unprotected) | `encryption-info` (signed), A256KW recipient |
| AES-256-CTR, zero counter | A256CTR with explicit IV |

## Notes

- The encryption info is a manifest parameter, so it is covered by the signature. MCUboot keeps the matching `ENC_*` TLV in the unprotected area; tampering there is caught only because a wrong key decrypts to an image whose hash fails.
- Ciphertext is detached (`payload.enc`), as with MCUboot, where the encrypted body sits in the secondary slot. The CEK, IV and ephemeral key are derived from a fixed seed so the samples are reproducible; the MCUboot side uses fresh randomness.

## Slot image layout

MCUboot today (`mcuboot-signed.bin`):

| Offset | Size | Contents | Signed |
|---:|---:|---|---|
| 0x0000 | 32 | image_header: magic 0x96f3b83d, version 1.2.3+4, flags 0x8 | yes (in image hash) |
| 0x0020 | 480 | padding | yes (in image hash) |
| 0x0200 | 4096 | image body | yes (digest) |
| 0x1200 | 195 | unprotected TLV area | no |

Proposed: unsigned locator header plus SUIT envelope (`suit-image.bin`, see `../../design-embedded-suit.md`):

| Offset | Size | Contents | Signed |
|---:|---:|---|---|
| 0x0000 | 12 | suit_image_header: magic 0x96f3b83e, hdr_size 0x200, img_size 4096 | no (locator only) |
| 0x000c | 500 | padding | no |
| 0x0200 | 4096 | image body | yes (digest) |
| 0x1200 | 8 | suit_envelope_info: magic 0x54495553, len 345 | no (locator only) |
| 0x1208 | 345 | SUIT_Envelope | manifest signed; signature and kid not |

## MCUboot header and TLVs

```
MCUboot image metadata

Image header: 32 bytes (padded to hdr_size 0x200)
  ih_load_addr        0x00000000
  ih_hdr_size         0x200
  ih_protect_tlv_size 0
  ih_img_size         4096
  ih_flags            0x00000008 ENCRYPTED_AES256
  ih_ver              1.2.3+4

Protected TLV area: absent

Unprotected TLV area: 195 bytes (info magic 0x6907, 4-byte info header)
  0x0010 SHA256             len  32  (+4 header)
      14dfd5ca77c73b44bea05dcbaeed370a6622697fd394b1350891a0a68689ab3f
  0x0001 KEYHASH            len  32  (+4 header)
      e30466f6b8470c1f29070b17f1e2d3e94d445e3f608087fdc711e4382bb538b6
  0x0022 ECDSA_SIG          len  71  (+4 header)
      304502204826abc55dbd8b26699616b8962c48c27b8e2aa98570c84fb4743eef
      8e7246f7022100f9ddf9d2a9b9b9f4d04900f5d6fe9662301a49a86cb1cadc9a
      35e57a482a7906
  0x0031 ENC_KW             len  40  (+4 header)
      3079aab293ba36affac9da6ef90a9a18c164f55259431c070b42b67118ed73d3
      6550a88e07b19b06

Total metadata: 227 bytes (32 header + 0 protected + 195 unprotected)
```

## SUIT envelope (EDN)

```
107({
    / authentication-wrapper / 2: << [
        / digest / << [
            / algorithm-id / -16 / "sha256" /,
            / digest-bytes / h'ddfd0de7e3f396c70bf37996a5f85c6af0dd0bb7a943bcb99b7cc70604ebdf5c'
        ] >>,
        / signature / << 18([
            / protected / << {
                / alg / 1: -9 / "ESP256" /
            } >>,
            / unprotected / {
                / kid / 4: h'e30466f6b8470c1f29070b17f1e2d3e94d445e3f608087fdc711e4382bb538b6' / MCUboot KEYHASH value /
            },
            / payload / null,
            / signature / h'
                934ea37729ecc6a28a0de7ab3bb13b5fe1437645ddab199427ca4aa64ee93e87
                27f7e819072c3b81693b7c4403ae468ecbb2eb8df5fe692da48d19657b2abcfd'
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
                        / alg / 1: -65532 / "A256CTR" /,
                        / IV / 5: h'17e9b559e5b9794234ce4bc2f2a8f089'
                    },
                    / detached ciphertext / null,
                    / recipients / [
                        [
                            / protected / h'',
                            / unprotected / {
                                / alg / 1: -5 / "A256KW" /
                            },
                            / wrapped CEK / h'
                                a74749c7e4cc04432b79b07dbb2291b9a57328b25830e4f70d209c71578d4ced
                                fe0acda18725c695'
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
