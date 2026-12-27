/* SPDX-License-Identifier: Apache-2.0 */

/* What the rest of the library needs from a table. */

#ifndef SB_SRC_TABLE_H
#define SB_SRC_TABLE_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "pages.h"
#include "suitboot/buffer.h"
#include "suitboot/error.h"
#include "suitboot/flash.h"
#include "suitboot/hash.h"
#include "suitboot/layout.h"
#include "suitboot/table.h"
#include "suitboot/trailer.h"

/* The pages that the table describes. */
const struct sb_pages *sb_table_pages(const struct sb_table *table);

/*
 * Read the hash of a page of the old or the new image, which must be less
 * than the number of pages in the table.  If this fails, the contents of
 * `hash` are unspecified.
 *
 * These fail with SB_ERROR_INVALID_TABLE if it cannot be read.  The table may
 * be partly erased: "finished" may have been interrupted, and go bad once
 * cleaning up has started to erase the table.  If the table still reads as
 * valid, a revert is then done again from it.
 */
enum sb_error sb_table_old_hash(const struct sb_table *table,
				const struct sb_flash *devices, uint32_t page,
				uint8_t hash[SB_PAGE_HASH_SIZE]);
enum sb_error sb_table_new_hash(const struct sb_table *table,
				const struct sb_flash *devices, uint32_t page,
				uint8_t hash[SB_PAGE_HASH_SIZE]);

/*
 * Where the table is for images of a given size.  This is a plain value, which
 * refers to nothing.  It may be copied, and needs no deinit.
 */
struct sb_table_place {
	size_t device;
	/* The start of the table in that device. */
	uint32_t offset;
	/* The size of the table, in whole write units. */
	uint32_t size;
	/* The size of the space that is set aside for it. */
	uint32_t space;
	bool own_pages;
	/* The number of pages in the larger image. */
	uint32_t count;
};

/*
 * `count` must be from 1 to the number of pages that the largest image has.
 */
void sb_table_place_init(struct sb_table_place *place,
			 const struct sb_layout *layout,
			 const struct sb_trailers *trailers, uint32_t count);

/* Where it starts in the device of the upgrade slot. */
uint32_t sb_table_place_offset(const struct sb_table_place *place);

/* Where it ends in the device, in whole write units. */
uint32_t sb_table_place_end(const struct sb_table_place *place);

/* Whether it has pages of its own, which can be erased. */
bool sb_table_place_has_own_pages(const struct sb_table_place *place);

/* The end of the space that is set aside for it. */
uint32_t sb_table_place_space_end(const struct sb_table_place *place);

/* Erase it, if it has pages of its own. */
enum sb_error sb_table_place_erase(const struct sb_table_place *place,
				   struct sb_flash *devices);

/*
 * Work out the piece of the table for the place `at` in the device, and put it
 * at the start of the buffer.  It has `len` bytes, unless the table ends first,
 * and this sets `filled` to how many.  `len` must be a multiple of the write
 * size, and no more than sb_buffer_len().  The rest of the buffer is used to
 * read pages.  `hash` is from sb_table_hash_all().
 */
enum sb_error sb_table_place_fill(const struct sb_table_place *place,
				  const struct sb_flash *devices,
				  const struct sb_pages *pages,
				  const uint8_t hash[SB_PAGE_HASH_SIZE],
				  uint32_t at, size_t len,
				  enum sb_reading reading,
				  const struct sb_buffer *buffer,
				  size_t *filled);

/*
 * Check the pieces of the table before `until`, which are known to be stable.
 * They have `piece` bytes each.  This fails with SB_ERROR_PAGE_MISMATCH if one
 * is not what sb_table_place_fill() gives.  `until` has to be where a piece
 * starts, or the end.
 */
enum sb_error sb_table_place_check_until(
	const struct sb_table_place *place, const struct sb_flash *devices,
	const struct sb_pages *pages, const uint8_t hash[SB_PAGE_HASH_SIZE],
	uint32_t until, size_t piece, enum sb_reading reading,
	const struct sb_buffer *buffer);

/*
 * Find the hash of the table for images of up to `count` pages.
 *
 * It comes before the entries, and the buffer may not have room for them all.
 * So every page is hashed for this, and again as the entries are written.
 */
enum sb_error sb_table_hash_all(const struct sb_flash *devices,
				const struct sb_pages *pages, uint32_t count,
				enum sb_reading reading,
				const struct sb_buffer *buffer,
				uint8_t hash[SB_PAGE_HASH_SIZE]);

/*
 * Check that flash, which is known to be stable, has this data.  This fails
 * with SB_ERROR_PAGE_MISMATCH if not.  The data can be in the buffer.
 */
enum sb_error sb_table_compare(const struct sb_flash *flash, uint32_t offset,
			       const uint8_t *data, size_t len);

#endif
