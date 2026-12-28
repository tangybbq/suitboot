/* SPDX-License-Identifier: Apache-2.0 */

/*
 * Only for tests: images without metadata, and a list of those to accept.
 *
 * Most tests have images of a few tiny pages, with no room for a header or a
 * signature.  The trust anchors here are the digests of whole images, so
 * nothing has to be in the images themselves.
 *
 * This is for c/src/front_end/accept_list.c.
 */

#ifndef SUITBOOT_FRONT_END_ACCEPT_LIST_H
#define SUITBOOT_FRONT_END_ACCEPT_LIST_H

#ifdef SUITBOOT_FRONT_END_SELECTED
#error "more than one image format is selected, from suitboot/front_end"
#endif
#define SUITBOOT_FRONT_END_SELECTED

#include <stdint.h>

#include "suitboot/digest.h"
#include "suitboot/error.h"

/*
 * A list like this is no way to trust an image, so it must not get into a
 * bootloader.  Nothing that runs under one of these is a bootloader.
 *
 * __STDC_HOSTED__ cannot tell, as this library is always built with
 * -ffreestanding.  These are defined by the compiler for the target, whatever
 * its options are, and a compiler for bare metal has none of them.
 */
#if !defined(__unix__) && !defined(__APPLE__) && !defined(_WIN32)
#error "the accept list is only for tests, and must not be used in a bootloader"
#endif

/*
 * An image to accept.  This is a plain value, which refers to nothing.  It may
 * be copied, and needs no deinit.
 */
struct sb_trust_anchor {
	struct sb_digest digest;
	uint32_t size;
	uint32_t start;
	uint64_t counter;
	/* What reading the counter gives. */
	enum sb_error counter_error;
};

/*
 * Accept the image that has this digest and size.  It says that it starts at
 * `start`, and its security counter is 0.
 */
void sb_trust_anchor_init(struct sb_trust_anchor *anchor,
			  const struct sb_digest *digest, uint32_t size,
			  uint32_t start);

/* The same image, with this security counter. */
struct sb_trust_anchor
sb_trust_anchor_with_counter(const struct sb_trust_anchor *anchor,
			     uint64_t counter);

/*
 * The same image, but reading its security counter fails like this, though the
 * image matches.
 */
struct sb_trust_anchor
sb_trust_anchor_with_failing_counter(const struct sb_trust_anchor *anchor,
				     enum sb_error error);

#endif
