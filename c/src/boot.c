/* SPDX-License-Identifier: Apache-2.0 */

#include "suitboot/boot.h"

#include "suitboot/swap.h"
#include "upgrade.h"

/*
 * Swap in one direction, between a mark that makes the decision firm and one
 * that shows that it was carried out.
 */
static enum sb_error run_swap(const struct sb_upgrade *upgrade,
			      struct sb_flash *devices, enum sb_mark before,
			      enum sb_direction direction, enum sb_mark after,
			      struct sb_buffer *buffer)
{
	enum sb_error error =
		sb_upgrade_write(upgrade, devices, before, buffer);
	if (error == SB_OK) {
		error = sb_swap(devices, sb_upgrade_table(upgrade), direction,
				buffer);
	}
	if (error == SB_OK) {
		error = sb_upgrade_write(upgrade, devices, after, buffer);
	}
	return error;
}

/* Do what the marks say. */
static enum sb_error run(const struct sb_upgrade *upgrade,
			 struct sb_flash *devices, struct sb_buffer *buffer)
{
	bool confirmed = sb_upgrade_has(upgrade, SB_MARK_CONFIRMED);
	if (sb_upgrade_has(upgrade, SB_MARK_CLOSED)) {
		/* "Finished" may be partly erased, so leave it alone. */
		return SB_OK;
	}
	if (sb_upgrade_has(upgrade, SB_MARK_FINISHED)) {
		return sb_upgrade_complete(upgrade, devices, SB_MARK_FINISHED,
					   buffer);
	}
	if (sb_upgrade_has(upgrade, SB_MARK_REVERT) ||
	    (sb_upgrade_has(upgrade, SB_MARK_TESTING) && !confirmed)) {
		return run_swap(upgrade, devices, SB_MARK_REVERT,
				SB_DIRECTION_REVERT, SB_MARK_FINISHED, buffer);
	}
	if (confirmed) {
		enum sb_error error = sb_upgrade_complete(
			upgrade, devices, SB_MARK_CONFIRMED, buffer);
		if (error != SB_OK) {
			return error;
		}
		return sb_upgrade_write(upgrade, devices, SB_MARK_FINISHED,
					buffer);
	}
	if (sb_upgrade_has(upgrade, SB_MARK_STARTED) ||
	    sb_upgrade_has(upgrade, SB_MARK_REQUESTED)) {
		return run_swap(upgrade, devices, SB_MARK_STARTED,
				SB_DIRECTION_INSTALL, SB_MARK_TESTING, buffer);
	}
	/* The request was not completed. */
	return SB_OK;
}

enum sb_error sb_boot(struct sb_flash *devices, const struct sb_layout *layout,
		      struct sb_buffer *buffer)
{
	struct sb_upgrade upgrade;
	enum sb_error error =
		sb_upgrade_open(&upgrade, devices, layout, buffer);
	if (error != SB_OK) {
		return error == SB_ERROR_INVALID_TABLE ? SB_OK : error;
	}
	error = run(&upgrade, devices, buffer);
	sb_upgrade_deinit(&upgrade);
	return error;
}
