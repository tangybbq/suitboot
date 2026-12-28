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
	/* The first copy to do, if there is one.  It may have been done. */
	bool has_first;
	struct sb_operation first;
	/* Those after it. */
	struct sb_operations rest;
};

/*
 * All of a swap in this direction, when nothing has been moved yet.  Success
 * has to be paired with sb_swap_deinit().
 *
 * This does not look at any page.  One that reads wrong could otherwise make it
 * look as if the swap had got further than it did.
 */
enum sb_error sb_swap_init_whole(struct sb_swap *swap,
				 const struct sb_flash *devices,
				 const struct sb_table *table,
				 enum sb_direction direction);

/*
 * Find how far a swap in this direction got.  Success has to be paired with
 * sb_swap_deinit().
 *
 * The last copy whose destination lost its old contents had started, so those
 * before it are complete.  It may not be, even if it looks like it, so this
 * goes on from there.  If there is none, it goes on from the first.
 *
 * What looks complete shows nothing.  Two pages can be the same as far as the
 * shorter one goes, or what is past the end of an image can happen to match.
 */
enum sb_error sb_swap_find(struct sb_swap *swap,
			   const struct sb_flash *devices,
			   const struct sb_table *table,
			   enum sb_direction direction,
			   const struct sb_buffer *buffer);
void sb_swap_deinit(struct sb_swap *swap);

/*
 * Find whether an install of this table seems to have started.  That is so if
 * any page that it changes no longer has its old contents.
 *
 * The first of them is not enough.  If the old page is shorter, and the new one
 * has the same data that far, it still has its old contents after the copy.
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
				    const struct sb_page *page,
				    const struct sb_buffer *buffer,
				    uint8_t hash[SB_PAGE_HASH_SIZE],
				    bool *readable);

/*
 * Replace a page with what another was found to hold.  This fails with
 * SB_ERROR_PAGE_MISMATCH if that now reads differently.
 *
 * Only what the image has there is read.  The last write is padded.  The rest
 * of the page stays erased, or if the device needs no erase, it is overwritten,
 * so that nothing is left of a write that was interrupted.
 */
enum sb_error sb_swap_replace_page(struct sb_flash *devices,
				   const struct sb_pages *pages,
				   const struct sb_page *source,
				   const struct sb_page *dest,
				   const struct sb_contents *contents,
				   const struct sb_buffer *buffer);

#endif
