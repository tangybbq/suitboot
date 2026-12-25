/* SPDX-License-Identifier: Apache-2.0 */

/*
 * What the application does to upgrade itself.
 *
 * For each upgrade, in this order:
 *
 * 1. Call sb_clean_up().
 * 2. Write the new image to the upgrade slot, starting at its second page.
 * 3. Call sb_request(), and reset.
 * 4. The new image runs, and calls sb_confirm() once it is satisfied.
 *
 * If power is lost before the request succeeds, start again from the first
 * step, even if everything looks complete.  Something that was interrupted can
 * read correctly now and not later, and cleaning up is what makes it stable.
 *
 * None of these authenticates an image.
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
 * The end of an image can share a page with what this erases (see
 * sb_trailer_image_end()).  The images in the upgrade slot are then no longer
 * complete.  In a slot like that, this erases every page of the trailer and
 * the first page of the slot, which do not have to be erased again before the
 * new image is written.
 */
enum sb_error sb_clean_up(struct sb_flash *devices,
			  const struct sb_layout *layout,
			  struct sb_buffer *buffer);

/*
 * Ask for the image in the upgrade slot to be installed at the next boot.
 *
 * The running image is in the primary slot, and the new one starts at the
 * second page of the upgrade slot.  `count` is the number of pages in the
 * larger one.
 *
 * sb_clean_up() has to have completed since the last upgrade, or since an
 * earlier request that did not succeed, and the new image has to have been
 * written after it.  This fails with SB_ERROR_NOT_ERASED if it clearly was
 * not, but it cannot tell if it was interrupted.  If power is lost at any
 * point before this succeeds, start again from sb_clean_up().  That can erase
 * the end of the new image, which then has to be written again.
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
