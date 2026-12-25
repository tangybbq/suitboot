# 13-enc-rsa2048: RSA-OAEP-2048 key transport (RSA-2048 signature)

MCUboot command: `imgtool sign --header-size 0x200 --pad-header --align 4 --slot-size 0x20000 --version 1.2.3+4 --key root-rsa-2048.pem --encrypt enc-rsa2048-pub.pem payload.bin mcuboot-signed.bin`

| | MCUboot | SUIT |
|---|---:|---:|
| Metadata size (bytes) | 628 | 762 |
| of which signed metadata | 32 (header + protected TLVs) | 409 (manifest bstr) |
| of which signature block | 296 | 306 (COSE_Sign1 bstr) |
| Slot image, header padded to 0x200 | 5204 | 5378 |
| SUIT MTI profile | | none (not in MTI) |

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
| `RSA2048_PSS` TLV | COSE_Sign1, PS256 |
| `ENC_RSA2048` TLV (unprotected) | `encryption-info` (signed), RSAES-OAEP w/ SHA-256 recipient |

## Notes

- RSAES-OAEP key transport is valid COSE (RFC 8230) but is not in any SUIT MTI profile.
- The encryption info is a manifest parameter, so it is covered by the signature. MCUboot keeps the matching `ENC_*` TLV in the unprotected area; tampering there is caught only because a wrong key decrypts to an image whose hash fails.
- Ciphertext is detached (`payload.enc`), as with MCUboot, where the encrypted body sits in the secondary slot. The CEK, IV and ephemeral key are derived from a fixed seed so the samples are reproducible; the MCUboot side uses fresh randomness.

## Slot image layout

MCUboot today (`mcuboot-signed.bin`):

| Offset | Size | Contents | Signed |
|---:|---:|---|---|
| 0x0000 | 32 | image_header: magic 0x96f3b83d, version 1.2.3+4, flags 0x4 | yes (in image hash) |
| 0x0020 | 480 | padding | yes (in image hash) |
| 0x0200 | 4096 | image body | yes (digest) |
| 0x1200 | 596 | unprotected TLV area | no |

Proposed: unsigned locator header plus SUIT envelope (`suit-image.bin`, see `../../design-embedded-suit.md`):

| Offset | Size | Contents | Signed |
|---:|---:|---|---|
| 0x0000 | 12 | suit_image_header: magic 0x96f3b83e, hdr_size 0x200, img_size 4096 | no (locator only) |
| 0x000c | 500 | padding | no |
| 0x0200 | 4096 | image body | yes (digest) |
| 0x1200 | 8 | suit_envelope_info: magic 0x54495553, len 762 | no (locator only) |
| 0x1208 | 762 | SUIT_Envelope | manifest signed; signature and kid not |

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

Unprotected TLV area: 596 bytes (info magic 0x6907, 4-byte info header)
  0x0010 SHA256             len  32  (+4 header)
      7b2361a32660d55eed997541041da62d271e1a802ee4b476ba09cee3eeabd4d7
  0x0001 KEYHASH            len  32  (+4 header)
      fc5701dc6135e1323847bdc40f04d2e5bee5833b23c29f93593d00018cfa9994
  0x0020 RSA2048_PSS        len 256  (+4 header)
      a52a943b0dff242e870c2b3e1528f81c731813fe97369c21723cc0fd7a401523
      1b3290786935f3a0d92f60eb0b82ec0205224d58e41219db5e218b763814a30f
      55acb7c3d09239f5443ef0299d340ec0e156f0c82fdbefbc5478ac843b3a4b88
      b815d894e0c52c2aa597fcf142d76206baa1359fafd52277c59672f10daea630
      a76057ce2998e018e28dce7e3919fe771bd27b101a9c5c5c85bb6415f488ec2d
      50bf61a10a3f763359002fc7299dae941482c3a16cc983c1db750be19f6607dd
      8461a281b8729e30dfa5b57d7b178c03ba9118d2873f87b6516701cee7bcb189
      d6ecfe709fd1c560c52475c68ac9e37c26dba0babe87c2400d884746147b30bd
  0x0030 ENC_RSA2048        len 256  (+4 header)
      488359c639b58b9e5d77342b04e55b6350ea0ef239a9a52dd0fa31d319b77582
      e251aeea83ae0618df1c7b836c1a9dd5aa6b795fa95c84b4c9645ef70174bb3a
      bdb4c659071f995c02120acc73400bd8a6d27be47695ccbc82a209b70708261b
      6da8eacd05fa72b6d79b7898acb320ad179da9b3961a0c9a3939680c2c42fe3e
      3608a7b99ba485693f3d565d428ff2cf5b12bbe527ff623f8bfb242e1444792b
      ab5bf38cc118a17fc2d1060ce4de3ae959c2e293168a6dff8ea3015f3e878c01
      36c51c4315174bd450116ad14e0b5fc11ce4ad189ba15d508d8d0bda8823d75c
      b629c27b06919de5bf52f81211e7ce878c9f832e4ffe7535c022ddb43a8d5d09

Total metadata: 628 bytes (32 header + 0 protected + 596 unprotected)
```

## SUIT envelope (EDN)

```
107({
    / authentication-wrapper / 2: << [
        / digest / << [
            / algorithm-id / -16 / "sha256" /,
            / digest-bytes / h'a71427bb217b8032ad780571647ef038edf0dc268e8f18c1167cdc0f63be6f19'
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
                a7d34315f47ec9284add8c343d041252c84ba34ae72f2f6d6aacc5944fdffa63
                767480a33237431c338d0b6b4b8f58ea7d87c41eebcfc5013951f005fce63bf8
                bb2d9dd0dd316d4bd149da0de6dbf3a14ccbc14eb03e2dbc0b6c8f63863b3455
                651b6300a524afdd0853d640c7006bdb9ae8d542b9547c6e535f47ec46293340
                9251627be2beea9560e923358ae4d107098aae78a0ee9867c944b404350f6a1b
                3588bc63225821b78d684aee3a72cb87f8b7b774acc76a3cadccd8ae379b1ab5
                1310950f11cb41bec1902c5523badfd84904741034e5877e4221d23e44165737
                9d8985e7b9bfb48128d69d87fadf0283260f9b8b2a34e4e3614012405fa90cea'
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
                            / protected / h'',
                            / unprotected / {
                                / alg / 1: -41 / "RSAES-OAEP w/ SHA-256" /
                            },
                            / encrypted CEK / h'
                                7fb88b52d951baccc5f95dee4ed86f082aa0ffee4a43c9ec2864bb9f4abe7bf1
                                96a110b5270aad5858c766e6a56bb00022e72c680208527961c8d7cec663921c
                                d6f51eb3f6fc6ca400833cabb444760dcfebca8e98e86a892ae5ff25fe5fddc6
                                db05b4ec973e0153f851bc6fd1a02ec2788a7a44e2feb04eae04d6fb251ca347
                                ce5dcc0896b838b66ff2e24c3bdcd2106df21a4eb9eed9be00e74511ae40bb68
                                f4ce560cb002b84a56131b4592e67785bc79d1a7ebf64cb31c587187e6cfd83d
                                cad70af327a411d8a9dd714cd775058a9821b8ba63f00e1018d0c289e77e3bc9
                                fd35346b98eeec43afc59d2c5972f34b676d2193078870aeaf8b1eebb1c55206'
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
