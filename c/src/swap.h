/* SPDX-License-Identifier: Apache-2.0 */

/* What the application needs from the swap. */

#ifndef SB_SRC_SWAP_H
#define SB_SRC_SWAP_H

#include <stdint.h>

#include "pages.h"
#include "suitboot/buffer.h"
#include "suitboot/error.h"
#include "suitboot/flash.h"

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

#endif
