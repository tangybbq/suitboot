/* SPDX-License-Identifier: Apache-2.0 */

/* The copies that make up a swap. */

#ifndef SB_SRC_OPERATIONS_H
#define SB_SRC_OPERATIONS_H

#include <stdbool.h>
#include <stdint.h>

#include "pages.h"
#include "suitboot/swap.h"

/*
 * The copy of one page to another.  This is a plain value, which refers to
 * nothing.  It may be copied, and needs no deinit.
 */
struct sb_operation {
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
 * Find the copy that an install would start with, as its source and
 * destination.  It moves the last page of the old image to the end of the
 * upgrade slot.
 *
 * That can be next to the table, where the bootloader could not erase it.  So
 * the application makes this copy before it writes the table, for images of
 * `count` pages.  This must be from 1 to the number that the largest has.
 */
void sb_operations_first_copy(const struct sb_pages *pages, uint32_t count,
			      struct sb_page *source, struct sb_page *dest);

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
