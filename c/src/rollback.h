/* SPDX-License-Identifier: Apache-2.0 */

/*
 * Whether a new image may replace the current one, which depends on the level of
 * rollback protection.  That is selected by which file in c/src/rollback is
 * built.  Exactly one of them has to be, and this is the interface to it.
 * docs/security.md describes the levels.
 *
 * A revert, a swap that is resumed, and a new image that replaces one that
 * cannot be started have no check.
 */

#ifndef SB_SRC_ROLLBACK_H
#define SB_SRC_ROLLBACK_H

#include <stdint.h>

#include "front_end.h"
#include "image.h"
#include "suitboot/error.h"
#include "suitboot/flash.h"

/*
 * What has to be known of the image in the primary slot.  This is a plain value,
 * which refers to nothing.  It may be copied, and needs no deinit.
 */
struct sb_old_counter {
	/* This is 0 if the level does not need it. */
	uint64_t value;
};

/*
 * Read it, given the front end of that image, and the image itself, or NULL if
 * that is not known to match.
 */
enum sb_error sb_old_counter_read(struct sb_old_counter *counter,
				  const struct sb_front_end *front_end,
				  const struct sb_flash *devices,
				  const struct sb_image_view *matched);

/*
 * What a new swap is checked with.  Every one of them has this.  It refers to
 * the front end, which has to outlive it.  It may be copied.
 */
struct sb_rollback_check {
	/*
	 * The front end of the new image, which gives its counter.  This is
	 * NULL if the level does not need it.
	 */
	const struct sb_front_end *front_end;
	struct sb_old_counter old;
};

void sb_rollback_check_init(struct sb_rollback_check *check,
			    const struct sb_front_end *front_end,
			    const struct sb_old_counter *old);
void sb_rollback_check_deinit(struct sb_rollback_check *check);

/*
 * Fail if the swap must not be done, given the new image, once that is known to
 * match.  This is called before anything is written.
 */
enum sb_error sb_rollback_check_run(const struct sb_rollback_check *check,
				    const struct sb_flash *devices,
				    const struct sb_image_view *matched);

#endif
