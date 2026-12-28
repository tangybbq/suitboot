/* SPDX-License-Identifier: Apache-2.0 */

/*
 * A new image has to have a higher security counter than the current one.
 *
 * This prevents mistakes, but not everything that someone who can write to the
 * upgrade slot can do.  See docs/security.md.
 */

#include "../rollback.h"

#include <stdbool.h>
#include <stddef.h>

enum sb_error sb_old_counter_read(struct sb_old_counter *counter,
				  const struct sb_front_end *front_end,
				  const struct sb_flash *devices,
				  const struct sb_image_view *matched)
{
	if (matched == NULL) {
		return SB_ERROR_COMMAND_REFUSED;
	}
	return sb_front_end_counter(front_end, devices, matched, true,
				    &counter->value);
}

enum sb_error sb_rollback_check_run(const struct sb_rollback_check *check,
				    const struct sb_flash *devices,
				    const struct sb_image_view *matched)
{
	/*
	 * There is nothing to compare the image with if it replaces one that
	 * cannot be started, if the swap has already started, or if it puts the
	 * old image back.
	 */
	if (check->kind != SB_CHECK_NEW) {
		return SB_OK;
	}
	/* In Rust, there is no check without one. */
	if (check->front_end == NULL) {
		return SB_ERROR_COMMAND_REFUSED;
	}
	uint64_t counter;
	enum sb_error error = sb_front_end_counter(check->front_end, devices,
						   matched, true, &counter);
	if (error != SB_OK) {
		return error;
	}
	return counter > check->old.value ? SB_OK : SB_ERROR_TOO_OLD;
}
