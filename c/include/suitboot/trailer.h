/* SPDX-License-Identifier: Apache-2.0 */

/*
 * How much of each slot the trailer takes.
 *
 * This is the only thing that is public about the trailer.  Its contents are
 * described in docs/swap.md.  The rest of the library also gets the place of
 * the hash table and the marks from here, through c/src/trailer.h.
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
 * The number of pages that the trailer takes, which are the last ones in the
 * slot.  This is zero if the slot has no trailer.
 */
uint32_t sb_trailer_pages(const struct sb_trailer *trailer);

/*
 * Whether the earliest of the pages can also hold image data.  If so, this
 * sets `end` to where that data has to end, as an offset in the page.
 *
 * That page is for the last page of the old image, and a new one that is
 * written to the slot is never in it.  But if the new image takes every page
 * before it, its own last page has to end at the same offset.  What comes after
 * that does not matter.
 */
bool sb_trailer_image_end(const struct sb_trailer *trailer, uint32_t *end);

/*
 * The space in the upgrade slot that is set aside for the hash table.  This is
 * part of `struct sb_trailers`, and is only used within the library.
 */
struct sb_table_space {
	uint32_t offset;
	uint32_t size;
	bool own_pages;
};

/* The trailers of both slots. */
struct sb_trailers {
	struct sb_trailer primary;
	struct sb_trailer upgrade;
	uint32_t largest_count;
	struct sb_table_space table;
};

/*
 * Find the space that the trailers take in `layout`.  They have room for the
 * largest image that can be swapped, and this fails with
 * SB_ERROR_SLOT_TOO_SMALL if there is none.
 */
enum sb_error sb_trailers_init(struct sb_trailers *trailers,
			       const struct sb_layout *layout);
void sb_trailers_deinit(struct sb_trailers *trailers);

/* The trailer in the primary slot, which is always empty. */
const struct sb_trailer *sb_trailers_primary(const struct sb_trailers *trailers);

/* The trailer in the upgrade slot. */
const struct sb_trailer *sb_trailers_upgrade(const struct sb_trailers *trailers);

#endif
