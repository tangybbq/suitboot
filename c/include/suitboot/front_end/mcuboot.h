/* SPDX-License-Identifier: Apache-2.0 */

/*
 * The keys for the image format of MCUboot: a header, the body, and then TLVs.
 *
 * This is for c/src/front_end/mcuboot.c, which also needs c/src/signature.c and
 * at least one of the algorithms in suitboot/signature.h.
 */

#ifndef SUITBOOT_FRONT_END_MCUBOOT_H
#define SUITBOOT_FRONT_END_MCUBOOT_H

#ifdef SUITBOOT_FRONT_END_SELECTED
#error "more than one image format is selected, from suitboot/front_end"
#endif
#define SUITBOOT_FRONT_END_SELECTED

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "suitboot/digest.h"
#include "suitboot/error.h"
#include "suitboot/signature.h"

/*
 * A public key that images can be signed with.  It is for one algorithm.  It
 * refers to nothing, so it may be copied.
 */
struct sb_trust_anchor {
	struct sb_public_key key;
	/* What an image has to say which key it was signed with. */
	struct sb_digest hash;
};

/*
 * Use the key in this SPKI structure, which is in DER and also says which
 * algorithm it is for.
 *
 * This sets `valid` to false if that is not an algorithm that is built in, or
 * if the key is not valid.  For ECDSA with P-256, only an uncompressed point
 * is accepted, so the structure always has 91 bytes.
 *
 * It uses PSA, which has to be initialized (see suitboot/hash.h), and fails
 * with SB_ERROR_CRYPTO if that does.  Unless this succeeds and `valid` is
 * true, the anchor is one that accepts no image.  If so, it has to be paired
 * with sb_trust_anchor_deinit().
 */
enum sb_error sb_trust_anchor_from_spki(struct sb_trust_anchor *anchor,
					const uint8_t *der, size_t len,
					bool *valid);
void sb_trust_anchor_deinit(struct sb_trust_anchor *anchor);

#endif
