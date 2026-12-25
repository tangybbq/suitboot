# 22-direct-xip: Direct XIP, image linked for slot B

MCUboot command: `imgtool sign --header-size 0x200 --pad-header --align 4 --slot-size 0x20000 --version 1.2.3+4 --key root-ec-p256.pem --rom-fixed 0x20000 payload.bin mcuboot-signed.bin`

| | MCUboot | SUIT |
|---|---:|---:|
| Metadata size (bytes) | 184 | 245 |
| of which signed metadata | 32 (header + protected TLVs) | 88 (manifest bstr) |
| of which signature block | 112 | 111 (COSE_Sign1 bstr) |
| Slot image, header padded to 0x200 | 4760 | 4861 |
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
| header flag `ROM_FIXED` + `ih_load_addr` | `slot` parameter + `condition-component-slot` |

## Notes

- MCUboot's ROM_FIXED flag plus `ih_load_addr` says which flash address the image was linked for. SUIT has no address field; the manifest names a slot (`component-slot`) and the device maps slots to addresses. In direct-xip MCUboot chooses between slots by version; the SUIT A/B template (manifest-38 7.7) uses one manifest with `try-each` over both slots.

## Slot image layout

MCUboot today (`mcuboot-signed.bin`):

| Offset | Size | Contents | Signed |
|---:|---:|---|---|
| 0x0000 | 32 | image_header: magic 0x96f3b83d, version 1.2.3+4, flags 0x100 | yes (in image hash) |
| 0x0020 | 480 | padding | yes (in image hash) |
| 0x0200 | 4096 | image body | yes (digest) |
| 0x1200 | 152 | unprotected TLV area | no |

Proposed: unsigned locator header plus SUIT envelope (`suit-image.bin`, see `../../design-embedded-suit.md`):

| Offset | Size | Contents | Signed |
|---:|---:|---|---|
| 0x0000 | 12 | suit_image_header: magic 0x96f3b83e, hdr_size 0x200, img_size 4096 | no (locator only) |
| 0x000c | 500 | padding | no |
| 0x0200 | 4096 | image body | yes (digest) |
| 0x1200 | 8 | suit_envelope_info: magic 0x54495553, len 245 | no (locator only) |
| 0x1208 | 245 | SUIT_Envelope | manifest signed; signature and kid not |

## MCUboot header and TLVs

```
MCUboot image metadata

Image header: 32 bytes (padded to hdr_size 0x200)
  ih_load_addr        0x00020000
  ih_hdr_size         0x200
  ih_protect_tlv_size 0
  ih_img_size         4096
  ih_flags            0x00000100 ROM_FIXED
  ih_ver              1.2.3+4

Protected TLV area: absent

Unprotected TLV area: 152 bytes (info magic 0x6907, 4-byte info header)
  0x0010 SHA256             len  32  (+4 header)
      5acd3b10cb695d74920b5d78201307d707bd009304a2af5ce72684c1c58f5c51
  0x0001 KEYHASH            len  32  (+4 header)
      e30466f6b8470c1f29070b17f1e2d3e94d445e3f608087fdc711e4382bb538b6
  0x0022 ECDSA_SIG          len  72  (+4 header)
      3046022100d956b29c026c96331c3b2e292e577cd571bd069cc413462d8aea8f
      c608edd7dd022100963e2411ce3b016baa3b1b7439714ca66b440ba609b9a8f7
      bd9e497b9f79bbd9

Total metadata: 184 bytes (32 header + 0 protected + 152 unprotected)
```

## SUIT envelope (EDN)

```
107({
    / authentication-wrapper / 2: << [
        / digest / << [
            / algorithm-id / -16 / "sha256" /,
            / digest-bytes / h'3ea0b29c3aa18235246bc1f2abbbae242ef07288461160881f0c3fc6aa865ab7'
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
                06a8b41ca3e653beedcb9abc3c5c8a2288acedb849923ccc34c15753722f3e0d
                6df67599a0f2ff5a51de800dcf34c1dbf89754c8f0a1c354d11da936b2c1d958'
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
                        / algorithm-id / -16 / "sha256" /,
                        / digest-bytes / h'49c8c2f454ff22a1bb741060486e0573dbe533be429d95cadc38d8a666c59bed'
                    ] >>,
                    / slot / 5: 1 / slot B, linked for 0x20000 /,
                    / image-size / 14: 4096
                }
            ] >>
        } >>,
        / set-version / 6: << [1, 2, 3, 0] / 1.2.3 final; build +4 dropped / >>,
        / validate / 7: << [
            / condition-component-slot / 5, 5,
            / condition-image-match / 3, 15
        ] >>,
        / invoke / 9: << [
            / directive-invoke / 23, 2
        ] >>
    } >>
})
```
