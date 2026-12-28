/* SPDX-License-Identifier: Apache-2.0 */

/*
 * Runs the commands that a front end gives.
 *
 * They come from metadata that is authenticated, but that is all that is known
 * about it.  What has to be true before an image is swapped or started is
 * checked here, so metadata that leaves out a check is refused.
 */

#ifndef SB_SRC_EXECUTOR_H
#define SB_SRC_EXECUTOR_H

#include <stdbool.h>
#include <stdint.h>

#include "command.h"
#include "front_end.h"
#include "image.h"
#include "marks.h"
#include "rollback.h"
#include "suitboot/boot.h"
#include "suitboot/buffer.h"
#include "suitboot/error.h"
#include "suitboot/flash.h"
#include "suitboot/layout.h"
#include "swap.h"
#include "upgrade.h"

/* Say where to start an image.  This is only for what the bootloader gives. */
void sb_start_init(struct sb_start *start, size_t device, uint32_t offset);

/* How to begin a swap. */
enum sb_begin {
	/*
	 * Make the table, from two images that have not changed, and have these
	 * sizes.
	 */
	SB_BEGIN_PREPARE,
	/* Only copy the new image.  There is no old one to keep. */
	SB_BEGIN_REPLACE,
	/* Go on from what the table shows. */
	SB_BEGIN_RESUME,
};

/*
 * A swap that a command can do, and what goes with it.  It refers to the
 * upgrade, to the check, and to the layout or the swap that it was given, which
 * have to outlive it.
 */
struct sb_pending_swap {
	const struct sb_upgrade *upgrade;
	enum sb_begin begin;
	/* This says whether the image may be put in the primary slot. */
	const struct sb_rollback_check *check;
	union {
		struct {
			const struct sb_layout *layout;
			struct sb_sizes sizes;
		} prepare;
		struct {
			/* The size of the new image in bytes. */
			uint32_t size;
		} replace;
		struct {
			struct sb_swap *swap;
			/* What to record before the next page changes. */
			enum sb_mark mark;
		} resume;
	};
};

/* For each way to begin.  Each is paired with sb_pending_swap_deinit(). */
void sb_pending_swap_init_prepare(struct sb_pending_swap *pending,
				  const struct sb_upgrade *upgrade,
				  const struct sb_layout *layout,
				  const struct sb_sizes *sizes,
				  const struct sb_rollback_check *check);
void sb_pending_swap_init_replace(struct sb_pending_swap *pending,
				  const struct sb_upgrade *upgrade,
				  uint32_t size,
				  const struct sb_rollback_check *check);
void sb_pending_swap_init_resume(struct sb_pending_swap *pending,
				 const struct sb_upgrade *upgrade,
				 struct sb_swap *swap, enum sb_mark mark,
				 const struct sb_rollback_check *check);
void sb_pending_swap_deinit(struct sb_pending_swap *pending);

/* What is known about one component.  This is part of `struct sb_executor`. */
struct sb_component {
	/* Whether there is an image that a command may use. */
	bool has_image;
	struct sb_image_view image;
	struct sb_parameters parameters;
	/*
	 * Whether the content was found to match the parameters, and nothing
	 * has been written to it since.
	 */
	bool matches;
};

/* The components that the commands are for. */
enum sb_selected {
	/* None has been set yet. */
	SB_SELECTED_NOTHING,
	SB_SELECTED_ONE,
	SB_SELECTED_ALL,
};

/*
 * The state that the commands work on.  It refers to the pages of the images,
 * and to the pending swap, which have to outlive it.  It copies the images
 * themselves.
 */
struct sb_executor {
	/* Where the parts of the image are, whichever component it is in. */
	struct sb_content content;
	struct sb_component components[SB_COMPONENTS];
	enum sb_selected selected;
	/* If one is selected: which.  It always exists. */
	uint32_t current;
	/* This is NULL if there is none, or once it was used. */
	const struct sb_pending_swap *pending;
	/*
	 * Whether anything in flash may have changed that another boot could go
	 * on from.
	 */
	bool has_written;
	bool has_swapped;
};

/* For the image in the primary slot, which can be checked and started. */
void sb_executor_init_for_primary(struct sb_executor *executor,
				  const struct sb_content *content,
				  const struct sb_image_view *image);

/*
 * For an image that is to be installed.  Until it is, there is nothing to check
 * in the primary slot, which may have parts of both images.
 */
void sb_executor_init_for_install(struct sb_executor *executor,
				  const struct sb_content *content,
				  const struct sb_image_view *image,
				  const struct sb_pending_swap *pending);
void sb_executor_deinit(struct sb_executor *executor);

/*
 * Whether anything in flash may have changed that another boot could go on
 * from.
 */
bool sb_executor_has_written(const struct sb_executor *executor);

/* Whether the image was installed. */
bool sb_executor_has_swapped(const struct sb_executor *executor);

/*
 * The image that the commands are about, wherever it is now.  Only one
 * component has it: before a swap that is the one to install, and after it the
 * primary slot.  This is NULL if a swap failed.  It is only valid until the
 * next command.
 */
const struct sb_image_view *
sb_executor_image(const struct sb_executor *executor);

/*
 * The image of the current component, or NULL if it is not known to match.  If
 * all of them are selected, none counts.  It is only valid until the next
 * command.
 */
const struct sb_image_view *
sb_executor_matched(const struct sb_executor *executor);

/*
 * Run one command.  If this was the command to start the image, it sets
 * `started` to true, and `start` to where that is.  It has to be the last one.
 * If not, or if this fails, `started` is false and `start` is left alone.
 *
 * If this fails, no other command may be run.
 */
enum sb_error sb_executor_execute(struct sb_executor *executor,
				  struct sb_flash *devices,
				  const struct sb_command *command,
				  struct sb_buffer *buffer,
				  struct sb_start *start, bool *started);

#endif
