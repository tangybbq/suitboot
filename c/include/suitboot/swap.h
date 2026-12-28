/* SPDX-License-Identifier: Apache-2.0 */

/*
 * The exchange of the images in the two slots, and its recovery.
 *
 * The design, and the reasons that it is safe, are in docs/swap.md.
 */

#ifndef SUITBOOT_SWAP_H
#define SUITBOOT_SWAP_H

#include "suitboot/buffer.h"
#include "suitboot/error.h"
#include "suitboot/flash.h"
#include "suitboot/table.h"

/* Which way to swap. */
enum sb_direction {
	/* Put the new image in the primary slot. */
	SB_DIRECTION_INSTALL = 0,
	/* Put the old image back, once an install has completed. */
	SB_DIRECTION_REVERT = 1,
};

/*
 * Start a swap, or resume one in the same direction that was interrupted.
 * The devices are those that the table was opened with.
 *
 * An install relies on copies that overwrite neither image, which have to be
 * made before the table is written.  sb_boot() does that.  A revert ends by
 * copying the end of a longer old image again.
 *
 * If a swap had already completed, this only repeats the last copy, which may
 * have been interrupted, and what comes after the swap.  It must not be called
 * again once something else shows that the swap has completed.
 *
 * This fails with SB_ERROR_PAGE_MISMATCH if a page is not what the table
 * says.  Nothing is written over unless the page to replace it was found to
 * be good.  But a page that is damaged, or that reads wrong once, can look as
 * if the swap had got that far, and the copies before it are then left out.  So
 * sb_boot() compares every page with the table first.
 */
enum sb_error sb_swap(struct sb_flash *devices, const struct sb_table *table,
		      enum sb_direction direction, struct sb_buffer *buffer);

#endif
