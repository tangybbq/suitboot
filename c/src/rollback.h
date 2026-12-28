/* SPDX-License-Identifier: Apache-2.0 */

/*
 * Whether an image may be started, or put in the primary slot, which depends on
 * the level of rollback protection.  That is selected by which files in
 * c/src/rollback are built: none.c or comparison.c, both with
 * without_counter.c, or only counter.c.  This is the interface to them, other
 * than the entry point of the bootloader, which is sb_boot() or
 * sb_boot_with_counter().  docs/security.md describes the levels.
 */

#ifndef SB_SRC_ROLLBACK_H
#define SB_SRC_ROLLBACK_H

#include <stdint.h>

#include "front_end.h"
#include "image.h"
#include "suitboot/error.h"
#include "suitboot/flash.h"

/*
 * What the device allows.  This is a plain value, which refers to nothing.  It
 * may be copied, and needs no deinit.  Only counter.c uses it.
 */
struct sb_limits {
	/*
	 * What the counter of the device was when this boot started.  An image
	 * with a lower one is too old.
	 */
	uint64_t lowest;
	/* The largest value that the counter can store. */
	uint64_t highest;
};

/* The counter of an image that can be started.  This is a plain value too. */
struct sb_image_counter {
	/* This is 0 if the level does not need it. */
	uint64_t value;
};

/*
 * Fail if the image in the primary slot must not be started.  This is called
 * each time that it was authenticated, with its front end, and the image
 * itself, or NULL if that is not known to match.
 */
enum sb_error sb_limits_check_start(const struct sb_limits *limits,
				    const struct sb_front_end *front_end,
				    const struct sb_flash *devices,
				    const struct sb_image_view *matched,
				    struct sb_image_counter *counter);

/*
 * What else has to be known of the image in the primary slot for a new swap.
 * This is a plain value too.
 */
struct sb_old_counter {
	/* This is 0 if the level does not need it. */
	uint64_t value;
};

/* Read it.  The parameters are those of sb_limits_check_start(). */
enum sb_error sb_old_counter_read(struct sb_old_counter *counter,
				  const struct sb_front_end *front_end,
				  const struct sb_flash *devices,
				  const struct sb_image_view *matched);

/* What puts the image in the primary slot. */
enum sb_check_kind {
	/* A new swap, of two images that can be started. */
	SB_CHECK_NEW,
	/* A copy, as there is no old image that can be started. */
	SB_CHECK_REPLACE,
	/* A swap that has already started, or that puts the old image back. */
	SB_CHECK_RESUME,
};

/*
 * What an image is checked with before it is put in the primary slot.
 * Everything that can do that has one.  It refers to the front end, which has
 * to outlive it.  It may be copied.
 */
struct sb_rollback_check {
	enum sb_check_kind kind;
	/* The front end of the image, which gives its counter. */
	const struct sb_front_end *front_end;
	struct sb_limits limits;
	/* This is only for a new swap. */
	struct sb_old_counter old;
};

/* For each kind.  Each is paired with sb_rollback_check_deinit(). */
void sb_rollback_check_init_new(struct sb_rollback_check *check,
				const struct sb_front_end *front_end,
				const struct sb_limits *limits,
				const struct sb_old_counter *old);
void sb_rollback_check_init_replace(struct sb_rollback_check *check,
				    const struct sb_front_end *front_end,
				    const struct sb_limits *limits);
void sb_rollback_check_init_resume(struct sb_rollback_check *check,
				   const struct sb_front_end *front_end,
				   const struct sb_limits *limits);
void sb_rollback_check_deinit(struct sb_rollback_check *check);

/*
 * Fail if the image must not be put in the primary slot, given that image, once
 * it is known to match.  This is called before anything is written.
 */
enum sb_error sb_rollback_check_run(const struct sb_rollback_check *check,
				    const struct sb_flash *devices,
				    const struct sb_image_view *matched);

#endif
