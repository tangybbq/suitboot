/* SPDX-License-Identifier: Apache-2.0 */

/*
 * The keys for the image format for SUIT: a header, the body, and then an
 * envelope with a manifest.
 *
 * This is for c/src/front_end/suit.c, which also needs the files in
 * c/src/front_end/suit, c/src/signature.c, and SUITBOOT_SIG_ECDSA_P256 from
 * suitboot/signature.h, which is the only algorithm that it has so far.
 */

#ifndef SUITBOOT_FRONT_END_SUIT_H
#define SUITBOOT_FRONT_END_SUIT_H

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
 * A public key that images can be signed with, and where those images have
 * their body.  It is for one algorithm.  It refers to nothing, so it may be
 * copied.
 */
struct sb_trust_anchor {
	struct sb_public_key key;
	/* What an image has to say which key it was signed with. */
	struct sb_digest key_id;
	/*
	 * The size of the header with its padding, for every image with this
	 * key.
	 */
	uint32_t header_size;
};

/*
 * Use the key in this SPKI structure, which is in DER and also says which
 * algorithm it is for.
 *
 * `header_size` is where in the slot the body of every image with this key is,
 * and what those images are linked for.  It is normally the same for all keys.
 * An image that has its body anywhere else is refused, as where that is is not
 * signed.  Someone without the key could have moved it, and it could then run
 * what they put in front of it.
 *
 * This sets `valid` to false if that is not an algorithm that is built in, if
 * the key is not valid, or if there is no room for the header.  For ECDSA with
 * P-256, only an uncompressed point is accepted, so the structure always has 91
 * bytes.
 *
 * It uses PSA, which has to be initialized (see suitboot/hash.h), and fails
 * with SB_ERROR_CRYPTO if that does.  Unless this succeeds and `valid` is
 * true, the anchor is one that accepts no image.  If so, it has to be paired
 * with sb_trust_anchor_deinit().
 */
enum sb_error sb_trust_anchor_from_spki(struct sb_trust_anchor *anchor,
					const uint8_t *der, size_t len,
					uint32_t header_size, bool *valid);
void sb_trust_anchor_deinit(struct sb_trust_anchor *anchor);

#endif
