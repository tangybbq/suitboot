/* SPDX-License-Identifier: Apache-2.0 */

/* What the rest of the library needs from the swap. */

#ifndef SB_SRC_SWAP_H
#define SB_SRC_SWAP_H

#include <stdbool.h>
#include <stdint.h>

#include "image.h"
#include "operations.h"
#include "pages.h"
#include "suitboot/buffer.h"
#include "suitboot/error.h"
#include "suitboot/flash.h"
#include "suitboot/swap.h"
#include "suitboot/table.h"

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

/*
 * Find whether an install of this table seems to have started.  That is so if
 * the first page to change no longer has its old contents.
 */
enum sb_error sb_swap_has_started(const struct sb_flash *devices,
				  const struct sb_table *table,
				  const struct sb_buffer *buffer,
				  bool *started);

/* Where every page is now. */
struct sb_progress sb_swap_progress(const struct sb_swap *swap);

/* The image that ends up in the primary slot, wherever its pages are now. */
void sb_swap_image(const struct sb_swap *swap, struct sb_image_view *image);

/* The table that it goes by. */
const struct sb_table *sb_swap_table(const struct sb_swap *swap);

/*
 * Do what is left of it.  Afterwards, the only thing left to do is
 * sb_swap_deinit(), whether or not this succeeded.
 */
enum sb_error sb_swap_run(struct sb_swap *swap, struct sb_flash *devices,
			  const struct sb_buffer *buffer);

/*
 * Find the hash of a page, which may be unstable.  If it cannot be read, this
 * sets `readable` to false, and leaves `hash` alone.
 */
enum sb_error sb_swap_hash_unstable(const struct sb_flash *devices,
				    const struct sb_pages *pages,
				    const struct sb_page *page,
				    const struct sb_buffer *buffer,
				    uint8_t hash[SB_PAGE_HASH_SIZE],
				    bool *readable);

/*
 * Copy what a page was found to hold to another, which was erased.  This fails
 * with SB_ERROR_PAGE_MISMATCH if it now reads differently.
 */
enum sb_error sb_swap_copy_contents(struct sb_flash *devices,
				    const struct sb_pages *pages,
				    const struct sb_page *source,
				    const struct sb_page *dest,
				    const struct sb_contents *contents,
				    const struct sb_buffer *buffer);

#endif
