/* SPDX-License-Identifier: Apache-2.0 */

#include "suitboot/layout.h"

void sb_slot_init(struct sb_slot *slot, size_t device, uint32_t offset,
		  uint32_t size)
{
	slot->device = device;
	slot->offset = offset;
	slot->size = size;
}

void sb_slot_deinit(struct sb_slot *slot)
{
	/* An empty slot is never valid, so this catches a later use. */
	slot->size = 0;
}

size_t sb_slot_device(const struct sb_slot *slot)
{
	return slot->device;
}

uint32_t sb_slot_offset(const struct sb_slot *slot)
{
	return slot->offset;
}

uint32_t sb_slot_size(const struct sb_slot *slot)
{
	return slot->size;
}

/* Check the slot against the devices, and give the one it is in. */
static enum sb_error slot_check(const struct sb_slot *slot,
				const struct sb_flash *devices, size_t count,
				const struct sb_flash **device)
{
	if (slot->device >= count) {
		return SB_ERROR_UNKNOWN_DEVICE;
	}
	const struct sb_flash *found = &devices[slot->device];
	uint32_t page_size = sb_flash_erase_size(found);
	if (page_size == 0 || slot->size == 0 ||
	    slot->offset % page_size != 0 || slot->size % page_size != 0) {
		return SB_ERROR_SLOT_ALIGNMENT;
	}
	/* Written so that it cannot overflow. */
	uint32_t device_size = sb_flash_size(found);
	if (slot->offset > device_size ||
	    slot->size > device_size - slot->offset) {
		return SB_ERROR_SLOT_BOUNDS;
	}
	*device = found;
	return SB_OK;
}

static bool slot_overlaps(const struct sb_slot *slot,
			  const struct sb_slot *other)
{
	/* The ends are within the devices, so they cannot overflow. */
	return slot->device == other->device &&
	       slot->offset < other->offset + other->size &&
	       other->offset < slot->offset + slot->size;
}

enum sb_error sb_layout_init(struct sb_layout *layout,
			     const struct sb_flash *devices, size_t count,
			     const struct sb_slot *primary,
			     const struct sb_slot *upgrade)
{
	const struct sb_flash *primary_device;
	enum sb_error error =
		slot_check(primary, devices, count, &primary_device);
	if (error != SB_OK) {
		return error;
	}
	const struct sb_flash *upgrade_device;
	error = slot_check(upgrade, devices, count, &upgrade_device);
	if (error != SB_OK) {
		return error;
	}
	if (sb_flash_erase_size(primary_device) !=
	    sb_flash_erase_size(upgrade_device)) {
		return SB_ERROR_ERASE_SIZE_MISMATCH;
	}
	if (slot_overlaps(primary, upgrade)) {
		return SB_ERROR_SLOT_OVERLAP;
	}
	layout->primary = *primary;
	layout->upgrade = *upgrade;
	layout->page_size = sb_flash_erase_size(primary_device);
	layout->primary_write_size = sb_flash_write_size(primary_device);
	layout->upgrade_write_size = sb_flash_write_size(upgrade_device);
	/* Only whether there is an erased value matters here. */
	uint8_t erased;
	layout->upgrade_needs_erase =
		sb_flash_erased_value(upgrade_device, &erased);
	return SB_OK;
}

void sb_layout_deinit(struct sb_layout *layout)
{
	sb_slot_deinit(&layout->upgrade);
	sb_slot_deinit(&layout->primary);
}

const struct sb_slot *sb_layout_primary(const struct sb_layout *layout)
{
	return &layout->primary;
}

const struct sb_slot *sb_layout_upgrade(const struct sb_layout *layout)
{
	return &layout->upgrade;
}

uint32_t sb_layout_page_size(const struct sb_layout *layout)
{
	return layout->page_size;
}

uint32_t sb_layout_primary_write_size(const struct sb_layout *layout)
{
	return layout->primary_write_size;
}

uint32_t sb_layout_upgrade_write_size(const struct sb_layout *layout)
{
	return layout->upgrade_write_size;
}

bool sb_layout_upgrade_needs_erase(const struct sb_layout *layout)
{
	return layout->upgrade_needs_erase;
}
