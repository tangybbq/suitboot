# 15-uuid-vid-cid: Vendor and class UUIDs

MCUboot command: `imgtool sign --header-size 0x200 --pad-header --align 4 --slot-size 0x20000 --version 1.2.3+4 --key root-ec-p256.pem --vid example.com --cid board-x payload.bin mcuboot-signed.bin`

| | MCUboot | SUIT |
|---|---:|---:|
| Metadata size (bytes) | 227 | 281 |
| of which signed metadata | 76 (header + protected TLVs) | 124 (manifest bstr) |
| of which signature block | 111 | 111 (COSE_Sign1 bstr) |
| Slot image, header padded to 0x200 | 4803 | 4897 |
| SUIT MTI profile | | suit-sha256-esp256-* (auth part) |

## Mapping

| MCUboot | SUIT |
|---|---|
| header `ih_magic`, `ih_hdr_size`, `ih_protect_tlv_size` | none: CBOR is self-delimiting |
| header `ih_img_size` | `image-size` parameter |
| header `ih_ver` (major.minor.revision+build) | `set-version` (update-management), build number dropped |
| (none) | `manifest-sequence-number` (mandatory; 0 here) |
| `UUID_VID` TLV (protected) | `vendor-id` parameter + `condition-vendor-identifier` |
| `UUID_CID` TLV (protected) | `class-id` parameter + `condition-class-identifier` |
| `SHA256`/`SHA384` TLV over header+image+protected TLVs | `image-digest` over the image only; the authentication wrapper's digest covers the manifest |
| `KEYHASH` TLV (unprotected) | COSE `kid` in the unprotected header |
| `ECDSA_SIG` TLV | COSE_Sign1 |

## Notes

- imgtool derives these exactly as manifest-38 8.4.8.2 recommends: vendor = UUID5(DNS namespace, domain), class = UUID5(vendor, class info). The 16-byte values are identical on both sides.

## Slot image layout

MCUboot today (`mcuboot-signed.bin`):

| Offset | Size | Contents | Signed |
|---:|---:|---|---|
| 0x0000 | 32 | image_header: magic 0x96f3b83d, version 1.2.3+4, flags 0x0 | yes (in image hash) |
| 0x0020 | 480 | padding | yes (in image hash) |
| 0x0200 | 4096 | image body | yes (digest) |
| 0x1200 | 44 | protected TLV area | yes (in image hash) |
| 0x122c | 151 | unprotected TLV area | no |

Proposed: unsigned locator header plus SUIT envelope (`suit-image.bin`, see `../../design-embedded-suit.md`):

| Offset | Size | Contents | Signed |
|---:|---:|---|---|
| 0x0000 | 12 | suit_image_header: magic 0x96f3b83e, hdr_size 0x200, img_size 4096 | no (locator only) |
| 0x000c | 500 | padding | no |
| 0x0200 | 4096 | image body | yes (digest) |
| 0x1200 | 8 | suit_envelope_info: magic 0x54495553, len 281 | no (locator only) |
| 0x1208 | 281 | SUIT_Envelope | manifest signed; signature and kid not |

## MCUboot header and TLVs

```
MCUboot image metadata

Image header: 32 bytes (padded to hdr_size 0x200)
  ih_load_addr        0x00000000
  ih_hdr_size         0x200
  ih_protect_tlv_size 44
  ih_img_size         4096
  ih_flags            0x00000000
  ih_ver              1.2.3+4

Protected TLV area: 44 bytes (info magic 0x6908, 4-byte info header)
  0x0074 UUID_VID           len  16  (+4 header)
      cfbff0d193755685968c48ce8b15ae17
  0x0075 UUID_CID           len  16  (+4 header)
      a80bb2f46438551591317d69f880f025

Unprotected TLV area: 151 bytes (info magic 0x6907, 4-byte info header)
  0x0010 SHA256             len  32  (+4 header)
      15c1dd4fff25ceed7041fc1b11c9a076dbda02c138ac9a7f6b30a65b962b275d
  0x0001 KEYHASH            len  32  (+4 header)
      e30466f6b8470c1f29070b17f1e2d3e94d445e3f608087fdc711e4382bb538b6
  0x0022 ECDSA_SIG          len  71  (+4 header)
      3045022020049996bf2ae42f808cfb71adaf6a0d1c6010ad0b3e2162a316c373
      333661d002210090e128aa6cdd0f415429756b526447ba995c45699f09d8e71f
      6ee89bcbcb7f9e

Total metadata: 227 bytes (32 header + 44 protected + 151 unprotected)
```

## SUIT envelope (EDN)

```
107({
    / authentication-wrapper / 2: << [
        / digest / << [
            / algorithm-id / -16 / "sha256" /,
            / digest-bytes / h'7275fe1d40b81059e638fd53ab8caae86f63bc4ea71e9c025c5005a69af65797'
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
                fd15a19647ca5eefe1b1ae117b62ff0b9c62d55ca29f582a0cb4b81f4073ecbd
                3b062d4070555d6abc7832e98741e75e7038f8b26633ebd9950dd6860a3f1f97'
        ]) >>
    ] >>,
    / manifest / 3: << {
        / manifest-version / 1: 1,
        / manifest-sequence-number / 2: 0,
        / common / 3: << {
            / components / 2: [[h'00', h'00'] / image 0, primary slot /],
            / shared-sequence / 4: << [
                / directive-override-parameters / 20, {
                    / vendor-id / 1: h'cfbff0d193755685968c48ce8b15ae17' / UUID5(DNS, "example.com") /,
                    / class-id / 2: h'a80bb2f46438551591317d69f880f025' / UUID5(vendor-id, "board-x") /,
                    / image-digest / 3: << [
                        / algorithm-id / -16 / "sha256" /,
                        / digest-bytes / h'49c8c2f454ff22a1bb741060486e0573dbe533be429d95cadc38d8a666c59bed'
                    ] >>,
                    / image-size / 14: 4096
                },
                / condition-vendor-identifier / 1, 15,
                / condition-class-identifier / 2, 15
            ] >>
        } >>,
        / set-version / 6: << [1, 2, 3, 0] / 1.2.3 final; build +4 dropped / >>,
        / validate / 7: << [
            / condition-image-match / 3, 15
        ] >>,
        / invoke / 9: << [
            / directive-invoke / 23, 2
        ] >>
    } >>
})
```
