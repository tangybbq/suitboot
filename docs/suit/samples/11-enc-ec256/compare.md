# 11-enc-ec256: ECIES P-256

MCUboot command: `imgtool sign --header-size 0x200 --pad-header --align 4 --slot-size 0x20000 --version 1.2.3+4 --key root-ec-p256.pem --encrypt enc-ec256-pub.pem payload.bin mcuboot-signed.bin`

| | MCUboot | SUIT |
|---|---:|---:|
| Metadata size (bytes) | 299 | 407 |
| of which signed metadata | 32 (header + protected TLVs) | 250 (manifest bstr) |
| of which signature block | 110 | 111 (COSE_Sign1 bstr) |
| Slot image, header padded to 0x200 | 4875 | 5023 |
| SUIT MTI profile | | suit-sha256-esp256-ecdh-a128ctr |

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
| `ENC_EC256` TLV (unprotected): 65-byte point + 32-byte HMAC + 16-byte AES-CTR-encrypted key | `encryption-info` (signed): ECDH-ES + A128KW recipient, ephemeral COSE_Key + 24-byte wrapped CEK |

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
| 0x1200 | 267 | unprotected TLV area | no |

Proposed: unsigned locator header plus SUIT envelope (`suit-image.bin`, see `../../design-embedded-suit.md`):

| Offset | Size | Contents | Signed |
|---:|---:|---|---|
| 0x0000 | 12 | suit_image_header: magic 0x96f3b83e, hdr_size 0x200, img_size 4096 | no (locator only) |
| 0x000c | 500 | padding | no |
| 0x0200 | 4096 | image body | yes (digest) |
| 0x1200 | 8 | suit_envelope_info: magic 0x54495553, len 407 | no (locator only) |
| 0x1208 | 407 | SUIT_Envelope | manifest signed; signature and kid not |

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

Unprotected TLV area: 267 bytes (info magic 0x6907, 4-byte info header)
  0x0010 SHA256             len  32  (+4 header)
      7b2361a32660d55eed997541041da62d271e1a802ee4b476ba09cee3eeabd4d7
  0x0001 KEYHASH            len  32  (+4 header)
      e30466f6b8470c1f29070b17f1e2d3e94d445e3f608087fdc711e4382bb538b6
  0x0022 ECDSA_SIG          len  70  (+4 header)
      3044022007c84317a922ca2eea2e4663e3947472f390572535ef9a2e9ae1762a
      40599f15022061156beb421d738aba659dd696f7076ef43a0c58f36ad6a6f69c
      aa4be18b1a96
  0x0032 ENC_EC256          len 113  (+4 header)
      04bf7fc22db3634f512e5d7faccadfdbd406bdce903f2e50aa0da3d5a540b5a2
      17a3f668db5386deb53a696dafefdc7072f6e663beca5017b724e14cf37debf8
      20b1a55c83354853f6f6171f6f6dc7468fab01653db8389704247891b6dd6c06
      cc3e055306421527f4a7b993df34aaebaf

Total metadata: 299 bytes (32 header + 0 protected + 267 unprotected)
```

## SUIT envelope (EDN)

```
107({
    / authentication-wrapper / 2: << [
        / digest / << [
            / algorithm-id / -16 / "sha256" /,
            / digest-bytes / h'be4966b85b3f7785d524ba5da6beccb331da26489a3906df49d95d9fcbe4db9a'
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
                54719bf6e5fb587f602e02384ae9f5f52e3e43320edfa5ae428cf22ae5ce713c
                8fb097b022c54f60e6d500d0ce13cd0e43c4c5de8edc7c2e6c48c9d22534ee5a'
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
                                    / kty / 1: 2 / EC2 /,
                                    / crv / -1: 1 / P-256 /,
                                    / x / -2: h'e2d3bff214e8bc766516fbb30f788bdc9e49cd766f473b2ad420edc4ea659646',
                                    / y / -3: h'6a31219415e8e6c53b3bc5af0d3b90fe4c4b5825a3d713f56d7138b7e64b5991'
                                }
                            },
                            / wrapped CEK / h'ab8da0c25f5b5924c47ba0c07b384ae739d268a9114c4b95'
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
