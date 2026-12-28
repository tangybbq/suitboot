/* SPDX-License-Identifier: Apache-2.0 */

/*
 * The security counter of the device, and the entry point of the bootloader
 * that uses it.
 *
 * This is for the level of rollback protection in c/src/rollback/counter.c.
 * sb_boot() does not exist in a library that is built with that, and what this
 * declares does not exist with any other level.  So a caller that is made for
 * another level does not link.
 */

#ifndef SUITBOOT_COUNTER_H
#define SUITBOOT_COUNTER_H

#include <stddef.h>
#include <stdint.h>

#include "suitboot/boot.h"
#include "suitboot/buffer.h"
#include "suitboot/error.h"
#include "suitboot/flash.h"
#include "suitboot/layout.h"

/*
 * A counter that can only go up, in storage that the application cannot lower,
 * such as fuses or a secure element.
 *
 * The platform fills this in, and has to keep the context valid for as long as
 * this is used.  The bootloader calls `read` and `highest` once in each boot,
 * and `raise` at most once, after everything else.  If an application can write
 * to the storage as well, the caller of the bootloader has to lock it before it
 * starts the image.
 */
struct sb_security_counter {
	void *context;
	/* Set `value` to the value of the counter. */
	enum sb_error (*read)(void *context, uint64_t *value);
	/*
	 * Raise the counter to `value`, returning once it is stored.  That is
	 * always higher than what `read` gave, and not above `highest`.
	 *
	 * If power is lost during this, the counter has to read as the old or
	 * the new value after that, and must not change again by itself.
	 */
	enum sb_error (*raise)(void *context, uint64_t value);
	/*
	 * The largest value that the counter can store.  This must never
	 * change.
	 */
	uint64_t (*highest)(void *context);
};

/* These describe the members. */
enum sb_error sb_security_counter_read(struct sb_security_counter *counter,
				       uint64_t *value);
enum sb_error sb_security_counter_raise(struct sb_security_counter *counter,
					uint64_t value);
uint64_t
sb_security_counter_highest(const struct sb_security_counter *counter);

/*
 * Do all that suitboot/boot.h describes for sb_boot(), with a counter in the
 * device.
 *
 * No image is started, or put in the primary slot, if its security counter is
 * lower than `counter` was when this was called.  A new image is not installed
 * either if its counter is above `highest`.  If the counter cannot be read,
 * this fails with the same error, and changes nothing.  If the image in the
 * primary slot is too old, this fails with SB_ERROR_TOO_OLD, unless there is a
 * new one to replace it.
 *
 * Once no upgrade is under way, this raises the counter to that of the image
 * that it gives.  Nothing can go back to an older one after that, so the image
 * is authenticated once more first, and has to have the same counter.  If any of
 * that fails, the image can be started all the same, so this succeeds, and sets
 * `counter_error` to the error.  The next call tries again.  Until that works,
 * older images are still allowed.
 *
 * `counter_error` is SB_ERROR_DEVICE if the counter of the image is above
 * `highest`.  It is not raised at all then, and never can be for this image.
 * It is SB_ERROR_NOT_AUTHENTICATED if the flash gave another counter when that
 * was checked again.
 * If there was nothing to raise, or if this fails, it is SB_OK.
 */
enum sb_error sb_boot_with_counter(struct sb_flash *devices,
				   const struct sb_layout *layout,
				   const struct sb_trust_anchor *anchors,
				   size_t count,
				   struct sb_security_counter *counter,
				   struct sb_buffer *buffer,
				   struct sb_start *start,
				   enum sb_error *counter_error);

#endif
