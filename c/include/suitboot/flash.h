/* SPDX-License-Identifier: Apache-2.0 */

/* The interface to a flash device. */

#ifndef SUITBOOT_FLASH_H
#define SUITBOOT_FLASH_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "suitboot/error.h"

/*
 * A flash device.
 *
 * The driver for a device fills this in, and has to keep the context valid
 * for as long as this is used.  Everything else uses the functions below,
 * which describe the members.
 *
 * These constraints apply to every device.  Breaking one is a bug in the
 * caller, and has no error of its own:
 *
 * - The write size divides the erase size, or is equal to it.  A part with
 *   sectors of varying sizes is presented as uniform, with the size of its
 *   largest sector.
 * - Writes are aligned to the write size, and erases to the erase size, in
 *   both offset and length.  Reads need no alignment.
 * - Every operation is within the device.
 * - A location is erased before it is written.  Some devices allow the same
 *   data to be written again without an erase, a limited number of times.
 *   Different data is never allowed.
 *
 * Some memory, such as MRAM and RRAM, needs no erase, which is shown by
 * sb_flash_erased_value().  Its erase size is only the unit that it is
 * managed in.  The last constraint does not apply: any data can be written
 * over any other, any number of times.
 *
 * A write or erase that was interrupted leaves its whole range unstable.  It
 * may read as anything, including the right data, and may read differently
 * after the next reset.  It stays unstable until an erase of it completes
 * or, where the device allows it, until an interrupted write is repeated
 * with the same data and completes.  After an interrupted erase, only
 * another erase is allowed.  On memory that needs no erase, any write that
 * completes makes its range stable, and an erase does not.
 */
struct sb_flash {
	void *context;
	uint32_t (*size)(void *context);
	uint32_t (*erase_size)(void *context);
	uint32_t (*write_size)(void *context);
	bool (*erased_value)(void *context, uint8_t *value);
	bool (*has_ecc)(void *context);
	enum sb_error (*read)(void *context, uint32_t offset, uint8_t *buf,
			      size_t len);
	enum sb_error (*read_unstable)(void *context, uint32_t offset,
				       uint8_t *buf, size_t len);
	enum sb_error (*write)(void *context, uint32_t offset,
			       const uint8_t *data, size_t len);
	enum sb_error (*erase)(void *context, uint32_t offset, uint32_t len);
};

/* The size of the device in bytes, a multiple of the erase size. */
uint32_t sb_flash_size(const struct sb_flash *flash);

/* The size in bytes of the unit that is erased. */
uint32_t sb_flash_erase_size(const struct sb_flash *flash);

/* The size in bytes of the smallest unit that can be written. */
uint32_t sb_flash_write_size(const struct sb_flash *flash);

/*
 * Whether the device needs to be erased.  If so, this sets `value` to the
 * value of every byte after an erase.  If not, it leaves `value` alone, and
 * erasing the device does nothing, so there is no such thing as a blank page.
 */
bool sb_flash_erased_value(const struct sb_flash *flash, uint8_t *value);

/*
 * Whether the part has ECC.  With ECC, a unit that was written with the
 * erased value is not the same as one that is erased, so blank pages are
 * handled differently.
 */
bool sb_flash_has_ecc(const struct sb_flash *flash);

/*
 * Read data that the caller claims is stable.  Use sb_flash_read_unstable()
 * for anything that may have been interrupted while it was written or
 * erased.  If this fails, the contents of `buf` are unspecified.
 */
enum sb_error sb_flash_read(const struct sb_flash *flash, uint32_t offset,
			    uint8_t *buf, size_t len);

/*
 * Read data that may have been interrupted while it was written or erased.
 * The caller accepts that the data may be wrong, that it may differ after
 * the next reset, and that the read may fail with SB_ERROR_ECC.  There
 * should be very few uses of this.  If it fails, the contents of `buf` are
 * unspecified.
 */
enum sb_error sb_flash_read_unstable(const struct sb_flash *flash,
				     uint32_t offset, uint8_t *buf,
				     size_t len);

/*
 * Write `data`, returning once the write has completed.  Recovery takes the
 * start of one operation as evidence that the one before it completed, so a
 * driver must not buffer or reorder them.
 */
enum sb_error sb_flash_write(struct sb_flash *flash, uint32_t offset,
			     const uint8_t *data, size_t len);

/*
 * Erase `len` bytes, returning once the erase has completed.  This does
 * nothing if the device needs no erase, but has the same constraints.  As
 * with sb_flash_write(), this must not be buffered or reordered.
 */
enum sb_error sb_flash_erase(struct sb_flash *flash, uint32_t offset,
			     uint32_t len);

#endif
