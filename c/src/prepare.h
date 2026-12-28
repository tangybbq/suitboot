/* SPDX-License-Identifier: Apache-2.0 */

/*
 * What the bootloader writes before a swap: the copies that overwrite neither
 * image, the table, and then "started".
 *
 * Neither image changes until all of this is done, so it can be done again if
 * power is lost.  How depends on whether the table has pages of its own:
 *
 * - If it does, so do all of the copies.  Everything is replaced, whatever is
 *   there.
 * - If not, the table shares a page with "requested", and the last of the
 *   copies may as well, so that page cannot be erased.  It was blank when the
 *   upgrade was requested.  That copy and the table are written to it in order,
 *   in pieces that are the same on every boot.  The last piece with anything in
 *   it may have been interrupted, so it is written again.  Those before it are
 *   complete, and are only compared.  A device may not allow them to be written
 *   again.
 *
 * In the second case the other copies still have pages of their own, which may
 * hold something old.  They are only complete if there is something in the
 * shared page, as that is written after them.  If not, they are all made again.
 */

#ifndef SB_SRC_PREPARE_H
#define SB_SRC_PREPARE_H

#include <stdbool.h>
#include <stdint.h>

#include "operations.h"
#include "pages.h"
#include "suitboot/buffer.h"
#include "suitboot/error.h"
#include "suitboot/flash.h"
#include "suitboot/hash.h"
#include "suitboot/layout.h"
#include "suitboot/table.h"
#include "table.h"
#include "upgrade.h"

/* A copy in the page that has the table and the marks. */
struct sb_shared_copy {
	struct sb_page source;
	struct sb_page dest;
	/* Where it ends in the device, in whole write units. */
	uint32_t end;
};

/*
 * What is left to write, once what is there was found to be good.  It refers to
 * the pages, which have to outlive it.
 */
struct sb_preparation {
	const struct sb_pages *pages;
	struct sb_sizes sizes;
	struct sb_copies copies;
	/* The last of the copies, if it is in the page that has the table. */
	bool has_shared;
	struct sb_shared_copy shared;
	/* Whether the others are complete. */
	bool are_copied;
	/*
	 * Where in the device to go on with the shared copy, if there is one.
	 * This is its end if it is complete.
	 */
	uint32_t copy_from;
	struct sb_table_place place;
	/* The hash of the table. */
	uint8_t hash[SB_PAGE_HASH_SIZE];
	/*
	 * Where in the device to go on with the table.  This is its end if it
	 * is complete.
	 */
	uint32_t table_from;
};

/*
 * Find what is left to do for images of these sizes.  This writes nothing.
 * Success has to be paired with sb_preparation_deinit().
 *
 * It fails with SB_ERROR_PAGE_MISMATCH if there is no room for an image, if one
 * cannot be read, or if something is there that the bootloader did not write.
 */
enum sb_error sb_preparation_find(struct sb_preparation *preparation,
				  const struct sb_flash *devices,
				  const struct sb_layout *layout,
				  const struct sb_pages *pages,
				  const struct sb_upgrade *upgrade,
				  const struct sb_sizes *sizes,
				  const struct sb_buffer *buffer);
void sb_preparation_deinit(struct sb_preparation *preparation);

/*
 * Whether a later boot could write all of this again.  If not, it can only add
 * to it.
 */
bool sb_preparation_can_be_replaced(const struct sb_preparation *preparation);

/*
 * Write what is left, and then "started".  This opens `table`, so success has
 * to be paired with sb_table_deinit().  Afterwards, the only thing left to do
 * with the preparation is sb_preparation_deinit(), whether or not this
 * succeeded.
 *
 * This fails with SB_ERROR_PAGE_MISMATCH if something reads differently than it
 * did, or if a write next to the marks fails.  A device can refuse to repeat
 * one again.  It then does not write "started".
 */
enum sb_error sb_preparation_run(const struct sb_preparation *preparation,
				 struct sb_flash *devices,
				 const struct sb_layout *layout,
				 const struct sb_upgrade *upgrade,
				 struct sb_buffer *buffer,
				 struct sb_table *table);

#endif
