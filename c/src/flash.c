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
