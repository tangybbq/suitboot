/* SPDX-License-Identifier: Apache-2.0 */

/* An image, wherever its pages are. */

#ifndef SB_SRC_IMAGE_H
#define SB_SRC_IMAGE_H

#include <stddef.h>
#include <stdint.h>

#include "operations.h"
#include "pages.h"
#include "suitboot/buffer.h"
#include "suitboot/digest.h"
#include "suitboot/error.h"
#include "suitboot/flash.h"
#include "suitboot/table.h"

/* Where the pages of one image are. */
enum sb_image_place {
	/* All in the primary slot, in order. */
	SB_IMAGE_PLACE_PRIMARY,
	/*
	 * All at the start of the upgrade slot, in order, where they were
	 * written.
	 */
	SB_IMAGE_PLACE_UPGRADE,
	/* Wherever a swap has got to with them. */
	SB_IMAGE_PLACE_SWAPPED,
};

/*
 * An image to read, whose pages may be in either slot.
 *
 * The offsets are from the beginning of the image.  Nothing after the most that
 * it can take is ever read.  For an image of a swap, that is where it ends.
 * For the others, only their metadata says where that is.
 *
 * This only refers to the pages, which have to outlive it.  It may be copied,
 * and needs no deinit.
 */
struct sb_image_view {
	const struct sb_pages *pages;
	/* The most that it can take, in bytes. */
	uint32_t size;
	enum sb_image_place place;
	/* For the primary slot: how to read it. */
	enum sb_reading reading;
	/* For a swap: which of its images this is, and how far it got. */
	enum sb_image image;
	struct sb_progress progress;
};

/*
 * The image in the primary slot.  It ends where the largest image that can be
 * swapped does.
 */
void sb_image_view_init_primary(struct sb_image_view *view,
				const struct sb_pages *pages,
				enum sb_reading reading);

/*
 * The new image, before a swap has started.  Its size has the same limit, as it
 * is to be moved to the primary slot.
 *
 * All of it was written before the upgrade was requested.  But the swap may
 * have started, if the mark that showed it was lost.  The end of the image can
 * then be unstable, if it reads as it did.
 */
void sb_image_view_init_requested(struct sb_image_view *view,
				  const struct sb_pages *pages);

/* One of the images of a swap, which has the size that is in the table. */
void sb_image_view_init_swapped(struct sb_image_view *view,
				const struct sb_pages *pages,
				enum sb_image image,
				const struct sb_progress *progress);

/* The pages of the slots that it is in. */
const struct sb_pages *sb_image_view_pages(const struct sb_image_view *view);

/* The most that the image can take, in bytes. */
uint32_t sb_image_view_size(const struct sb_image_view *view);

/*
 * Read part of the image.  This fails with SB_ERROR_IMAGE_BOUNDS if that is not
 * within it.  It fails with SB_ERROR_NOT_AUTHENTICATED if it has bad ECC, as
 * nothing like that can be trusted.
 */
enum sb_error sb_image_view_read(const struct sb_image_view *view,
				 const struct sb_flash *devices,
				 uint32_t offset, uint8_t *buf, uint32_t len);

/* Add part of the image to a digest.  This fails as reading it does. */
enum sb_error sb_image_view_hash(const struct sb_image_view *view,
				 const struct sb_flash *devices,
				 uint32_t offset, uint32_t len,
				 struct sb_digest_hasher *hasher,
				 const struct sb_buffer *buffer);

/*
 * Check that every page of both images is what the table says, wherever it is.
 * This fails with SB_ERROR_PAGE_MISMATCH if one is not.
 *
 * Those are the pages that the rest of the swap copies from, and those that a
 * later revert would.  If a page is in both slots, sb_progress_place() says
 * which one is looked at.  The other one may be about to be replaced, and
 * cannot be checked, as an install that was interrupted there may have left no
 * mark of its own.  Or the new image may have written over it, and it is
 * repaired.
 *
 * To find how far it got, a swap only looks at what its copies replace.  It
 * would only find a wrong source once it got there, with part of the primary
 * slot already replaced.
 */
enum sb_error sb_check_pages(const struct sb_flash *devices,
			     const struct sb_table *table,
			     const struct sb_progress *progress,
			     const struct sb_buffer *buffer);

#endif
