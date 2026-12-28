/* SPDX-License-Identifier: Apache-2.0 */

#include "suitboot/flash.h"

uint32_t sb_flash_size(const struct sb_flash *flash)
{
	return flash->size(flash->context);
}

uint32_t sb_flash_erase_size(const struct sb_flash *flash)
{
	return flash->erase_size(flash->context);
}

uint32_t sb_flash_write_size(const struct sb_flash *flash)
{
	return flash->write_size(flash->context);
}

bool sb_flash_erased_value(const struct sb_flash *flash, uint8_t *value)
{
	return flash->erased_value(flash->context, value);
}

bool sb_flash_has_ecc(const struct sb_flash *flash)
{
	return flash->has_ecc(flash->context);
}

bool sb_flash_can_read_erased(const struct sb_flash *flash)
{
	return flash->can_read_erased(flash->context);
}

enum sb_error sb_flash_read(const struct sb_flash *flash, uint32_t offset,
			    uint8_t *buf, size_t len)
{
	return flash->read(flash->context, offset, buf, len);
}

enum sb_error sb_flash_read_unstable(const struct sb_flash *flash,
				     uint32_t offset, uint8_t *buf, size_t len)
{
	return flash->read_unstable(flash->context, offset, buf, len);
}

/* Compare a range with the erased value, for a device without its own check. */
static enum sb_error compare_erased(const struct sb_flash *flash,
				    uint32_t offset, uint32_t len, bool *erased)
{
	uint8_t value;
	if (!sb_flash_can_read_erased(flash) ||
	    !sb_flash_erased_value(flash, &value)) {
		return SB_ERROR_DEVICE;
	}
	*erased = false;
	uint8_t buf[32];
	uint32_t done = 0;
	while (done < len) {
		uint32_t left = len - done;
		size_t piece = left < sizeof(buf) ? left : sizeof(buf);
		enum sb_error error = sb_flash_read_unstable(
			flash, offset + done, buf, piece);
		if (error != SB_OK) {
			return error == SB_ERROR_ECC ? SB_OK : error;
		}
		for (size_t i = 0; i < piece; i++) {
			if (buf[i] != value) {
				return SB_OK;
			}
		}
		done += (uint32_t)piece;
	}
	*erased = true;
	return SB_OK;
}

enum sb_error sb_flash_looks_erased(const struct sb_flash *flash,
				    uint32_t offset, uint32_t len, bool *erased)
{
	if (flash->looks_erased == NULL) {
		return compare_erased(flash, offset, len, erased);
	}
	return flash->looks_erased(flash->context, offset, len, erased);
}

enum sb_error sb_flash_write(struct sb_flash *flash, uint32_t offset,
			     const uint8_t *data, size_t len)
{
	return flash->write(flash->context, offset, data, len);
}

enum sb_error sb_flash_erase(struct sb_flash *flash, uint32_t offset,
			     uint32_t len)
{
	return flash->erase(flash->context, offset, len);
}
