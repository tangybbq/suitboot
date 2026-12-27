/* SPDX-License-Identifier: Apache-2.0 */

/* The copies that make up a swap. */

#ifndef SB_SRC_OPERATIONS_H
#define SB_SRC_OPERATIONS_H

#include <stdbool.h>
#include <stdint.h>

#include "pages.h"
#include "suitboot/swap.h"
#include "suitboot/table.h"

/*
 * The copy of one page to another.  This is a plain value, which refers to
 * nothing.  It may be copied, and needs no deinit.
 */
struct sb_operation {
	/* Where it is among the copies, counting those that are left out. */
	uint32_t position;
	struct sb_page source;
	struct sb_page dest;
	uint8_t contents[SB_PAGE_HASH_SIZE];
	uint8_t before[SB_PAGE_HASH_SIZE];
};

/* Where to copy from, limited to how much there is to copy. */
const struct sb_page *sb_operation_source(const struct sb_operation *operation);

/* Where to copy to. */
const struct sb_page *sb_operation_dest(const struct sb_operation *operation);

/* The hash of the page that is copied. */
const uint8_t *sb_operation_contents(const struct sb_operation *operation);

/* The hash of what the destination holds before the copy. */
const uint8_t *sb_operation_before(const struct sb_operation *operation);

/*
 * Find where a swap copies a page of an image from, and where to.  The page
 * must be less than the number of pages in the table.
 */
void sb_operations_places(const struct sb_pages *pages,
			  enum sb_direction direction, enum sb_image image,
			  uint32_t page, struct sb_page *source,
			  struct sb_page *dest);

/*
 * Find the copy that an install would start with, as its source and
 * destination.  It moves the last page of the old image to the end of the
 * upgrade slot.
 *
 * That can be next to the table, where it cannot be erased.  So this copy is
 * made before the table is written, for images of `count` pages.  This must be
 * from 1 to the number that the largest has.
 */
void sb_operations_first_copy(const struct sb_pages *pages, uint32_t count,
			      struct sb_page *source, struct sb_page *dest);

/* The image that ends up in the primary slot. */
enum sb_image sb_direction_target(enum sb_direction direction);

/*
 * How far a swap got: up to the first copy that it still has to do, or do
 * again.
 *
 * What comes before that copy has been moved, and is known to be complete.
 * That includes the first page to move, which is never copied in a swap.
 * Everything else is still where it is to be copied from.  That includes the
 * page of a copy that may be incomplete.
 *
 * This is a plain value, which refers to nothing.  It may be copied, and needs
 * no deinit.
 */
struct sb_progress {
	enum sb_direction direction;
	/* The number of pages in the larger image. */
	uint32_t count;
	/* The position of that copy, counting those that are left out. */
	uint32_t position;
};

/* `first` is the first operation that is left, or NULL if all were done. */
void sb_progress_init(struct sb_progress *progress,
		      const struct sb_table *table,
		      enum sb_direction direction,
		      const struct sb_operation *first);

/* The number of pages in the larger image. */
uint32_t sb_progress_count(const struct sb_progress *progress);

/*
 * Where a page of an image is, and what is known about it, which this sets
 * `reading` to.  The page must be less than the count.
 *
 * What the swap has moved is stable, as the copy after each of those pages has
 * started.  The rest have yet to be copied, or copied again.  They may be
 * unstable, for the same reason as the sources of those copies.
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
 * refers to the table, which has to outlive it.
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
 */
enum sb_error sb_operations_next(struct sb_operations *operations,
				 const struct sb_flash *devices,
				 struct sb_operation *operation, bool *found);

#endif
