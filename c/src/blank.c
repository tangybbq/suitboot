/* SPDX-License-Identifier: Apache-2.0 */

#include "blank.h"

#include "buffer.h"
#include "pages.h"

uint8_t sb_blank_value(const struct sb_flash *flash)
{
	uint8_t erased;
	return sb_flash_erased_value(flash, &erased) ? erased : 0;
}

/* Make memory that needs no erase blank. */
static enum sb_error overwrite(struct sb_flash *flash, uint32_t offset,
			       uint32_t size, const struct sb_buffer *buffer)
{
	uint8_t *buf = sb_buffer_data(buffer);
	for (size_t i = 0; i < sb_buffer_len(buffer); i++) {
		buf[i] = 0;
	}
	uint32_t done = 0;
	while (done < size) {
		size_t len = sb_piece_size(sb_buffer_len(buffer), size - done);
		enum sb_error error =
			sb_flash_write(flash, offset + done, buf, len);
		if (error != SB_OK) {
			return error;
		}
		done += (uint32_t)len;
	}
	return SB_OK;
}

enum sb_error sb_blank_wipe(struct sb_flash *flash, uint32_t offset,
			    uint32_t size, const struct sb_buffer *buffer)
{
	uint8_t erased;
	if (sb_flash_erased_value(flash, &erased)) {
		return sb_flash_erase(flash, offset, size);
	}
	/* An erase would do nothing, and leave what is there. */
	return overwrite(flash, offset, size, buffer);
}

bool sb_blank_is_left_out(const struct sb_flash *flash, const uint8_t *data,
			  size_t len)
{
	return sb_flash_can_read_erased(flash) &&
	       sb_all_equal(data, len, sb_blank_value(flash));
}

/* The same as sb_blank_is_blank(), for memory that needs no erase. */
static enum sb_error is_zero(const struct sb_flash *flash, uint32_t offset,
			     uint32_t size, const struct sb_buffer *buffer,
			     bool *zero)
{
	*zero = false;
	uint8_t *buf = sb_buffer_data(buffer);
	uint32_t done = 0;
	while (done < size) {
		size_t len = sb_piece_size(sb_buffer_len(buffer), size - done);
		/* The caller may be wrong about this being stable. */
		enum sb_error error =
			sb_flash_read_unstable(flash, offset + done, buf, len);
		if (error != SB_OK) {
			return error == SB_ERROR_ECC ? SB_OK : error;
		}
		if (!sb_all_equal(buf, len, 0)) {
			return SB_OK;
		}
		done += (uint32_t)len;
	}
	*zero = true;
	return SB_OK;
}

enum sb_error sb_blank_is_blank(const struct sb_flash *flash, uint32_t offset,
				uint32_t size, const struct sb_buffer *buffer,
				bool *blank)
{
	*blank = true;
	if (size == 0) {
		return SB_OK;
	}
	uint8_t erased;
	if (sb_flash_erased_value(flash, &erased)) {
		/*
		 * A read may fail for flash that is erased, so it cannot show
		 * this.
		 */
		return sb_flash_looks_erased(flash, offset, size, blank);
	}
	return is_zero(flash, offset, size, buffer, blank);
}

enum sb_error sb_blank_check(const struct sb_flash *flash, uint32_t offset,
			     uint32_t size, const struct sb_buffer *buffer)
{
	bool blank;
	enum sb_error error =
		sb_blank_is_blank(flash, offset, size, buffer, &blank);
	if (error != SB_OK) {
		return error;
	}
	return blank ? SB_OK : SB_ERROR_NOT_ERASED;
}
