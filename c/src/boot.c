/* SPDX-License-Identifier: Apache-2.0 */

#include "suitboot/boot.h"

#include "command.h"
#include "executor.h"
#include "front_end.h"
#include "image.h"
#include "pages.h"
#include "swap.h"
#include "table.h"
#include "upgrade.h"

/* The trust anchors, and how many there are.  They belong to the caller. */
struct anchors {
	const struct sb_trust_anchor *list;
	size_t count;
};

/*
 * Whether an error shows that something is wrong with an image, its metadata or
 * the table.  It would be just as wrong at the next boot.  Any other error may
 * only be from the device, or from the crypto library.
 */
static bool is_wrong(enum sb_error error)
{
	return error == SB_ERROR_NOT_AUTHENTICATED ||
	       error == SB_ERROR_PAGE_MISMATCH ||
	       error == SB_ERROR_COMMAND_REFUSED ||
	       error == SB_ERROR_IMAGE_BOUNDS;
}

/*
 * Run one sequence.  If there was a command to start the image, this sets
 * `started` to true, and `start` to where that is.
 */
static enum sb_error run(struct sb_flash *devices,
			 const struct sb_front_end *front_end,
			 enum sb_sequence sequence,
			 struct sb_executor *executor,
			 const struct sb_buffer *buffer,
			 struct sb_start *start, bool *started)
{
	*started = false;
	struct sb_commands commands;
	sb_front_end_commands(front_end, sequence, &commands);
	enum sb_error error = SB_OK;
	bool found = true;
	while (error == SB_OK && found && !*started) {
		struct sb_command command;
		error = sb_front_end_next(front_end, &commands, devices,
					  sb_executor_matched(executor), buffer,
					  &command, &found);
		if (error == SB_OK && found) {
			error = sb_executor_execute(executor, devices, &command,
						    buffer, start, started);
		}
	}
	return error;
}

/* Authenticate an image that was accepted, and find where to start it. */
static enum sb_error validate_and_invoke(struct sb_flash *devices,
					 const struct sb_front_end *front_end,
					 struct sb_executor *executor,
					 const struct sb_buffer *buffer,
					 struct sb_start *start)
{
	struct sb_start found;
	bool started;
	enum sb_error error = run(devices, front_end, SB_SEQUENCE_VALIDATE,
				  executor, buffer, &found, &started);
	if (error != SB_OK) {
		return error;
	}
	if (started) {
		return SB_ERROR_COMMAND_REFUSED;
	}
	error = run(devices, front_end, SB_SEQUENCE_INVOKE, executor, buffer,
		    &found, &started);
	if (error != SB_OK) {
		return error;
	}
	if (!started) {
		return SB_ERROR_COMMAND_REFUSED;
	}
	*start = found;
	return SB_OK;
}

/* Authenticate the image in the primary slot, and find where to start it. */
static enum sb_error find_start(struct sb_flash *devices,
				const struct sb_pages *pages,
				enum sb_reading reading,
				const struct anchors *anchors,
				const struct sb_buffer *buffer,
				struct sb_start *start)
{
	struct sb_image_view image;
	sb_image_view_init_primary(&image, pages, reading);
	struct sb_front_end front_end;
	enum sb_error error =
		sb_front_end_open(&front_end, devices, &image, anchors->list,
				  anchors->count, buffer);
	if (error != SB_OK) {
		return error;
	}
	struct sb_content content = sb_front_end_content(&front_end);
	struct sb_executor executor;
	sb_executor_init_for_primary(&executor, &content, &image);
	error = validate_and_invoke(devices, &front_end, &executor, buffer,
				    start);
	sb_executor_deinit(&executor);
	sb_front_end_deinit(&front_end);
	return error;
}

/* Run the install sequence.  See install(). */
static enum sb_error run_install(struct sb_flash *devices,
				 const struct sb_front_end *front_end,
				 struct sb_executor *executor,
				 const struct sb_buffer *buffer,
				 bool *installed)
{
	struct sb_start start;
	bool started;
	enum sb_error error = run(devices, front_end, SB_SEQUENCE_INSTALL,
				  executor, buffer, &start, &started);
	if (error == SB_OK &&
	    (started || !sb_executor_has_swapped(executor))) {
		/* It has to do a swap, and cannot start the image. */
		error = SB_ERROR_COMMAND_REFUSED;
	}
	if (error == SB_OK) {
		*installed = true;
		return SB_OK;
	}
	return is_wrong(error) && !sb_executor_has_written(executor) ? SB_OK :
								       error;
}

/* Do a swap that was found, if its image is authentic.  See install(). */
static enum sb_error install_found(struct sb_flash *devices,
				   const struct sb_upgrade *upgrade,
				   struct sb_swap *swap, enum sb_image target,
				   enum sb_mark mark,
				   const struct anchors *anchors,
				   const struct sb_buffer *buffer,
				   bool *installed)
{
	struct sb_progress progress = sb_swap_progress(swap);
	struct sb_image_view image;
	sb_image_view_init_swapped(&image,
				   sb_table_pages(sb_upgrade_table(upgrade)),
				   target, &progress);
	struct sb_front_end front_end;
	enum sb_error error =
		sb_front_end_open(&front_end, devices, &image, anchors->list,
				  anchors->count, buffer);
	if (error != SB_OK) {
		return is_wrong(error) ? SB_OK : error;
	}
	struct sb_content content = sb_front_end_content(&front_end);
	struct sb_pending_swap pending;
	sb_pending_swap_init(&pending, upgrade, swap, mark);
	struct sb_executor executor;
	sb_executor_init_for_install(&executor, &content, &image, &pending);
	error = run_install(devices, &front_end, &executor, buffer, installed);
	sb_executor_deinit(&executor);
	sb_pending_swap_deinit(&pending);
	sb_front_end_deinit(&front_end);
	return error;
}

