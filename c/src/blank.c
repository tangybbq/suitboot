/* SPDX-License-Identifier: Apache-2.0 */

#include "blank.h"

#include "buffer.h"
#include "pages.h"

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

enum sb_error sb_blank_check(const struct sb_flash *flash, uint32_t offset,
			     uint32_t size, const struct sb_buffer *buffer)
{
	uint8_t *buf = sb_buffer_data(buffer);
	uint8_t blank;
	if (!sb_flash_erased_value(flash, &blank)) {
		blank = 0;
	}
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
		if (!sb_all_equal(buf, len, blank)) {
			return SB_ERROR_NOT_ERASED;
		}
		done += (uint32_t)len;
	}
	return SB_OK;
}
