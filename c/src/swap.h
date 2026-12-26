/* SPDX-License-Identifier: Apache-2.0 */

/* What the rest of the library needs from the swap. */

#ifndef SB_SRC_SWAP_H
#define SB_SRC_SWAP_H

#include <stdbool.h>
#include <stdint.h>

#include "operations.h"
#include "pages.h"
#include "suitboot/buffer.h"
#include "suitboot/error.h"
#include "suitboot/flash.h"
#include "suitboot/swap.h"
#include "suitboot/table.h"

/*
 * Make the first copy of an install, as the application: put the last page of
 * the old image at the end of the upgrade slot.  `count` is the number of
 * pages in the larger image, which must be from 1 to the number that the
 * largest has.
 *
 * The bootloader never writes that page, and relies on it being complete.  So
 * this has to come before "requested", and be done again if it is interrupted.
 *
 * If the page is shared with the trailer, it can only be erased along with
 * that.  This fails with SB_ERROR_NOT_ERASED if it does not look erased, and
 * then writes nothing.
 */
enum sb_error sb_save_last_page(struct sb_flash *devices,
				const struct sb_pages *pages, uint32_t count,
				const struct sb_buffer *buffer);

/*
 * A swap that has yet to be started or resumed, and how far it got.
 *
 * This is worked out once, so that whatever is checked before the swap is what
 * the swap then relies on.  It refers to the table, which has to outlive it.
 */
struct sb_swap {
	const struct sb_table *table;
	enum sb_direction direction;
	/* Whether to repeat the last copy that looks complete. */
	bool redo;
	struct sb_operation last;
	/* The first copy that is not complete, if there is one. */
	bool has_next;
	struct sb_operation next;
	/* Those after it. */
	struct sb_operations operations;
};

/*
 * Find how far a swap in this direction got.  Success has to be paired with
 * sb_swap_deinit().
 */
enum sb_error sb_swap_find(struct sb_swap *swap,
			   const struct sb_flash *devices,
			   const struct sb_table *table,
			   enum sb_direction direction,
			   const struct sb_buffer *buffer);
void sb_swap_deinit(struct sb_swap *swap);

/* Where every page is now. */
struct sb_progress sb_swap_progress(const struct sb_swap *swap);

/* The table that it goes by. */
const struct sb_table *sb_swap_table(const struct sb_swap *swap);

/*
 * Do what is left of it.  Afterwards, the only thing left to do is
 * sb_swap_deinit(), whether or not this succeeded.
 */
enum sb_error sb_swap_run(struct sb_swap *swap, struct sb_flash *devices,
			  const struct sb_buffer *buffer);

#endif
