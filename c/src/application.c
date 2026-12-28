/* SPDX-License-Identifier: Apache-2.0 */

#include "suitboot/application.h"

#include "blank.h"
#include "pages.h"
#include "upgrade.h"

static enum sb_error clean_up(const struct sb_upgrade *upgrade,
			      struct sb_flash *devices,
			      const struct sb_buffer *buffer)
{
	if (sb_upgrade_is_under_way(upgrade)) {
		return SB_ERROR_UPGRADE_IN_PROGRESS;
	}
	/* The bootloader did this, unless the device failed. */
	enum sb_error error = sb_upgrade_settle(upgrade, devices, buffer);
	if (error == SB_OK) {
		error = sb_upgrade_close(upgrade, devices, buffer);
	}
	if (error == SB_OK) {
		error = sb_upgrade_erase_all(upgrade, devices, buffer);
	}
	return error;
}

enum sb_error sb_clean_up(struct sb_flash *devices,
			  const struct sb_layout *layout,
			  struct sb_buffer *buffer)
{
	struct sb_upgrade upgrade;
	enum sb_error error =
		sb_upgrade_open(&upgrade, devices, layout, buffer);
	if (error != SB_OK) {
		return error;
	}
	error = clean_up(&upgrade, devices, buffer);
	sb_upgrade_deinit(&upgrade);
	return error;
}

/*
 * Check that the part of the trailer's page that the bootloader may need for
 * the end of the old image is blank.  It could not erase that without the
 * marks.
 */
static enum sb_error check_shared(const struct sb_flash *devices,
				  const struct sb_layout *layout,
				  const struct sb_buffer *buffer)
{
	struct sb_pages pages;
	enum sb_error error = sb_pages_init_from_layout(&pages, layout);
	if (error != SB_OK) {
		return error;
	}
	struct sb_page space;
	if (sb_pages_shared(&pages, &space)) {
		error = sb_blank_check(&devices[sb_page_device(&space)],
				       sb_page_offset(&space),
				       sb_page_len(&space), buffer);
	}
	sb_pages_deinit(&pages);
	return error;
}

static enum sb_error request(const struct sb_upgrade *upgrade,
			     struct sb_flash *devices,
			     const struct sb_layout *layout,
			     const struct sb_buffer *buffer)
{
	if (sb_upgrade_is_under_way(upgrade)) {
		return SB_ERROR_UPGRADE_IN_PROGRESS;
	}
	enum sb_error error = sb_upgrade_check_erased(upgrade, devices, buffer);
	if (error == SB_OK) {
		error = check_shared(devices, layout, buffer);
	}
	if (error == SB_OK) {
		error = sb_upgrade_write(upgrade, devices, SB_MARK_REQUESTED,
					 buffer);
	}
	return error;
}

enum sb_error sb_request(struct sb_flash *devices,
			 const struct sb_layout *layout,
			 struct sb_buffer *buffer)
{
	struct sb_upgrade upgrade;
	enum sb_error error =
		sb_upgrade_open(&upgrade, devices, layout, buffer);
	if (error != SB_OK) {
		return error;
	}
	error = request(&upgrade, devices, layout, buffer);
	sb_upgrade_deinit(&upgrade);
	return error;
}

static enum sb_error confirm(const struct sb_upgrade *upgrade,
			     struct sb_flash *devices,
			     const struct sb_buffer *buffer)
{
	if (sb_upgrade_is_over(upgrade) ||
	    !sb_upgrade_has(upgrade, SB_MARK_TESTING)) {
		return SB_OK;
	}
	enum sb_error error =
		sb_upgrade_write(upgrade, devices, SB_MARK_CONFIRMED, buffer);
	if (error != SB_OK) {
		return error;
	}
	return sb_upgrade_write(upgrade, devices, SB_MARK_FINISHED, buffer);
}

enum sb_error sb_confirm(struct sb_flash *devices,
			 const struct sb_layout *layout,
			 struct sb_buffer *buffer)
{
	struct sb_upgrade upgrade;
	enum sb_error error =
		sb_upgrade_open(&upgrade, devices, layout, buffer);
	if (error != SB_OK) {
		return error;
	}
	error = confirm(&upgrade, devices, buffer);
	sb_upgrade_deinit(&upgrade);
	return error;
}
