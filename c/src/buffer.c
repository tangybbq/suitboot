/* SPDX-License-Identifier: Apache-2.0 */

#include "buffer.h"

#include "front_end.h"

/*
 * Smaller pieces than this are slow, so a buffer has at least this, or a page
 * if that is smaller.
 */
#define SHORTEST UINT32_C(256)

/*
 * The smallest size that is a multiple of both write sizes.  In practice it is
 * the larger of them.
 */
static uint32_t unit_size(const struct sb_layout *layout)
{
	uint32_t primary = sb_layout_primary_write_size(layout);
	uint32_t upgrade = sb_layout_upgrade_write_size(layout);
	uint32_t larger = primary > upgrade ? primary : upgrade;
	uint32_t smaller = primary > upgrade ? upgrade : primary;
	/*
	 * A page is a multiple of both, so this ends there at the latest, and
	 * cannot overflow.
	 */
	uint32_t unit = larger;
	while (unit % smaller != 0) {
		unit += larger;
	}
	return unit;
}

/*
 * How much is copied at once with the smallest buffer, if nothing else has to
 * fit in it.
 */
static uint32_t shortest_size(const struct sb_layout *layout)
{
	uint32_t unit = unit_size(layout);
	uint32_t page_size = sb_layout_page_size(layout);
	uint32_t shortest = page_size < SHORTEST ? page_size : SHORTEST;
	return unit > shortest ? unit : shortest;
}

uint32_t sb_buffer_minimum_size(const struct sb_layout *layout)
{
	uint32_t copying = shortest_size(layout);
	uint32_t longest_read = sb_front_end_longest_read();
	return copying > longest_read ? copying : longest_read;
}

enum sb_error sb_buffer_init(struct sb_buffer *buffer,
			     const struct sb_layout *layout, uint8_t *data,
			     size_t len)
{
	if (len < sb_buffer_minimum_size(layout)) {
		return SB_ERROR_BUFFER_TOO_SMALL;
	}
	size_t most = sb_piece_size(len, sb_layout_page_size(layout));
	uint32_t unit = unit_size(layout);
	uint32_t shortest = shortest_size(layout);
	buffer->data = data;
	buffer->len = len;
	buffer->used = most - most % unit;
	buffer->piece = shortest - shortest % unit;
	return SB_OK;
}

void sb_buffer_deinit(struct sb_buffer *buffer)
{
	buffer->data = NULL;
	buffer->len = 0;
	buffer->used = 0;
	buffer->piece = 0;
}

uint8_t *sb_buffer_data(const struct sb_buffer *buffer)
{
	return buffer->data;
}

size_t sb_buffer_len(const struct sb_buffer *buffer)
{
	return buffer->used;
}

size_t sb_buffer_piece_size(const struct sb_buffer *buffer)
{
	return buffer->piece;
}

uint8_t *sb_buffer_whole(const struct sb_buffer *buffer)
{
	return buffer->data;
}

size_t sb_piece_size(size_t len, uint32_t left)
{
	return len < left ? len : left;
}
