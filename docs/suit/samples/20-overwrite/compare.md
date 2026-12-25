# 20-overwrite: Upgrade by overwrite

MCUboot command: `imgtool sign --header-size 0x200 --pad-header --align 4 --slot-size 0x20000 --version 1.2.3+4 --key root-ec-p256.pem payload.bin mcuboot-signed.bin`

| | MCUboot | SUIT |
|---|---:|---:|
| Metadata size (bytes) | 184 | 269 |
| of which signed metadata | 32 (header + protected TLVs) | 112 (manifest bstr) |
| of which signature block | 112 | 111 (COSE_Sign1 bstr) |
| Slot image, header padded to 0x200 | 4760 | 4885 |
| SUIT MTI profile | | suit-sha256-esp256-* (auth part) |

## Mapping

| MCUboot | SUIT |
|---|---|
| header `ih_magic`, `ih_hdr_size`, `ih_protect_tlv_size` | none: CBOR is self-delimiting |
| header `ih_img_size` | `image-size` parameter |
| header `ih_ver` (major.minor.revision+build) | `set-version` (update-management), build number dropped |
| (none) | `manifest-sequence-number` (mandatory; 0 here) |
| `SHA256`/`SHA384` TLV over header+image+protected TLVs | `image-digest` over the image only; the authentication wrapper's digest covers the manifest |
| `KEYHASH` TLV (unprotected) | COSE `kid` in the unprotected header |
| `ECDSA_SIG` TLV (DER, 70-72 bytes) | COSE_Sign1, ESP256, raw r||s (64 bytes) |
| bootloader config (overwrite-only) | `install` sequence with `directive-copy` |

## Notes

- In MCUboot the upgrade method is a bootloader build option and is not in the image; the TLVs here are identical to 02-ecdsa-p256. In SUIT the manifest author states it: an `install` sequence that checks the secondary slot, copies it, and checks the result.

## Slot image layout

MCUboot today (`mcuboot-signed.bin`):

| Offset | Size | Contents | Signed |
|---:|---:|---|---|
| 0x0000 | 32 | image_header: magic 0x96f3b83d, version 1.2.3+4, flags 0x0 | yes (in image hash) |
| 0x0020 | 480 | padding | yes (in image hash) |
| 0x0200 | 4096 | image body | yes (digest) |
| 0x1200 | 152 | unprotected TLV area | no |

Proposed: unsigned locator header plus SUIT envelope (`suit-image.bin`, see `../../design-embedded-suit.md`):

| Offset | Size | Contents | Signed |
|---:|---:|---|---|
| 0x0000 | 12 | suit_image_header: magic 0x96f3b83e, hdr_size 0x200, img_size 4096 | no (locator only) |
| 0x000c | 500 | padding | no |
| 0x0200 | 4096 | image body | yes (digest) |
| 0x1200 | 8 | suit_envelope_info: magic 0x54495553, len 269 | no (locator only) |
| 0x1208 | 269 | SUIT_Envelope | manifest signed; signature and kid not |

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

Unprotected TLV area: 152 bytes (info magic 0x6907, 4-byte info header)
  0x0010 SHA256             len  32  (+4 header)
      40c6e4179809b2e7c03cd6000c8dbc64a06e3423f1dca318239ab58169a12aea
  0x0001 KEYHASH            len  32  (+4 header)
      e30466f6b8470c1f29070b17f1e2d3e94d445e3f608087fdc711e4382bb538b6
  0x0022 ECDSA_SIG          len  72  (+4 header)
      3046022100de4721d3101a64df9e341b5dea5df80b0a5a58c56cb69f5b603909
      655717a12f022100823c037b33f5f06ffcfbb86f2114d11df47935a4f2cebebf
      cf5c272fa52343e6

Total metadata: 184 bytes (32 header + 0 protected + 152 unprotected)
```

## SUIT envelope (EDN)

```
107({
    / authentication-wrapper / 2: << [
        / digest / << [
            / algorithm-id / -16 / "sha256" /,
            / digest-bytes / h'bda5808127ebbc908bbea73f5d7a9ad892438369570d154d360886933d5b85af'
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
                1e8e1291d653446dce7297457609b5e8f0c2e710047588db3f0350383f108b61
                9e168c0df3cef1fd5cc712f70d6c5658e8ab35c2c7b95fdea647983606e454c5'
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
                / directive-set-component-index / 12, true / all components /,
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
            / directive-set-component-index / 12, 1,
            / condition-image-match / 3, 15,
            / directive-set-component-index / 12, 0,
            / directive-override-parameters / 20, {
                / source-component / 22: 1 / secondary slot /
            },
            / directive-copy / 22, 2,
            / condition-image-match / 3, 15
        ] >>
    } >>
})
```
