/* SPDX-License-Identifier: Apache-2.0 */

/*
 * Flash that holds nothing, which is what the table and the marks need before
 * they are written.
 *
 * Memory that needs no erase has no erased value, so it counts as blank if it
 * is zero.  A table starts with its version and a mark with its state, and
 * neither is ever zero.
 */

#ifndef SB_SRC_BLANK_H
#define SB_SRC_BLANK_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "suitboot/buffer.h"
#include "suitboot/error.h"
#include "suitboot/flash.h"

/*
 * The value of every byte that is blank.
 *
 * It is also what a write is padded with, where an image or the table ends
 * within a write unit.
 */
uint8_t sb_blank_value(const struct sb_flash *flash);

/* Make whole pages blank, whatever they hold. */
enum sb_error sb_blank_wipe(struct sb_flash *flash, uint32_t offset,
			    uint32_t size, const struct sb_buffer *buffer);

/*
 * Whether data for a space that was blank is left out, and not written.
 *
 * Nothing would show later whether it had been written.  That does not apply if
 * erased flash cannot be read.  The data then has to be written to be read
 * again, and the check for erased flash shows that it was.
 */
bool sb_blank_is_left_out(const struct sb_flash *flash, const uint8_t *data,
			  size_t len);

/*
 * Find whether flash looks blank.  What cannot be read is not, unless it is
 * erased.
 *
 * The range is in whole write units.  As with sb_blank_check(), this does not
 * show that it is stable.
 */
enum sb_error sb_blank_is_blank(const struct sb_flash *flash, uint32_t offset,
				uint32_t size, const struct sb_buffer *buffer,
				bool *blank);

/*
 * Check that flash looks blank, and fail with SB_ERROR_NOT_ERASED if not.
 *
 * This does not show that it is stable, as an erase may have been
 * interrupted.
 */
enum sb_error sb_blank_check(const struct sb_flash *flash, uint32_t offset,
			     uint32_t size, const struct sb_buffer *buffer);

#endif
