/* SPDX-License-Identifier: Apache-2.0 */

/* What the bootloader does. */

#ifndef SUITBOOT_BOOT_H
#define SUITBOOT_BOOT_H

#include <stddef.h>
#include <stdint.h>

#include "suitboot/buffer.h"
#include "suitboot/error.h"
#include "suitboot/flash.h"
#include "suitboot/layout.h"

/*
 * What an image is accepted by.  This depends on the image format, which is
 * selected by which file in c/src/front_end is built, and is defined in the
 * header with the same name in suitboot/front_end.
 */
struct sb_trust_anchor;

/*
 * Where to start an image that was authenticated in this boot.
 *
 * Only sb_boot() gives one, or sb_boot_with_counter() in suitboot/counter.h,
 * which there is instead of it if the device has a security counter.  So a
 * bootloader that starts nothing else never starts an image that was not
 * authenticated.  It no longer means anything once the primary slot has
 * changed.  It refers to nothing, so it may be copied, and needs no deinit.
 */
struct sb_start {
	size_t device;
	uint32_t offset;
};

/* The position of the device in the list of devices. */
size_t sb_start_device(const struct sb_start *start);

/*
 * Where the image starts in that device, as its metadata says.  This is after
 * any header.
 */
uint32_t sb_start_offset(const struct sb_start *start);

/*
 * Install, resume, finish or revert an upgrade, as the marks and the table in
 * the upgrade slot say, and then find where to start the image in the primary
 * slot.  docs/swap.md describes the first decision, and docs/security.md what
 * is done if an image is not accepted.  The devices are those that the layout
 * was initialized with.  psa_crypto_init() has to have succeeded before this
 * (see suitboot/hash.h).
 *
 * The image to start is always authenticated by one of the `count` anchors,
 * after the last write.  The caller must not start anything else.
 *
 * Before any page of an image changes, the one that the primary slot will end
 * up with is authenticated.  The table is then made from the pages of both
 * images, or if it was there already, they are compared with it.  If anything
 * is wrong, neither image changes, and the one in the primary slot is started
 * if it can be.
 *
 * An image that is being tested is reverted by the next call, unless
 * sb_confirm() comes first.
 *
 * This fails if there is nothing to start.  That is normally
 * SB_ERROR_NOT_AUTHENTICATED.  The next call tries again.  `start` is then set
 * to a device and an offset that cannot exist.
 *
 * With SB_ERROR_CRYPTO, the platform failed while it checked the image in the
 * primary slot.  If it only fails before that, nothing more is changed, and
 * the image in the primary slot is checked and started as usual.  The next
 * call goes on with the upgrade.
 */
enum sb_error sb_boot(struct sb_flash *devices, const struct sb_layout *layout,
		      const struct sb_trust_anchor *anchors, size_t count,
		      struct sb_buffer *buffer, struct sb_start *start);

#endif
