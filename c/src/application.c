/* SPDX-License-Identifier: Apache-2.0 */

#include "suitboot/application.h"

#include "blank.h"
#include "operations.h"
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

static enum sb_error check_page_blank(const struct sb_flash *devices,
				      const struct sb_page *page,
				      const struct sb_buffer *buffer)
{
	return sb_blank_check(&devices[sb_page_device(page)],
			      sb_page_offset(page), sb_page_len(page), buffer);
}

/*
 * Check what the bootloader needs to be blank of the pages before the trailer.
 * That is what the largest images could use of them.
 */
static enum sb_error check_last_pages(const struct sb_flash *devices,
				      const struct sb_layout *layout,
				      const struct sb_buffer *buffer)
{
	struct sb_pages pages;
	enum sb_error error =
		sb_pages_init_from_layout(&pages, devices, layout);
	if (error != SB_OK) {
		return error;
	}
	uint32_t count = sb_pages_largest_count(&pages);
	struct sb_page source;
	struct sb_page copy;
	sb_operations_first_copy(&pages, count, &source, &copy);
	if (sb_pages_is_shared(&pages, &copy)) {
		error = check_page_blank(devices, &copy, buffer);
		if (error == SB_OK) {
			struct sb_page rest =
				sb_pages_rest_of_last(&pages, count);
			error = check_page_blank(devices, &rest, buffer);
		}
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
		error = check_last_pages(devices, layout, buffer);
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
