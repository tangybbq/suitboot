# MCUboot features

This lists what MCUboot can do, to make sure that the design leaves room
for it. It is a list of features to consider, not a promise to have them,
and it does not follow how MCUboot does any of them.

"Now" is part of the first step in [design.md](design.md). "Later" is
expected to fit without changing what is built now. "Affects the design"
needs thought before the part it affects is settled.

## Affects the design

| Feature | What it affects |
|---|---|
| Rollback protection | What the executor checks, and when an upgrade counts as confirmed. It needs trusted storage from the platform. See [security.md](security.md#downgrades). |
| Encrypted images in the upgrade slot | The hash table. A page is encrypted in one slot and not in the other, so one hash cannot be compared with both. The application may not have the key, so it can only hash what it can see. The old image has to be encrypted again as it moves. |
| Several images, with dependencies | Each pair of slots has its own table and marks. If they depend on each other, the decision to install, confirm or revert has to cover all of them, and survive a power loss between them. A counter is needed for each. |
| Permanent upgrades, with no test boot | The marks. A request would have to say that it is already confirmed. |
| Installing to an empty primary slot | The check before a swap. There is no old image to authenticate, or to go back to. |
| Compressed images | The swap, which needs both images to have the same form in either slot. It probably only suits overwriting. |
| Fault injection hardening | The style of all the code that decides whether to start an image, in both languages. |
| Feeding a watchdog | Anything that takes long. The flash operations may be enough of a place to do it. |

## Later

| Feature | Notes |
|---|---|
| Overwrite only | The copy command, and no revert. |
| Direct-XIP, and RAM load, with or without revert | They choose a slot instead of swapping. The marks for a revert would differ. |
| Single slot, and firmware loader | Only the validate and invoke sequences. |
| Vendor and class identifiers | Conditions that SUIT already has. |
| Load address check | For an image that is linked for a different slot. Refused for now if the flag is set. |
| Keys in hardware, by hash or by key ID | What a key is, in the interface to the front end. PSA key IDs fit once C uses PSA. |
| Measured boot, and sharing data with the application | The caller could do this from what `boot` returns. That would have to include the digest, version and counter. |
| Ed25519 and RSA signatures | More algorithms like the others. Signing the whole image instead of a digest is different, as it has to be in memory. |
| Serial recovery and USB DFU | Outside the core. It needs the operations that the application has. |
| Hooks, logging, status reports | Outside the core as far as possible. |

## Now, or not needed

| Feature | Notes |
|---|---|
| Test, confirm and revert | Done. |
| Memory that needs no erase, and logical sector sizes | Done. |
| ECDSA P-256, P-384 and LMS | See [commands.md](commands.md#signatures). |
| Validating the primary slot on every boot | Always, and not an option. |
| Swap using scratch, and swap using move | Not needed. Swap-offset is the only algorithm. |
| Saving encryption keys in the trailer | Not needed. An image can be read, with its metadata, while it is split between the slots. |
| Allow list for unprotected TLVs | Not needed, as only the digest, the key hash and the signature are read from them. |
