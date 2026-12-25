# 18-compression: LZMA2 compression

MCUboot command: `imgtool sign --header-size 0x200 --pad-header --align 4 --slot-size 0x20000 --version 1.2.3+4 --key root-ec-p256.pem --compression lzma2 payload.bin mcuboot-signed.bin`

| | MCUboot | SUIT |
|---|---:|---:|
| Metadata size (bytes) | 305 | 322 |
| of which signed metadata | 154 (header + protected TLVs) | 165 (manifest bstr) |
| of which signature block | 111 | 111 (COSE_Sign1 bstr) |
| Slot image, header padded to 0x200 | 4538 | 4595 |
| SUIT MTI profile | | suit-sha256-esp256-* (auth part) |

## Mapping

| MCUboot | SUIT |
|---|---|
| header `ih_magic`, `ih_hdr_size`, `ih_protect_tlv_size` | none: CBOR is self-delimiting |
| header `ih_img_size` | `image-size` parameter |
| header `ih_ver` (major.minor.revision+build) | `set-version` (update-management), build number dropped |
| (none) | `manifest-sequence-number` (mandatory; 0 here) |
| header flag `COMPRESSED_LZMA2` | vendor parameter (no standard yet) |
| hash TLV over the compressed image | `image-digest` of the candidate (secondary) component |
| `DECOMP_SIZE` TLV (protected) | `image-size` of primary |
| `DECOMP_SHA` TLV (protected) | `image-digest` of primary |
| `DECOMP_SIGNATURE` TLV (protected) | not needed: one signature covers both digests |
| `KEYHASH` TLV (unprotected) | COSE `kid` in the unprotected header |
| `ECDSA_SIG` TLV | COSE_Sign1 |

## Notes

- SUIT has no standard compression parameter yet (manifest-38 4: "may be standardized in the future"). This sample uses a negative, application-specific parameter label, as manifest-38 8.1 allows.
- MCUboot needs DECOMP_SIZE, DECOMP_SHA and a second signature (DECOMP_SIGNATURE) because the decompressed image in the primary slot must carry its own self-validating TLVs. In SUIT one signed manifest holds both digests (compressed candidate and decompressed result), so one signature covers both.

## Slot image layout

MCUboot today (`mcuboot-signed.bin`):

| Offset | Size | Contents | Signed |
|---:|---:|---|---|
| 0x0000 | 32 | image_header: magic 0x96f3b83d, version 1.2.3+4, flags 0x400 | yes (in image hash) |
| 0x0020 | 480 | padding | yes (in image hash) |
| 0x0200 | 3753 | image body | yes (digest) |
| 0x10a9 | 122 | protected TLV area | yes (in image hash) |
| 0x1123 | 151 | unprotected TLV area | no |

Proposed: unsigned locator header plus SUIT envelope (`suit-image.bin`, see `../../design-embedded-suit.md`):

| Offset | Size | Contents | Signed |
|---:|---:|---|---|
| 0x0000 | 12 | suit_image_header: magic 0x96f3b83e, hdr_size 0x200, img_size 3753 | no (locator only) |
| 0x000c | 500 | padding | no |
| 0x0200 | 3753 | image body | yes (digest) |
| 0x10a9 | 8 | suit_envelope_info: magic 0x54495553, len 322 | no (locator only) |
| 0x10b1 | 322 | SUIT_Envelope | manifest signed; signature and kid not |

## MCUboot header and TLVs

```
MCUboot image metadata

Image header: 32 bytes (padded to hdr_size 0x200)
  ih_load_addr        0x00000000
  ih_hdr_size         0x200
  ih_protect_tlv_size 122
  ih_img_size         3753
  ih_flags            0x00000400 COMPRESSED_LZMA2
  ih_ver              1.2.3+4

Protected TLV area: 122 bytes (info magic 0x6908, 4-byte info header)
  0x0070 DECOMP_SIZE        len   4  (+4 header)
      00100000
  0x0071 DECOMP_SHA         len  32  (+4 header)
      bcc10655c81ada17791e918401b7b4de1d9cfddc788b269dde0263e11546db49
  0x0072 DECOMP_SIGNATURE   len  70  (+4 header)
      3044022025d23ab633bf20dee9ef926f03df7099740aa7b23bad46d0141589d7
      0ad1f61e022062820391dc313d6532b22984a4eb7ba8c3aa677cdcd332dbc772
      35522ad44a9d

Unprotected TLV area: 151 bytes (info magic 0x6907, 4-byte info header)
  0x0010 SHA256             len  32  (+4 header)
      dbb6a7cd4b72db206e03b6ef4e49c792de61c3a9584567fee9c4fdbf7b2bd1a4
  0x0001 KEYHASH            len  32  (+4 header)
      e30466f6b8470c1f29070b17f1e2d3e94d445e3f608087fdc711e4382bb538b6
  0x0022 ECDSA_SIG          len  71  (+4 header)
      3045022007a6d2989f45087b9f8fc0a6eee2a1877bd94ce5aa2a3b4e13b05c78
      03df166e022100b43150e151caa582a664936db20db91abc9b260d256c26839e
      fd5ddaf390d0ef

Total metadata: 305 bytes (32 header + 122 protected + 151 unprotected)
```

## SUIT envelope (EDN)

```
107({
    / authentication-wrapper / 2: << [
        / digest / << [
            / algorithm-id / -16 / "sha256" /,
            / digest-bytes / h'b055325587683154208275b1c23457b07adbfabe68d10091418a7e69fb9cdae4'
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
                68ce75e26bc175ba94f8cedab3e6962ea2a8d3075af72117548c289551cf8ab1
                0cd43c344a11e75071f40be2c8797ff4b0ae3a127f69954306542c99a6a52134'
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
                        / digest-bytes / h'b3b57b88de2353660953d3aabc66151e1033c0441769d7ea62d34c7b00080d75'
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
            / directive-set-component-index / 12, 1,
            / directive-override-parameters / 20, {
                / image-digest / 3: << [
                    / algorithm-id / -16 / "sha256" /,
                    / digest-bytes / h'842bea132d9adf8f7c609b588509747ed1b4533778aae5d11d588269189fd476'
                ] >>,
                / image-size / 14: 3753 / compressed size /
            },
            / condition-image-match / 3, 15,
            / directive-set-component-index / 12, 0,
            / directive-override-parameters / 20, {
                / source-component / 22: 1 / secondary slot /,
                / vendor: content transform / -1: "lzma2"
            },
            / directive-copy / 22, 2,
            / condition-image-match / 3, 15
        ] >>
    } >>
})
```
