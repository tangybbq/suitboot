# 16-dependency: Dependency on image 1 >= 1.2.0

MCUboot command: `imgtool sign --header-size 0x200 --pad-header --align 4 --slot-size 0x20000 --version 1.2.3+4 --key root-ec-p256.pem --dependencies (1, 1.2.0+0) payload.bin mcuboot-signed.bin`

| | MCUboot | SUIT |
|---|---:|---:|
| Metadata size (bytes) | 203 | 269 |
| of which signed metadata | 52 (header + protected TLVs) | 112 (manifest bstr) |
| of which signature block | 111 | 111 (COSE_Sign1 bstr) |
| Slot image, header padded to 0x200 | 4779 | 4885 |
| SUIT MTI profile | | suit-sha256-esp256-* (auth part) |

## Mapping

| MCUboot | SUIT |
|---|---|
| header `ih_magic`, `ih_hdr_size`, `ih_protect_tlv_size` | none: CBOR is self-delimiting |
| header `ih_img_size` | `image-size` parameter |
| header `ih_ver` (major.minor.revision+build) | `set-version` (update-management), build number dropped |
| (none) | `manifest-sequence-number` (mandatory; 0 here) |
| `DEPENDENCY` TLV (protected): image id + min version | second component + `version` parameter + `condition-version` (update-management) |
| `SHA256`/`SHA384` TLV over header+image+protected TLVs | `image-digest` over the image only; the authentication wrapper's digest covers the manifest |
| `KEYHASH` TLV (unprotected) | COSE `kid` in the unprotected header |
| `ECDSA_SIG` TLV | COSE_Sign1 |

## Notes

- MCUboot's DEPENDENCY TLV is a minimum version of another image slot. The SUIT equivalent is a version condition (update-management `version` parameter plus `condition-version`) on a second component, not a trust-domains dependency, which would reference another *manifest* by digest.
- SUIT version comparison has no build number (update-management 4.4.1 forbids build metadata), while MCUboot can include it (MCUBOOT_VERSION_CMP_USE_BUILD_NUMBER).

## Slot image layout

MCUboot today (`mcuboot-signed.bin`):

| Offset | Size | Contents | Signed |
|---:|---:|---|---|
| 0x0000 | 32 | image_header: magic 0x96f3b83d, version 1.2.3+4, flags 0x0 | yes (in image hash) |
| 0x0020 | 480 | padding | yes (in image hash) |
| 0x0200 | 4096 | image body | yes (digest) |
| 0x1200 | 20 | protected TLV area | yes (in image hash) |
| 0x1214 | 151 | unprotected TLV area | no |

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
  ih_protect_tlv_size 20
  ih_img_size         4096
  ih_flags            0x00000000
  ih_ver              1.2.3+4

Protected TLV area: 20 bytes (info magic 0x6908, 4-byte info header)
  0x0040 DEPENDENCY         len  12  (+4 header)
      010000000102000000000000

Unprotected TLV area: 151 bytes (info magic 0x6907, 4-byte info header)
  0x0010 SHA256             len  32  (+4 header)
      763b056e8250adb57dc7356025f281e8fd9f2ac22f7388f5dd93f710eaecce11
  0x0001 KEYHASH            len  32  (+4 header)
      e30466f6b8470c1f29070b17f1e2d3e94d445e3f608087fdc711e4382bb538b6
  0x0022 ECDSA_SIG          len  71  (+4 header)
      3045022100e9f5e5977c0698c312c269fa9a4e7bb24a69237bd31d752a1da942
      3f8f4499d8022008073d2c224fadab419a8f1cb962a7e697f40997076fcb7e73
      b97cf37e451de9

Total metadata: 203 bytes (32 header + 20 protected + 151 unprotected)
```

## SUIT envelope (EDN)

```
107({
    / authentication-wrapper / 2: << [
        / digest / << [
            / algorithm-id / -16 / "sha256" /,
            / digest-bytes / h'7e0022d51d2a0f74a011e08dd4c0943ba0864a3d90e2db85d4abda9251535d2d'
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
                e8f133f429c4f2e59ce5ade589c98f02d4ea94fd414f81695868990e70d9d207
                3cd0dee3bd839fd5c6167a06082fa01f864ee25b8ba7c97071e7a2d4b2d96169'
        ]) >>
    ] >>,
    / manifest / 3: << {
        / manifest-version / 1: 1,
        / manifest-sequence-number / 2: 0,
        / common / 3: << {
            / components / 2: [
                [h'00', h'00'] / image 0, primary slot /,
                [h'01', h'00'] / image 1, primary slot /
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
            / directive-set-component-index / 12, 1,
            / directive-override-parameters / 20, {
                / version / 28: << [
                    2 / greater-equal /,
                    [1, 2, 0, 0] / >= 1.2.0, build +0 dropped /
                ] >>
            },
            / condition-version / 28, 15,
            / directive-set-component-index / 12, 0,
            / condition-image-match / 3, 15
        ] >>,
        / invoke / 9: << [
            / directive-set-component-index / 12, 0,
            / directive-invoke / 23, 2
        ] >>
    } >>
})
```
