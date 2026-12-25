/* SPDX-License-Identifier: Apache-2.0 */

/*
 * How much of each slot the trailer takes.
 *
 * This is the only thing that is public about the trailer.  The values are
 * placeholders until its encoding is chosen, and nothing may rely on them.
 */

#ifndef SUITBOOT_TRAILER_H
#define SUITBOOT_TRAILER_H

#include <stdbool.h>
#include <stdint.h>

#include "suitboot/layout.h"

/*
 * The space that the trailer takes at the end of one slot.  This is part of
 * `struct sb_trailers`, and is initialized along with it.
 */
struct sb_trailer {
	uint32_t pages;
	uint32_t image_end;
	bool shared;
};

/*
 * The number of pages that hold any part of the trailer.  They are the last
 * ones in the slot.
 */
uint32_t sb_trailer_pages(const struct sb_trailer *trailer);

/*
 * Whether the earliest of the pages can also hold image data.  If so, this
 * sets `end` to where that data has to end, as an offset in the page.
 */
bool sb_trailer_image_end(const struct sb_trailer *trailer, uint32_t *end);

/* The trailers of both slots. */
struct sb_trailers {
	struct sb_trailer primary;
	struct sb_trailer upgrade;
};

/* Find the space that the trailers take in `layout`. */
void sb_trailers_init(struct sb_trailers *trailers,
		      const struct sb_layout *layout);
void sb_trailers_deinit(struct sb_trailers *trailers);

/* The trailer in the primary slot. */
const struct sb_trailer *sb_trailers_primary(const struct sb_trailers *trailers);

/* The trailer in the upgrade slot. */
const struct sb_trailer *sb_trailers_upgrade(const struct sb_trailers *trailers);

#endif
