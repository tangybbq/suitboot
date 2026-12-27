/* SPDX-License-Identifier: Apache-2.0 */

#include "blank.h"

#include "buffer.h"
#include "pages.h"

bool sb_blank_is_value(const struct sb_flash *flash, const uint8_t *data,
		       size_t len)
{
	uint8_t blank;
	if (!sb_flash_erased_value(flash, &blank)) {
		blank = 0;
	}
	return sb_all_equal(data, len, blank);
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

enum sb_error sb_blank_is_blank(const struct sb_flash *flash, uint32_t offset,
				uint32_t size, const struct sb_buffer *buffer,
				bool *blank)
{
	enum sb_error error = sb_blank_check(flash, offset, size, buffer);
	*blank = error == SB_OK;
	return error == SB_ERROR_NOT_ERASED ? SB_OK : error;
}

enum sb_error sb_blank_check(const struct sb_flash *flash, uint32_t offset,
			     uint32_t size, const struct sb_buffer *buffer)
{
	uint8_t *buf = sb_buffer_data(buffer);
	uint32_t done = 0;
	while (done < size) {
		size_t len = sb_piece_size(sb_buffer_len(buffer), size - done);
		/* The caller may be wrong about this being stable. */
		enum sb_error error =
			sb_flash_read_unstable(flash, offset + done, buf, len);
		if (error != SB_OK) {
			return error == SB_ERROR_ECC ? SB_ERROR_NOT_ERASED :
						       error;
		}
		if (!sb_blank_is_value(flash, buf, len)) {
			return SB_ERROR_NOT_ERASED;
		}
		done += (uint32_t)len;
	}
	return SB_OK;
}
