/* SPDX-License-Identifier: Apache-2.0 */

/*
 * Copies the new image to the primary slot, when there is no old one to keep.
 *
 * An image that cannot be started is of no use to go back to, and may have
 * pages that cannot even be read.  So nothing of the primary slot is saved, and
 * this needs no table.  The new image stays where it is, at the start of the
 * upgrade slot, so this can always start again from the beginning.
 *
 * "Replacing" shows that it has to.  What is in the primary slot cannot: it may
 * read like the new image before all of it is stable, or even like the old one,
 * if a page that was bad has the same contents in both.
 */

#ifndef SB_SRC_REPLACE_H
#define SB_SRC_REPLACE_H

#include <stdint.h>

#include "pages.h"
#include "suitboot/buffer.h"
#include "suitboot/error.h"
#include "suitboot/flash.h"
#include "upgrade.h"

/*
 * Check that every page of the new image can be copied, before anything is
 * written.  The image has `size` bytes, and authenticating it may not have read
 * them all.  This fails with SB_ERROR_PAGE_MISMATCH if one cannot be read.
 */
enum sb_error sb_replace_check(const struct sb_flash *devices,
			       const struct sb_pages *pages, uint32_t size,
			       const struct sb_buffer *buffer);

/*
 * Copy every page, up to the end of the image, whatever the primary slot has.
 * The new image has `size` bytes.  This fails with SB_ERROR_PAGE_MISMATCH if
 * they do not then read the same.  "Finished" has to be next.
 */
enum sb_error sb_replace_run(struct sb_flash *devices,
			     const struct sb_pages *pages,
			     const struct sb_upgrade *upgrade, uint32_t size,
			     const struct sb_buffer *buffer);

#endif
