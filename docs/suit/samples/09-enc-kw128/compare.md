# 09-enc-kw128: AES-128 key wrap, AES-128-CTR

MCUboot command: `imgtool sign --header-size 0x200 --pad-header --align 4 --slot-size 0x20000 --version 1.2.3+4 --key root-ec-p256.pem --encrypt enc-aes128kw.b64 payload.bin mcuboot-signed.bin`

| | MCUboot | SUIT |
|---|---:|---:|
| Metadata size (bytes) | 212 | 329 |
| of which signed metadata | 32 (header + protected TLVs) | 172 (manifest bstr) |
| of which signature block | 112 | 111 (COSE_Sign1 bstr) |
| Slot image, header padded to 0x200 | 4788 | 4945 |
| SUIT MTI profile | | hmac-a128kw-a128ctr key/enc part, ESP256 auth |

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
| `ECDSA_SIG` TLV | COSE_Sign1 |
| `ENC_KW` TLV (unprotected): wrapped key | `encryption-info` (signed): COSE_Encrypt, A128KW recipient |
| AES-CTR, all-zero counter | A128CTR with explicit IV |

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
| 0x1200 | 180 | unprotected TLV area | no |

Proposed: unsigned locator header plus SUIT envelope (`suit-image.bin`, see `../../design-embedded-suit.md`):

| Offset | Size | Contents | Signed |
|---:|---:|---|---|
| 0x0000 | 12 | suit_image_header: magic 0x96f3b83e, hdr_size 0x200, img_size 4096 | no (locator only) |
| 0x000c | 500 | padding | no |
| 0x0200 | 4096 | image body | yes (digest) |
| 0x1200 | 8 | suit_envelope_info: magic 0x54495553, len 329 | no (locator only) |
| 0x1208 | 329 | SUIT_Envelope | manifest signed; signature and kid not |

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

Unprotected TLV area: 180 bytes (info magic 0x6907, 4-byte info header)
  0x0010 SHA256             len  32  (+4 header)
      7b2361a32660d55eed997541041da62d271e1a802ee4b476ba09cee3eeabd4d7
  0x0001 KEYHASH            len  32  (+4 header)
      e30466f6b8470c1f29070b17f1e2d3e94d445e3f608087fdc711e4382bb538b6
  0x0022 ECDSA_SIG          len  72  (+4 header)
      3046022100927a63399bf30d8e571b6cbcea4d3b6a8f2b03abdc7a8e79cc382c
      d48dedf0f8022100d8b4dd18c22dfe8ff2e77e5ba2fba756fb1ea13737cc214f
      87a2f66f471979c6
  0x0031 ENC_KW             len  24  (+4 header)
      018a6f9212fcc301ad0ffa72756512bf6383ad91594b1978

Total metadata: 212 bytes (32 header + 0 protected + 180 unprotected)
```

## SUIT envelope (EDN)

```
107({
    / authentication-wrapper / 2: << [
        / digest / << [
            / algorithm-id / -16 / "sha256" /,
            / digest-bytes / h'0fd443a737cba07136fbbdf2b1e7f41fa8f7f503488594a06af460c0da70cc24'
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
                97c991ced88b73fe5cbade4f96423b78dca9525fa0f09c33361cb432ea2d8f46
                974d0f08cdab6e3d8946bd64c2422988bbc10baaa7112864131e1041dffc55e5'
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
                            / protected / h'',
                            / unprotected / {
                                / alg / 1: -3 / "A128KW" /
                            },
                            / wrapped CEK / h'a8206f1c6c8dab31ccd174003d07169c126b0233e87c5e2f'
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
