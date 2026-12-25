# 23-ram-load: RAM load

MCUboot command: `imgtool sign --header-size 0x200 --pad-header --align 4 --slot-size 0x20000 --version 1.2.3+4 --key root-ec-p256.pem --load-addr 0x20000000 payload.bin mcuboot-signed.bin`

| | MCUboot | SUIT |
|---|---:|---:|
| Metadata size (bytes) | 182 | 270 |
| of which signed metadata | 32 (header + protected TLVs) | 113 (manifest bstr) |
| of which signature block | 110 | 111 (COSE_Sign1 bstr) |
| Slot image, header padded to 0x200 | 4758 | 4886 |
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
| header flag `RAM_LOAD` + `ih_load_addr` | `load` sequence copying into a RAM component |

## Notes

- MCUboot's RAM_LOAD flag plus `ih_load_addr` becomes a `load` command sequence that copies the flash component into a RAM component (manifest-38 Example 4). SUIT has no load-address parameter; here the address is put in the RAM component's identifier, which the manifest signs.

## Slot image layout

MCUboot today (`mcuboot-signed.bin`):

| Offset | Size | Contents | Signed |
|---:|---:|---|---|
| 0x0000 | 32 | image_header: magic 0x96f3b83d, version 1.2.3+4, flags 0x20 | yes (in image hash) |
| 0x0020 | 480 | padding | yes (in image hash) |
| 0x0200 | 4096 | image body | yes (digest) |
| 0x1200 | 150 | unprotected TLV area | no |

Proposed: unsigned locator header plus SUIT envelope (`suit-image.bin`, see `../../design-embedded-suit.md`):

| Offset | Size | Contents | Signed |
|---:|---:|---|---|
| 0x0000 | 12 | suit_image_header: magic 0x96f3b83e, hdr_size 0x200, img_size 4096 | no (locator only) |
| 0x000c | 500 | padding | no |
| 0x0200 | 4096 | image body | yes (digest) |
| 0x1200 | 8 | suit_envelope_info: magic 0x54495553, len 270 | no (locator only) |
| 0x1208 | 270 | SUIT_Envelope | manifest signed; signature and kid not |

## MCUboot header and TLVs

```
MCUboot image metadata

Image header: 32 bytes (padded to hdr_size 0x200)
  ih_load_addr        0x20000000
  ih_hdr_size         0x200
  ih_protect_tlv_size 0
  ih_img_size         4096
  ih_flags            0x00000020 RAM_LOAD
  ih_ver              1.2.3+4

Protected TLV area: absent

Unprotected TLV area: 150 bytes (info magic 0x6907, 4-byte info header)
  0x0010 SHA256             len  32  (+4 header)
      55b84b1526c9d26dabd0cb6ff23784325d9dbce80914a83b08bc565f80bd3621
  0x0001 KEYHASH            len  32  (+4 header)
      e30466f6b8470c1f29070b17f1e2d3e94d445e3f608087fdc711e4382bb538b6
  0x0022 ECDSA_SIG          len  70  (+4 header)
      3044022046980028195626a9cc8e479209a35bd0d977b65aa61c0c150d581190
      5468419702207fead71df85abaabc496ae6d481f259a9ada56a4821e6a275b33
      e1d4daef05e8

Total metadata: 182 bytes (32 header + 0 protected + 150 unprotected)
```

## SUIT envelope (EDN)

```
107({
    / authentication-wrapper / 2: << [
        / digest / << [
            / algorithm-id / -16 / "sha256" /,
            / digest-bytes / h'd4b394861faf9b25e59649ab0c1edcecfae66653d5a81743f50223518fda27c7'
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
                9a84707a5409778a32e33220051dbb979b806424f30848eade72641c39f1cae7
                bbebca18df90bc09dad10293fe92bfc31455ea071266866312122f858b600739'
        ]) >>
    ] >>,
    / manifest / 3: << {
        / manifest-version / 1: 1,
        / manifest-sequence-number / 2: 0,
        / common / 3: << {
            / components / 2: [
                [h'00', h'00'] / image 0, primary slot /,
                [h'00', h'02', h'20000000'] / image 0, RAM load region at 0x20000000 /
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
        / load / 8: << [
            / directive-set-component-index / 12, 1,
            / directive-override-parameters / 20, {
                / source-component / 22: 0 / flash slot /
            },
            / directive-copy / 22, 2,
            / condition-image-match / 3, 15
        ] >>,
        / invoke / 9: << [
            / directive-set-component-index / 12, 1,
            / directive-invoke / 23, 2
        ] >>
    } >>
})
```