/*
 * Swap in one direction, if the image that this puts in the primary slot is
 * authentic and every page is what the table says.  If not, `installed` is
 * false, and nothing has changed.  `mark` is what to record before the first
 * page changes.
 *
 * If this fails, the primary slot may have parts of both images.
 */
static enum sb_error install(struct sb_flash *devices,
			     const struct sb_upgrade *upgrade,
			     enum sb_direction direction, enum sb_mark mark,
			     const struct anchors *anchors,
			     const struct sb_buffer *buffer, bool *installed)
{
	*installed = false;
	struct sb_swap swap;
	enum sb_error error = sb_swap_find(&swap, devices,
					   sb_upgrade_table(upgrade), direction,
					   buffer);
	if (error != SB_OK) {
		return error;
	}
	error = install_found(devices, upgrade, &swap,
			      sb_direction_target(direction), mark, anchors,
			      buffer, installed);
	sb_swap_deinit(&swap);
	return error;
}

/*
 * Record that nothing more is to be done, so that the application can clean up.
 * The image can be started whether or not that works.
 */
static enum sb_error finish(struct sb_flash *devices,
			    const struct sb_upgrade *upgrade,
			    const struct sb_buffer *buffer)
{
	enum sb_error error =
		sb_upgrade_write(upgrade, devices, SB_MARK_FINISHED, buffer);
	return error == SB_ERROR_POWER_LOSS ? error : SB_OK;
}

/* Do everything that changes flash, given what to do.  See upgrade(). */
static enum sb_error run_upgrade(struct sb_flash *devices,
				 const struct sb_upgrade *upgrade,
				 const struct sb_pages *pages,
				 const struct anchors *anchors,
				 const struct sb_buffer *buffer,
				 enum sb_reading *reading)
{
	enum sb_direction direction;
	if (sb_upgrade_task(upgrade, &direction) != SB_TASK_SWAP) {
		*reading = SB_READING_STABLE;
		return sb_upgrade_settle(upgrade, devices, buffer);
	}

	bool is_install = direction == SB_DIRECTION_INSTALL;
	enum sb_mark before = is_install ? SB_MARK_STARTED : SB_MARK_REVERT;
	enum sb_mark after = is_install ? SB_MARK_TESTING : SB_MARK_FINISHED;
	bool installed;
	enum sb_error error = install(devices, upgrade, direction, before,
				      anchors, buffer, &installed);
	if (error != SB_OK) {
		return error;
	}
	if (installed) {
		*reading = SB_READING_STABLE;
		return sb_upgrade_write(upgrade, devices, after, buffer);
	}

	/*
	 * What the marks ask for is wrong, and nothing has changed yet.  If the
	 * primary slot has a good image, leave it alone, and the request is
	 * over.  If not, there is nothing to start, and nothing is written.
	 */
	struct sb_start start;
	*reading = SB_READING_UNSTABLE;
	error = find_start(devices, pages, SB_READING_UNSTABLE, anchors, buffer,
			   &start);
	if (error != SB_OK) {
		return error;
	}
	return finish(devices, upgrade, buffer);
}

/*
 * Do everything that changes flash.  This sets `reading` to what is known about
 * the primary slot after it.
 */
static enum sb_error upgrade(struct sb_flash *devices,
			     const struct sb_layout *layout,
			     const struct sb_pages *pages,
			     const struct anchors *anchors,
			     struct sb_buffer *buffer,
			     enum sb_reading *reading)
{
	struct sb_upgrade found;
	enum sb_error error = sb_upgrade_open(&found, devices, layout, buffer);
	if (error == SB_ERROR_INVALID_TABLE) {
		*reading = SB_READING_STABLE;
		return SB_OK;
	}
	if (error != SB_OK) {
		return error;
	}
	error = run_upgrade(devices, &found, pages, anchors, buffer, reading);
	sb_upgrade_deinit(&found);
	return error;
}

enum sb_error sb_boot(struct sb_flash *devices, const struct sb_layout *layout,
		      const struct sb_trust_anchor *anchors, size_t count,
		      struct sb_buffer *buffer, struct sb_start *start)
{
	/* If the caller ignores an error, there is nothing here to start. */
	sb_start_init(start, SIZE_MAX, UINT32_MAX);

	struct sb_pages pages;
	enum sb_error error =
		sb_pages_init_from_layout(&pages, devices, layout);
	if (error != SB_OK) {
		return error;
	}
	const struct anchors trusted = { .list = anchors, .count = count };
	enum sb_reading reading = SB_READING_UNSTABLE;
	error = upgrade(devices, layout, &pages, &trusted, buffer, &reading);
	if (error != SB_ERROR_POWER_LOSS) {
		/*
		 * Whatever went wrong, there may still be a good image there.
		 * It is not known what the failure left behind.
		 */
		if (error != SB_OK) {
			reading = SB_READING_UNSTABLE;
		}
		error = find_start(devices, &pages, reading, &trusted, buffer,
				   start);
	}
	sb_pages_deinit(&pages);
	return error;
}
