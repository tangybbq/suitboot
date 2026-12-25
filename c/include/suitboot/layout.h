/* SPDX-License-Identifier: Apache-2.0 */

/* Where the two slots are. */

#ifndef SUITBOOT_LAYOUT_H
#define SUITBOOT_LAYOUT_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "suitboot/error.h"
#include "suitboot/flash.h"

/*
 * A range of one device that holds an image and, in the upgrade slot, a
 * trailer.  This is only a description, and a layout checks it against the
 * devices.  It refers to nothing, so it may be copied.
 */
struct sb_slot {
	size_t device;
	uint32_t offset;
	uint32_t size;
};

/*
 * Describe the `size` bytes at `offset` in a device, which is given by its
 * position in the list of devices.
 */
void sb_slot_init(struct sb_slot *slot, size_t device, uint32_t offset,
		  uint32_t size);
void sb_slot_deinit(struct sb_slot *slot);

/* The position of the device in the list of devices. */
size_t sb_slot_device(const struct sb_slot *slot);

/* Where the slot starts in its device. */
uint32_t sb_slot_offset(const struct sb_slot *slot);

/* The size of the slot in bytes. */
uint32_t sb_slot_size(const struct sb_slot *slot);

/*
 * The primary and upgrade slots, which are always valid together.
 *
 * Both slots are within their devices, are made up of whole pages of the
 * same size, and do not overlap.  The slots may differ in size, and the
 * devices in write size.
 *
 * This records what it needs to know about the devices, so it has to be used
 * with the same list of devices that it was created from.
 */
struct sb_layout {
	struct sb_slot primary;
	struct sb_slot upgrade;
	uint32_t page_size;
	uint32_t primary_write_size;
	uint32_t upgrade_write_size;
	bool upgrade_needs_erase;
};

/*
 * Check two slots against the `count` devices that hold them, and copy them
 * into the layout.
 */
enum sb_error sb_layout_init(struct sb_layout *layout,
			     const struct sb_flash *devices, size_t count,
			     const struct sb_slot *primary,
			     const struct sb_slot *upgrade);
void sb_layout_deinit(struct sb_layout *layout);

/* The slot that images run from. */
const struct sb_slot *sb_layout_primary(const struct sb_layout *layout);

/* The slot that new images are put in. */
const struct sb_slot *sb_layout_upgrade(const struct sb_layout *layout);

/* The size in bytes of the unit that is erased and copied. */
uint32_t sb_layout_page_size(const struct sb_layout *layout);

/* The write size of the device with the primary slot. */
uint32_t sb_layout_primary_write_size(const struct sb_layout *layout);

/* The write size of the device with the upgrade slot. */
uint32_t sb_layout_upgrade_write_size(const struct sb_layout *layout);

/* Whether the device with the upgrade slot needs to be erased. */
bool sb_layout_upgrade_needs_erase(const struct sb_layout *layout);

#endif
