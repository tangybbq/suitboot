# 19-custom-tlv: Vendor (custom) TLV

MCUboot command: `imgtool sign --header-size 0x200 --pad-header --align 4 --slot-size 0x20000 --version 1.2.3+4 --key root-ec-p256.pem --custom-tlv 0xa0 0x0123456789abcdef payload.bin mcuboot-signed.bin`

| | MCUboot | SUIT |
|---|---:|---:|
| Metadata size (bytes) | 199 | 251 |
| of which signed metadata | 48 (header + protected TLVs) | 94 (manifest bstr) |
| of which signature block | 111 | 111 (COSE_Sign1 bstr) |
| Slot image, header padded to 0x200 | 4775 | 4867 |
| SUIT MTI profile | | suit-sha256-esp256-* (auth part) |

## Mapping

| MCUboot | SUIT |
|---|---|
| header `ih_magic`, `ih_hdr_size`, `ih_protect_tlv_size` | none: CBOR is self-delimiting |
| header `ih_img_size` | `image-size` parameter |
| header `ih_ver` (major.minor.revision+build) | `set-version` (update-management), build number dropped |
| (none) | `manifest-sequence-number` (mandatory; 0 here) |
| vendor TLV 0x00a0 (protected) | `suit-parameter-custom` (negative parameter key) in the shared sequence |
| `SHA256`/`SHA384` TLV over header+image+protected TLVs | `image-digest` over the image only; the authentication wrapper's digest covers the manifest |
| `KEYHASH` TLV (unprotected) | COSE `kid` in the unprotected header |
| `ECDSA_SIG` TLV | COSE_Sign1 |

## Notes

- Vendor TLVs (types xxA0-xxFF) are protected and opaque per-image data. The SUIT equivalent is `suit-parameter-custom`: any negative parameter key, with an int, bool, tstr or bstr value, set on the component in the signed shared sequence. The base CDDL accepts it as is.
- A vendor *manifest member* with a negative key would not validate against the base CDDL: SUIT_Manifest only accepts extensions declared through `$$SUIT_Manifest_Extensions`, so an application would have to publish its own CDDL extension.

## Slot image layout

MCUboot today (`mcuboot-signed.bin`):

| Offset | Size | Contents | Signed |
|---:|---:|---|---|
| 0x0000 | 32 | image_header: magic 0x96f3b83d, version 1.2.3+4, flags 0x0 | yes (in image hash) |
| 0x0020 | 480 | padding | yes (in image hash) |
| 0x0200 | 4096 | image body | yes (digest) |
| 0x1200 | 16 | protected TLV area | yes (in image hash) |
| 0x1210 | 151 | unprotected TLV area | no |

Proposed: unsigned locator header plus SUIT envelope (`suit-image.bin`, see `../../design-embedded-suit.md`):

| Offset | Size | Contents | Signed |
|---:|---:|---|---|
| 0x0000 | 12 | suit_image_header: magic 0x96f3b83e, hdr_size 0x200, img_size 4096 | no (locator only) |
| 0x000c | 500 | padding | no |
| 0x0200 | 4096 | image body | yes (digest) |
| 0x1200 | 8 | suit_envelope_info: magic 0x54495553, len 251 | no (locator only) |
| 0x1208 | 251 | SUIT_Envelope | manifest signed; signature and kid not |

## MCUboot header and TLVs

```
MCUboot image metadata

Image header: 32 bytes (padded to hdr_size 0x200)
  ih_load_addr        0x00000000
  ih_hdr_size         0x200
  ih_protect_tlv_size 16
  ih_img_size         4096
  ih_flags            0x00000000
  ih_ver              1.2.3+4

Protected TLV area: 16 bytes (info magic 0x6908, 4-byte info header)
  0x00a0 VENDOR             len   8  (+4 header)
      0123456789abcdef

Unprotected TLV area: 151 bytes (info magic 0x6907, 4-byte info header)
  0x0010 SHA256             len  32  (+4 header)
      a33feb574926895d1192e4eab77bd922677863ccda5d5a96f598395dcaa1ad8e
  0x0001 KEYHASH            len  32  (+4 header)
      e30466f6b8470c1f29070b17f1e2d3e94d445e3f608087fdc711e4382bb538b6
  0x0022 ECDSA_SIG          len  71  (+4 header)
      3045022100a87a8519af2237e3869d05c0f24cba82cffe6ed363386339698282
      9e9bb52d960220341a95fefa7e3702dc1f2d24182a6566628918a8c7d2b1e0df
      210849d003d0b3

Total metadata: 199 bytes (32 header + 16 protected + 151 unprotected)
```

## SUIT envelope (EDN)

```
107({
    / authentication-wrapper / 2: << [
        / digest / << [
            / algorithm-id / -16 / "sha256" /,
            / digest-bytes / h'a61243a10db27f5977ac254814c4780b2ea0e4aa3c156aa5d2991e308660bb36'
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
                405e2785f79c902b6a8e87b532b5780d189b40a527d03c0fb80e43c4696e49ab
                406e86781a58925780627c50653cb5b7a6036329f74a90ac9823dc5b8536fa8a'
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
                    / image-size / 14: 4096,
                    / custom parameter (MCUboot TLV 0x00a0) / -1: h'0123456789abcdef'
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
