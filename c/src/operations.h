/* SPDX-License-Identifier: Apache-2.0 */

/* The copies that make up a swap, and those that go with it. */

#ifndef SB_SRC_OPERATIONS_H
#define SB_SRC_OPERATIONS_H

#include <stdbool.h>
#include <stdint.h>

#include "pages.h"
#include "suitboot/swap.h"
#include "suitboot/table.h"

/*
 * One copy of a swap.  It overwrites a page of the other image.  This is a
 * plain value, which refers to nothing.  It may be copied, and needs no deinit.
 */
struct sb_operation {
	/* Where it is among the copies, counting those that are left out. */
	uint32_t position;
	struct sb_page source;
	struct sb_page dest;
	uint8_t contents[SB_PAGE_HASH_SIZE];
	struct sb_page replaced;
	uint8_t before[SB_PAGE_HASH_SIZE];
};

/* Where to copy from. */
const struct sb_page *sb_operation_source(const struct sb_operation *operation);

/* Where to copy to. */
const struct sb_page *sb_operation_dest(const struct sb_operation *operation);

/* The hash of the page that is copied. */
const uint8_t *sb_operation_contents(const struct sb_operation *operation);

/*
 * The destination, only as far as what it holds before the copy goes.  The rest
 * of it may not be readable.
 */
const struct sb_page *
sb_operation_replaced(const struct sb_operation *operation);

/* The hash of what the destination holds before the copy. */
const uint8_t *sb_operation_before(const struct sb_operation *operation);

/*
 * Pages of one image to copy whatever is in their place, in order.  They are
 * not part of a swap, and what is there shows nothing about one.
 *
 * This is a plain value, which refers to nothing.  It may be copied, and needs
 * no deinit.
 */
struct sb_copies {
	enum sb_direction direction;
	enum sb_image image;
	uint32_t size;
	/* The first page, and the one after the last. */
	uint32_t first;
	uint32_t end;
};

/*
 * What an install copies that overwrites neither image, as it goes past the end
 * of the image that is there.  This is done before the table is written.
 *
 * Only the last of these can go in the page that has the trailer.
 */
void sb_copies_init_in_advance(struct sb_copies *copies,
			       const struct sb_pages *pages,
			       const struct sb_sizes *sizes);

/*
 * The end of a longer old image.  The new one may have written over it in its
 * test boot, so a revert copies it again, once the swap is done.
 */
void sb_copies_init_to_repair(struct sb_copies *copies,
			      const struct sb_pages *pages,
			      const struct sb_sizes *sizes);

/* All of a new image with this size, if there is no old one to keep. */
void sb_copies_init_of_new(struct sb_copies *copies,
			   const struct sb_pages *pages, uint32_t size);

/* The image that they are pages of. */
enum sb_image sb_copies_image(const struct sb_copies *copies);

/* The first page of the image to copy. */
uint32_t sb_copies_first(const struct sb_copies *copies);

/* The page after the last one to copy. */
uint32_t sb_copies_end(const struct sb_copies *copies);

/* Find where one of them is copied from, and where to. */
void sb_copies_places(const struct sb_copies *copies,
		      const struct sb_pages *pages, uint32_t page,
		      struct sb_page *source, struct sb_page *dest);

/* The image that ends up in the primary slot. */
enum sb_image sb_direction_target(enum sb_direction direction);

/*
 * How far a swap got: up to the first copy that it still has to do, or do
 * again.
 *
 * What comes before that copy has been moved, and is known to be complete.
 * Everything else is still where it is to be copied from.  That includes the
 * page of a copy that may be incomplete.
 *
 * This is a plain value, which refers to nothing.  It may be copied, and needs
 * no deinit.
 */
struct sb_progress {
	enum sb_direction direction;
	struct sb_sizes sizes;
	/* The position of that copy, counting those that are left out. */
	uint32_t position;
};

/* `first` is the first operation that is left, or NULL if all were done. */
void sb_progress_init(struct sb_progress *progress,
		      const struct sb_table *table,
		      enum sb_direction direction,
		      const struct sb_operation *first);

/* The size of one of the images. */
uint32_t sb_progress_size(const struct sb_progress *progress,
			  enum sb_image image);

/*
 * Where a page of an image is, and what is known about it, which this sets
 * `reading` to.  The image must have the page.
 *
 * What the swap has moved is stable, as the copy after each of those pages has
 * started.  The rest have yet to be copied, or copied again.  They may be
 * unstable, for the same reason as the sources of those copies.
 *
 * Some pages are not moved by the swap, and are in both slots.  Which one is
 * used matters:
 *
 * - For an install, it is the copy that was made in advance.  The other one is
 *   what the swap overwrites first, or the new image may have written over it
 *   already, if "testing" was lost.
 * - For a revert, it is the one in the upgrade slot, which the application
 *   leaves alone.  The end of a longer old image is repaired from there.
 */
struct sb_page sb_progress_place(const struct sb_progress *progress,
				 const struct sb_pages *pages,
				 enum sb_image image, uint32_t page,
				 enum sb_reading *reading);

/*
 * The list of operations in one direction, as docs/swap.md gives it.
 *
 * It depends only on the table, so it comes out the same on every boot.  It
 * is not stored: each operation is worked out when it is asked for.  This
 * refers to the table, which has to outlive it.  It may be copied, to come back
 * to a place in the list.
 */
struct sb_operations {
	const struct sb_table *table;
	enum sb_direction direction;
	/* The position of the next one, counting those that are left out. */
	uint32_t next;
};

void sb_operations_init(struct sb_operations *operations,
			const struct sb_table *table,
			enum sb_direction direction);
void sb_operations_deinit(struct sb_operations *operations);

/*
 * Give the next operation.  If there are no more, this sets `found` to false,
 * and leaves `operation` alone.
 *
 * An install works from the last page that both images have to the first.  Each
 * pair of copies moves a page of the old image out of the way, and then the
 * same page of the new image into its place.  A revert undoes this, starting
 * from the first page.
 */
enum sb_error sb_operations_next(struct sb_operations *operations,
				 const struct sb_flash *devices,
				 struct sb_operation *operation, bool *found);

#endif
