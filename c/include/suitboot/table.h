/* SPDX-License-Identifier: Apache-2.0 */

/*
 * The table with the hash of each page of both images.
 *
 * It has a header of 16 bytes, a hash, and an entry for each page.  All
 * numbers are little-endian.
 *
 * Offset       Size  Contents
 * 0            1     the version of the format, which is 1
 * 1            1     the hash function, SB_HASH_FUNCTION
 * 2            2     reserved, written as zero
 * 4            4     reserved, written as zero
 * 8            4     the number of pages
 * 12           4     reserved, written as zero
 * 16           8     the hash of the header and every entry
 * 24 + 16 * i  8     the hash of page i of the old image
 * 32 + 16 * i  8     the hash of page i of the new image
 *
 * The hash is also the ID of the upgrade, which ties the marks to the table.
 *
 * It starts at the beginning of the space that the trailer sets aside for the
 * largest table.  That does not depend on the number of pages, so the header
 * can be found first.  A smaller table leaves the end of the space unused.
 *
 * The devices that these functions take are those that the layout was
 * initialized with.
 */

#ifndef SUITBOOT_TABLE_H
#define SUITBOOT_TABLE_H

#include <stdint.h>

#include "suitboot/buffer.h"
#include "suitboot/error.h"
#include "suitboot/flash.h"
#include "suitboot/hash.h"
#include "suitboot/layout.h"

/*
 * The pages of both slots that a swap uses.  This is part of `struct
 * sb_table`, and is only used within the library.  It refers to nothing, so
 * it may be copied.
 *
 * The last page of the largest image can share a page of the upgrade slot
 * with the trailer.  That page, and the one it is swapped with in the primary
 * slot, are only used up to where the trailer starts.
 *
 * The hash always covers the contents of a whole page.  What cannot be used
 * counts as erased, without being read.  The upgrade slot also has a page
 * that holds the end of the old image but is all available, and there the
 * rest really is erased.  A page can then be compared with one that is used
 * in full, which would not work if the hash covered less.
 */
struct sb_pages {
	struct sb_slot primary;
	struct sb_slot upgrade;
	uint32_t page_size;
	/* How many pages the largest image has. */
	uint32_t largest_count;
	/* How much of its last page can be used. */
	uint32_t last_len;
	/*
	 * The value that stands for what is not used.  That only happens if
	 * the upgrade slot has to be erased, and this is then its erased
	 * value.
	 */
	uint8_t fill;
};

/*
 * A table in flash that was found to be valid.
 *
 * This holds what decides where flash is read and written, so that it cannot
 * change after it was checked.  The entries stay in flash.  They only decide
 * whether a page is copied.
 */
struct sb_table {
	struct sb_pages pages;
	/* Where the table starts in the device of the upgrade slot. */
	uint32_t offset;
	/* The ID of the upgrade, which is the hash of the table. */
	uint8_t id[SB_PAGE_HASH_SIZE];
	uint32_t count;
};

/*
 * Find the table in the upgrade slot, and check it.
 *
 * This treats it as hostile, and as possibly interrupted while it was written
 * or erased.  It fails with SB_ERROR_INVALID_TABLE if there is no table, or
 * nothing that can be used.  Success does not show that the table is stable,
 * or that it came from the application.  It is what initializes a table, so
 * it has to be paired with sb_table_deinit().
 */
enum sb_error sb_table_open(struct sb_table *table,
			    const struct sb_flash *devices,
			    const struct sb_layout *layout,
			    struct sb_buffer *buffer);
void sb_table_deinit(struct sb_table *table);

/* The number of pages in the larger of the two images. */
uint32_t sb_table_count(const struct sb_table *table);

/*
 * Write the table, as the application, for images of up to `count` pages.
 *
 * The running image is in the primary slot, and the new one is at the start
 * of the upgrade slot.  Both must be complete, and stable.  `count` is the
 * number of pages in the larger one.  This fails with SB_ERROR_PAGE_COUNT if
 * there is no room for that many.
 *
 * The same images always give the same table.  Any marks that were made for it
 * would then count again, so they have to be erased first.
 *
 * If the table has pages of its own, this erases them.  If not, which is when
 * the upgrade slot has to be erased and can be written in units smaller than
 * a page, they are shared with the marks, and possibly with the copy of the
 * end of the old image that sb_request() makes.  The caller then has to erase
 * every page of the trailer (see sb_trailer_pages()) first, and make that copy
 * again if it is there.  That includes any earlier attempt that was
 * interrupted.  This fails with SB_ERROR_NOT_ERASED, and writes nothing, if
 * the place for the table does not look erased.  That it does look erased is
 * not proof, as the erase may have been interrupted, so it is still up to the
 * caller.
 *
 * This hashes each page twice.  The hash of the table comes before the
 * entries, and the buffer may not have room for them all.
 */
enum sb_error sb_table_write(struct sb_flash *devices,
			     const struct sb_layout *layout, uint32_t count,
			     struct sb_buffer *buffer);

#endif
