# 04-ecdsa-p384: ECDSA P-384 with SHA-384

MCUboot command: `imgtool sign --header-size 0x200 --pad-header --align 4 --slot-size 0x20000 --version 1.2.3+4 --key root-ec-p384.pem payload.bin mcuboot-signed.bin`

| | MCUboot | SUIT |
|---|---:|---:|
| Metadata size (bytes) | 248 | 324 |
| of which signed metadata | 32 (header + protected TLVs) | 101 (manifest bstr) |
| of which signature block | 160 | 160 (COSE_Sign1 bstr) |
| Slot image, header padded to 0x200 | 4824 | 4940 |
| SUIT MTI profile | | none (not in MTI) |

## Mapping

| MCUboot | SUIT |
|---|---|
| header `ih_magic`, `ih_hdr_size`, `ih_protect_tlv_size` | none: CBOR is self-delimiting |
| header `ih_img_size` | `image-size` parameter |
| header `ih_ver` (major.minor.revision+build) | `set-version` (update-management), build number dropped |
| (none) | `manifest-sequence-number` (mandatory; 0 here) |
| `SHA384` TLV | `image-digest` with SHA-384 (-43) |
| `KEYHASH` TLV (unprotected) | COSE `kid` in the unprotected header |
| `ECDSA_SIG` TLV (DER) | COSE_Sign1, ESP384, raw r||s (96 bytes) |

## Slot image layout

MCUboot today (`mcuboot-signed.bin`):

| Offset | Size | Contents | Signed |
|---:|---:|---|---|
| 0x0000 | 32 | image_header: magic 0x96f3b83d, version 1.2.3+4, flags 0x0 | yes (in image hash) |
| 0x0020 | 480 | padding | yes (in image hash) |
| 0x0200 | 4096 | image body | yes (digest) |
| 0x1200 | 216 | unprotected TLV area | no |

Proposed: unsigned locator header plus SUIT envelope (`suit-image.bin`, see `../../design-embedded-suit.md`):

| Offset | Size | Contents | Signed |
|---:|---:|---|---|
| 0x0000 | 12 | suit_image_header: magic 0x96f3b83e, hdr_size 0x200, img_size 4096 | no (locator only) |
| 0x000c | 500 | padding | no |
| 0x0200 | 4096 | image body | yes (digest) |
| 0x1200 | 8 | suit_envelope_info: magic 0x54495553, len 324 | no (locator only) |
| 0x1208 | 324 | SUIT_Envelope | manifest signed; signature and kid not |

## MCUboot header and TLVs

```
MCUboot image metadata

Image header: 32 bytes (padded to hdr_size 0x200)
  ih_load_addr        0x00000000
  ih_hdr_size         0x200
  ih_protect_tlv_size 0
  ih_img_size         4096
  ih_flags            0x00000000
  ih_ver              1.2.3+4

Protected TLV area: absent

Unprotected TLV area: 216 bytes (info magic 0x6907, 4-byte info header)
  0x0011 SHA384             len  48  (+4 header)
      a1a3cfc16e48bd5eb5aeee673e3cbcebc1a59f45ad7f72a4c7d438e03f7030dd
      a29f1db8b436eca49f285bcd0b67f4d4
  0x0001 KEYHASH            len  48  (+4 header)
      85b7bd5f5dff9a03a99927adaf6ca6febde822c1a480928324a8e60323715c57
      79461c496a95aee8c4f90b99779f848a
  0x0022 ECDSA_SIG          len 104  (+4 header)
      30660231008dc6acdd3f3fd978c8d6b9f62cf987b211d8049a88196e546c1810
      f738ed7bd2e19b41ee683f5242d1b69bc7fcbe63e3023100a090e286474553e8
      a1f370411b38a3199d055169ea554a203d1fa1366199aab4f3f60746eeaaab59
      76f3597ed440e724

Total metadata: 248 bytes (32 header + 0 protected + 216 unprotected)
```

## SUIT envelope (EDN)

```
107({
    / authentication-wrapper / 2: << [
        / digest / << [
            / algorithm-id / -43 / "sha384" /,
            / digest-bytes / h'
                363f092d88ef8a1cef543de0943fbdf98390c8d5669a22ae00f5968b2d34428a
                9afa154a590e991226a14b319a1f6c70'
        ] >>,
        / signature / << 18([
            / protected / << {
                / alg / 1: -51 / "ESP384" /
            } >>,
            / unprotected / {
                / kid / 4: h'
                    85b7bd5f5dff9a03a99927adaf6ca6febde822c1a480928324a8e60323715c57
                    79461c496a95aee8c4f90b99779f848a' / MCUboot KEYHASH value /
            },
            / payload / null,
            / signature / h'
                73bdf58881c6179b650e961f4f21de216aba1f202e04c1d0773a80f8db7e3117
                542a96ca41e770bd0d248b64091635e9c544804db78e6b9bf7189d59c0a47669
                5390d0354b78613676f01b2207c28db1710e724e163561b8e42b79cd50c1ebe6'
        ]) >>
    ] >>,
    / manifest / 3: << {
        / manifest-version / 1: 1,
        / manifest-sequence-number / 2: 0,
        / common / 3: << {
            / components / 2: [[h'00', h'00'] / image 0, primary slot /],
            / shared-sequence / 4: << [
                / directive-override-parameters / 20, {
                    / image-digest / 3: << [
                        / algorithm-id / -43 / "sha384" /,
                        / digest-bytes / h'
                            35cff6f41559540ef42006c82c52ebe5885b0709b20ecc7d310a471bff92f752
                            5410346c555bf882bd5e03d9b12a1b8a'
                    ] >>,
                    / image-size / 14: 4096
                }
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
