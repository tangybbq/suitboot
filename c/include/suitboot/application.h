/* SPDX-License-Identifier: Apache-2.0 */

/*
 * What the application does to upgrade itself.
 *
 * For each upgrade, in this order:
 *
 * 1. Call sb_clean_up().
 * 2. Write the new image to the upgrade slot, at its start.
 * 3. Call sb_request(), and reset.
 * 4. The new image runs, and calls sb_confirm() once it is satisfied.
 *
 * If power is lost before the request succeeds, start again from the first
 * step, even if everything looks complete.  Something that was interrupted can
 * read correctly now and not later, and cleaning up is what makes it stable.
 *
 * None of these authenticates an image.
 *
 * psa_crypto_init() has to have succeeded before any of them (see
 * suitboot/hash.h).
 *
 * The devices that these functions take are those that the layout was
 * initialized with.
 */

#ifndef SUITBOOT_APPLICATION_H
#define SUITBOOT_APPLICATION_H

#include <stdint.h>

#include "suitboot/buffer.h"
#include "suitboot/error.h"
#include "suitboot/flash.h"
#include "suitboot/layout.h"

/*
 * Erase what the last upgrade left, to prepare the upgrade slot for another
 * image.
 *
 * This has to come before every new image, even if the slot was never used.
 * If it is interrupted, call it again.
 *
 * It is allowed once an upgrade has finished, and if one was never requested
 * or the request was not completed.  Otherwise it fails with
 * SB_ERROR_UPGRADE_IN_PROGRESS, and changes nothing.
 *
 * If the table and the marks share a page, this can also replace the first
 * page of the slot, to show that the upgrade is over while they are erased.
 * An image that was there is then no longer complete.  The new one is written
 * over that, so it has to come after this, and its pages have to be erased
 * first.
 */
enum sb_error sb_clean_up(struct sb_flash *devices,
			  const struct sb_layout *layout,
			  struct sb_buffer *buffer);

/*
 * Ask for the image in the upgrade slot to be installed at the next boot.
 *
 * The running image is in the primary slot, and the new one is at the start
 * of the upgrade slot.  `count` is the number of pages in the larger one.
 *
 * If `count` is every page before the trailer, the last of them can only be
 * used up to sb_trailer_image_end().  The rest of it has to be erased, even if
 * the new image is shorter and does not reach that page.  This fails with
 * SB_ERROR_NOT_ERASED if it is not.
 *
 * This first copies the last page of the old image to the page after those of
 * the new one, where the swap would put it.  It fails with
 * SB_ERROR_PAGE_MISMATCH if that page reads differently while it is copied.
 *
 * sb_clean_up() has to have completed since the last upgrade, or since an
 * earlier request that did not succeed, and the new image has to have been
 * written after it.  This fails with SB_ERROR_NOT_ERASED if it clearly was
 * not, but it cannot tell if it was interrupted.  If power is lost at any
 * point before this succeeds, start again from sb_clean_up().
 *
 * If an upgrade is already under way, this fails with
 * SB_ERROR_UPGRADE_IN_PROGRESS.  It changes nothing in either case, or if it
 * fails with SB_ERROR_PAGE_COUNT.
 */
enum sb_error sb_request(struct sb_flash *devices,
			 const struct sb_layout *layout, uint32_t count,
			 struct sb_buffer *buffer);

/*
 * Keep the image that is running, instead of reverting at the next boot.
 *
 * If there is nothing to confirm, this succeeds and changes nothing, so an
 * application can call it on every boot.  It has to be called in the same boot
 * as sb_boot(), after that has succeeded.
 */
enum sb_error sb_confirm(struct sb_flash *devices,
			 const struct sb_layout *layout,
			 struct sb_buffer *buffer);

#endif
