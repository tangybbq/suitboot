/* SPDX-License-Identifier: Apache-2.0 */

/*
 * The table with the hash of each page of both images.
 *
 * It has a header of 16 bytes, a hash, and an entry for each page.  All
 * numbers are little-endian.
 *
 * Offset       Size  Contents
 * 0            1     the version of the format, which is 2
 * 1            1     the hash function, SB_HASH_FUNCTION
 * 2            6     reserved, and zero
 * 8            4     the size of the old image in bytes
 * 12           4     the size of the new image in bytes
 * 16           8     the hash of the header and every entry
 * 24 + 16 * i  8     the hash of page i of the old image
 * 32 + 16 * i  8     the hash of page i of the new image
 *
 * There are as many entries as the larger image has pages.  A hash covers only
 * what the image has in that page, so the sizes say how much of it can be read.
 * If one of the images does not have the page, its hash is zero.
 *
 * A table is not valid if anything reserved is not zero, or the hash of a page
 * that an image does not have.  If something reserved gets a meaning later,
 * code that does not know it then does not use the table.
 *
 * Only the bootloader reads or writes this.  An application may not be able to
 * see what the pages hold.
 *
 * It starts at the beginning of the space that the trailer sets aside for the
 * largest table.  That does not depend on the size of the images, so the header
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
 * The size in bytes of each of the two images, with all of their metadata: the
 * one that was in the primary slot, and the one that the upgrade installs.
 * This is a plain value, which refers to nothing.  It may be copied, and needs
 * no deinit.
 */
struct sb_sizes {
	uint32_t old_image;
	uint32_t new_image;
};

/*
 * The pages of both slots that a swap uses.  This is part of `struct
 * sb_table`, and is only used within the library.  It refers to nothing, so
 * it may be copied.
 *
 * The last page of the old image can share a page of the upgrade slot with the
 * trailer, if the image has as many pages as fit.  It then has to end where the
 * trailer starts, which limits the size of every image.
 */
struct sb_pages {
	struct sb_slot primary;
	struct sb_slot upgrade;
	uint32_t page_size;
	/* How many pages the largest image has. */
	uint32_t largest_count;
	/* How much of its last page can be used. */
	uint32_t last_len;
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
	struct sb_sizes sizes;
};

/*
 * Find the table in the upgrade slot, and check it.
 *
 * This treats it as hostile, and as possibly interrupted while it was written
 * or erased.  It fails with SB_ERROR_INVALID_TABLE if there is no table, or
 * nothing that can be used.  Success does not show that the table is stable,
 * or that it came from the bootloader.  It is what initializes a table, so
 * it has to be paired with sb_table_deinit().
 */
enum sb_error sb_table_open(struct sb_table *table,
			    const struct sb_flash *devices,
			    const struct sb_layout *layout,
			    struct sb_buffer *buffer);
void sb_table_deinit(struct sb_table *table);

/* The size of both images.  There is room for each of them. */
const struct sb_sizes *sb_table_sizes(const struct sb_table *table);

/*
 * Write the table for images of these sizes.
 *
 * The old image is in the primary slot, and the new one is at the start of the
 * upgrade slot.  Both must be complete, and stable.  This fails with
 * SB_ERROR_IMAGE_SIZE if there is no room for one of them, or if it is empty.
 *
 * If the table has pages of its own, this erases them.  If not, which is when
 * the upgrade slot has to be erased and can be written in units smaller than
 * a page, they are shared with the marks, and possibly with a copy of the
 * end of the old image.  The caller then has to erase every page of the trailer
 * (see sb_trailer_pages()) first.  This fails with SB_ERROR_NOT_ERASED, and
 * writes nothing, if the place for the table does not look erased.  That it
 * does look erased is not proof, as the erase may have been interrupted, so it
 * is still up to the caller.
 *
 * sb_boot() does not use this.  It can also go on with a table that it had
 * started to write.
 */
enum sb_error sb_table_write(struct sb_flash *devices,
			     const struct sb_layout *layout,
			     const struct sb_sizes *sizes,
			     struct sb_buffer *buffer);

#endif
