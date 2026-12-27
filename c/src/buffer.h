/* SPDX-License-Identifier: Apache-2.0 */

/* What the rest of the library needs from a buffer. */

#ifndef SB_SRC_BUFFER_H
#define SB_SRC_BUFFER_H

#include "suitboot/buffer.h"

/* The part to copy through. */
uint8_t *sb_buffer_data(const struct sb_buffer *buffer);

/* The size of that part, which is a multiple of both write sizes. */
size_t sb_buffer_len(const struct sb_buffer *buffer);

/*
 * The size of the pieces to use for something that a later boot may have to go
 * on with.  It is a multiple of both write sizes, no more than sb_buffer_len(),
 * and does not depend on what the caller gave.
 */
size_t sb_buffer_piece_size(const struct sb_buffer *buffer);

/*
 * All of it, for metadata that has to be read in one piece.  This is at least
 * sb_front_end_longest_read() bytes, even if a page is not.
 */
uint8_t *sb_buffer_whole(const struct sb_buffer *buffer);

/* How much to do at once with `len` bytes of buffer, if `left` is to do. */
size_t sb_piece_size(size_t len, uint32_t left);

#endif
