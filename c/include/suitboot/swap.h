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
 * An install relies on a copy of the last page of the old image, which has to
 * be made before the table is written.  sb_boot() does that.
 *
 * If a swap had already completed, this only repeats the last copy, which may
 * have been interrupted.  It must not be called again once something else
 * shows that the swap has completed.
 *
 * This fails with SB_ERROR_PAGE_MISMATCH if a page is not what the table
 * says.  Nothing is written over unless the page to replace it was found to
 * be good.
 */
enum sb_error sb_swap(struct sb_flash *devices, const struct sb_table *table,
		      enum sb_direction direction, struct sb_buffer *buffer);

#endif
