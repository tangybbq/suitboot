/* SPDX-License-Identifier: Apache-2.0 */

#include "suitboot/application.h"

#include "marks.h"
#include "suitboot/table.h"
#include "upgrade.h"

/* Write "closed" for the last upgrade, if there was one and it needs it. */
static enum sb_error close_last(struct sb_flash *devices,
				const struct sb_layout *layout,
				struct sb_buffer *buffer)
{
	struct sb_upgrade upgrade;
	enum sb_error error =
		sb_upgrade_open(&upgrade, devices, layout, buffer);
	if (error != SB_OK) {
		return error == SB_ERROR_INVALID_TABLE ? SB_OK : error;
	}
	error = sb_upgrade_is_under_way(&upgrade) ?
			SB_ERROR_UPGRADE_IN_PROGRESS :
			sb_upgrade_close(&upgrade, devices, buffer);
	sb_upgrade_deinit(&upgrade);
	return error;
}

enum sb_error sb_clean_up(struct sb_flash *devices,
			  const struct sb_layout *layout,
			  struct sb_buffer *buffer)
{
	enum sb_error error = close_last(devices, layout, buffer);
	if (error != SB_OK) {
		return error;
	}
	struct sb_marks marks;
	error = sb_marks_init(&marks, layout);
	if (error != SB_OK) {
		return error;
	}
	error = sb_marks_erase_all(&marks, devices, buffer);
	sb_marks_deinit(&marks);
	return error;
}

/* Check that no upgrade is under way. */
static enum sb_error check_idle(const struct sb_flash *devices,
				const struct sb_layout *layout,
				struct sb_buffer *buffer)
{
	struct sb_upgrade upgrade;
	enum sb_error error =
		sb_upgrade_open(&upgrade, devices, layout, buffer);
	if (error != SB_OK) {
		return error == SB_ERROR_INVALID_TABLE ? SB_OK : error;
	}
	bool under_way = sb_upgrade_is_under_way(&upgrade);
	sb_upgrade_deinit(&upgrade);
	return under_way ? SB_ERROR_UPGRADE_IN_PROGRESS : SB_OK;
}

/* Check that the place for the table and the marks is blank. */
static enum sb_error check_erased(const struct sb_flash *devices,
				  const struct sb_layout *layout,
				  const struct sb_buffer *buffer)
{
	struct sb_marks marks;
	enum sb_error error = sb_marks_init(&marks, layout);
	if (error != SB_OK) {
		return error;
	}
	error = sb_marks_check_erased(&marks, devices, buffer);
	sb_marks_deinit(&marks);
	return error;
}

enum sb_error sb_request(struct sb_flash *devices,
			 const struct sb_layout *layout, uint32_t count,
			 struct sb_buffer *buffer)
{
	enum sb_error error = check_idle(devices, layout, buffer);
	if (error == SB_OK) {
		error = check_erased(devices, layout, buffer);
	}
	if (error == SB_OK) {
		error = sb_table_write(devices, layout, count, buffer);
	}
	if (error != SB_OK) {
		return error;
	}

	/* This also checks what was written, before it is used. */
	struct sb_upgrade upgrade;
	error = sb_upgrade_open(&upgrade, devices, layout, buffer);
	if (error != SB_OK) {
		return error;
	}
	error = sb_upgrade_write(&upgrade, devices, SB_MARK_REQUESTED, buffer);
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
		return error == SB_ERROR_INVALID_TABLE ? SB_OK : error;
	}
	error = confirm(&upgrade, devices, buffer);
	sb_upgrade_deinit(&upgrade);
	return error;
}
