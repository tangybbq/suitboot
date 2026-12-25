# 07-rsa-2048: RSA-2048 PSS

MCUboot command: `imgtool sign --header-size 0x200 --pad-header --align 4 --slot-size 0x20000 --version 1.2.3+4 --key root-rsa-2048.pem payload.bin mcuboot-signed.bin`

| | MCUboot | SUIT |
|---|---:|---:|
| Metadata size (bytes) | 368 | 437 |
| of which signed metadata | 32 (header + protected TLVs) | 84 (manifest bstr) |
| of which signature block | 296 | 306 (COSE_Sign1 bstr) |
| Slot image, header padded to 0x200 | 4944 | 5053 |
| SUIT MTI profile | | none (not in MTI) |

## Mapping

| MCUboot | SUIT |
|---|---|
| header `ih_magic`, `ih_hdr_size`, `ih_protect_tlv_size` | none: CBOR is self-delimiting |
| header `ih_img_size` | `image-size` parameter |
| header `ih_ver` (major.minor.revision+build) | `set-version` (update-management), build number dropped |
| (none) | `manifest-sequence-number` (mandatory; 0 here) |
| `SHA256`/`SHA384` TLV over header+image+protected TLVs | `image-digest` over the image only; the authentication wrapper's digest covers the manifest |
| `KEYHASH` TLV (unprotected) | COSE `kid` in the unprotected header |
| `RSA2048_PSS` TLV | COSE_Sign1, PS256 (-37) |

## Slot image layout

MCUboot today (`mcuboot-signed.bin`):

| Offset | Size | Contents | Signed |
|---:|---:|---|---|
| 0x0000 | 32 | image_header: magic 0x96f3b83d, version 1.2.3+4, flags 0x0 | yes (in image hash) |
| 0x0020 | 480 | padding | yes (in image hash) |
| 0x0200 | 4096 | image body | yes (digest) |
| 0x1200 | 336 | unprotected TLV area | no |

Proposed: unsigned locator header plus SUIT envelope (`suit-image.bin`, see `../../design-embedded-suit.md`):

| Offset | Size | Contents | Signed |
|---:|---:|---|---|
| 0x0000 | 12 | suit_image_header: magic 0x96f3b83e, hdr_size 0x200, img_size 4096 | no (locator only) |
| 0x000c | 500 | padding | no |
| 0x0200 | 4096 | image body | yes (digest) |
| 0x1200 | 8 | suit_envelope_info: magic 0x54495553, len 437 | no (locator only) |
| 0x1208 | 437 | SUIT_Envelope | manifest signed; signature and kid not |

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

Unprotected TLV area: 336 bytes (info magic 0x6907, 4-byte info header)
  0x0010 SHA256             len  32  (+4 header)
      40c6e4179809b2e7c03cd6000c8dbc64a06e3423f1dca318239ab58169a12aea
  0x0001 KEYHASH            len  32  (+4 header)
      fc5701dc6135e1323847bdc40f04d2e5bee5833b23c29f93593d00018cfa9994
  0x0020 RSA2048_PSS        len 256  (+4 header)
      be00f0ab073b81a350b2ecc961be2ebec7d63a9f0e00e7c15ca050aa3ab3ce21
      009c3e73ec9236f932498cf9f41c0336565f8aabcaa09bde8ffbf011a9d0abdd
      4f3a82a971465a3b904d6223686e0ad4839b4c474f73bba9c798777668e2217c
      066b196e9537d55693da82dafb24871e944870ba50bcae6898d9622e8d76ab20
      3d02b75894ce84323af4932aaf61f73ebfea142cb629098d6e080ed4f6e761b4
      016a494ea2be1ea577842a33fea6bf6e6573c0cff7592da6710151184b7386d8
      a8f21f63735ae70794e40f5d56678f8628848211e3ceb03f46779b31ddffaa78
      a59f7a0dd7bfb29ff4698da0a5ab34b80d24ccae83785187c16ed9e1bfc5501e

Total metadata: 368 bytes (32 header + 0 protected + 336 unprotected)
```

## SUIT envelope (EDN)

```
107({
    / authentication-wrapper / 2: << [
        / digest / << [
            / algorithm-id / -16 / "sha256" /,
            / digest-bytes / h'd20cdc5217d2d8b4660d8232628d5c979a484bd0483547d80ee56d94488c1924'
        ] >>,
        / signature / << 18([
            / protected / << {
                / alg / 1: -37 / "PS256" /
            } >>,
            / unprotected / {
                / kid / 4: h'fc5701dc6135e1323847bdc40f04d2e5bee5833b23c29f93593d00018cfa9994' / MCUboot KEYHASH value /
            },
            / payload / null,
            / signature / h'
                3674c05872c97afc341f18f4dd8399cff27303264681da706c6db65e345e5888
                b9aab91d5ce7ce4a699b0d6af7af788e84201fae20808f6232affe068767c8c4
                72e41d05fe2bed81d233c8bc1171c9b7e74f37cffe10b74e3a90a64cb61befc3
                0d879bb02567cf1d8542a130da3c08f22040d493105b6ee9555a17b0522072dd
                7998929b5725ca6a5134317192f671c9ccee85b01ed074818499fba8353be588
                e4331231e05d16a848f7d2e466cc8b89debc44ec0c6664251b0cdf0e974b3f62
                07c2c012a65f2dd7f032771ed8a03b9e65338043af48373e492891fe9e8acb3b
                4174fcb1de04e5bc8ce362d2e84b362a2ce8f27fdf7cd33882a67f2ff4c639c6'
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
