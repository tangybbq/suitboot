/* SPDX-License-Identifier: Apache-2.0 */

/* The memory that pages are copied through. */

#ifndef SUITBOOT_BUFFER_H
#define SUITBOOT_BUFFER_H

#include <stddef.h>
#include <stdint.h>

#include "suitboot/error.h"
#include "suitboot/layout.h"

/*
 * A buffer from the caller, which is known to be large enough.  This refers
 * to that memory, which has to outlive it.
 */
struct sb_buffer {
	uint8_t *data;
	/* All that the caller gave. */
	size_t len;
	/* How much of it pages are copied through. */
	size_t used;
	/* How much of the smallest buffer they would be copied through. */
	size_t piece;
};

/*
 * The size in bytes of the smallest buffer that can be used with `layout`.
 * That also depends on the image format, as a signature has to fit.  If the
 * pages are tiny, this can be more than one of them.
 */
uint32_t sb_buffer_minimum_size(const struct sb_layout *layout);

/*
 * Copy through as much of `data`, which has `len` bytes, as is a multiple of
 * both write sizes, and at most a page.  This fails with
 * SB_ERROR_BUFFER_TOO_SMALL if it is smaller than sb_buffer_minimum_size().
 */
enum sb_error sb_buffer_init(struct sb_buffer *buffer,
			     const struct sb_layout *layout, uint8_t *data,
			     size_t len);
void sb_buffer_deinit(struct sb_buffer *buffer);

#endif
