/* SPDX-License-Identifier: Apache-2.0 */

#include "boot.h"

#include "command.h"
#include "executor.h"
#include "front_end.h"
#include "image.h"
#include "pages.h"
#include "rollback.h"
#include "swap.h"
#include "table.h"
#include "upgrade.h"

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
	       error == SB_ERROR_IMAGE_BOUNDS || error == SB_ERROR_TOO_OLD;
}

/*
 * What a task did.  If it did something, this has the mark to write after it.
 * If not, something is wrong, and nothing has changed.
 */
struct outcome {
	bool is_done;
	enum sb_mark after;
};

/*
 * Run one sequence.  If there was a command to start the image, this sets
 * `started` to true, and `start` to where that is.
 */
static enum sb_error run(struct sb_flash *devices,
			 const struct sb_front_end *front_end,
			 enum sb_sequence sequence,
			 struct sb_executor *executor, struct sb_buffer *buffer,
			 struct sb_start *start, bool *started)
{
	*started = false;
	struct sb_commands commands;
	sb_front_end_commands(front_end, sequence, &commands);
	enum sb_error error = SB_OK;
	bool found = true;
	while (error == SB_OK && found && !*started) {
		const struct sb_image_view *image = sb_executor_image(executor);
		if (image == NULL) {
			return SB_ERROR_COMMAND_REFUSED;
		}
		bool matches = sb_executor_matched(executor) != NULL;
		struct sb_command command;
		error = sb_front_end_next(front_end, &commands, devices, image,
					  matches, buffer, &command, &found);
		if (error == SB_OK && found) {
			error = sb_executor_execute(executor, devices, &command,
						    buffer, start, started);
		}
	}
	return error;
}

/*
 * Authenticate the image in the primary slot, and check that the device allows
 * it.  The executor can then be used to start it.  Success has to be paired
 * with sb_executor_deinit() and sb_front_end_deinit().
 */
static enum sb_error check_primary(struct sb_flash *devices,
				   const struct sb_pages *pages,
				   enum sb_reading reading,
				   const struct sb_trusted *trusted,
				   struct sb_buffer *buffer,
				   struct sb_front_end *front_end,
				   struct sb_executor *executor,
				   struct sb_image_counter *counter)
{
	struct sb_image_view image;
	sb_image_view_init_primary(&image, pages, reading);
	enum sb_error error =
		sb_front_end_open(front_end, devices, &image, trusted->anchors,
				  trusted->count, buffer);
	if (error != SB_OK) {
		return error;
	}
	struct sb_content content = sb_front_end_content(front_end);
	sb_executor_init_for_primary(executor, &content, &image);
	struct sb_start start;
	bool started;
	error = run(devices, front_end, SB_SEQUENCE_VALIDATE, executor, buffer,
		    &start, &started);
	if (error == SB_OK && started) {
		error = SB_ERROR_COMMAND_REFUSED;
	}
	if (error == SB_OK) {
		error = sb_limits_check_start(&trusted->limits, front_end,
					      devices,
					      sb_executor_matched(executor),
					      counter);
	}
	if (error != SB_OK) {
		sb_executor_deinit(executor);
		sb_front_end_deinit(front_end);
	}
	return error;
}

/*
 * Authenticate the image in the primary slot, and find where to start it.  This
 * also gives its counter.
 */
static enum sb_error find_start(struct sb_flash *devices,
				const struct sb_pages *pages,
				enum sb_reading reading,
				const struct sb_trusted *trusted,
				struct sb_buffer *buffer,
				struct sb_start *start,
				struct sb_image_counter *counter)
{
	struct sb_front_end front_end;
	struct sb_executor executor;
	enum sb_error error = check_primary(devices, pages, reading, trusted,
					    buffer, &front_end, &executor,
					    counter);
	if (error != SB_OK) {
		return error;
	}
	struct sb_start found;
	bool started;
	error = run(devices, &front_end, SB_SEQUENCE_INVOKE, &executor, buffer,
		    &found, &started);
	if (error == SB_OK && !started) {
		error = SB_ERROR_COMMAND_REFUSED;
	}
	if (error == SB_OK) {
		*start = found;
	}
	sb_executor_deinit(&executor);
	sb_front_end_deinit(&front_end);
	return error;
}

/* Run the install sequence.  See swap(). */
static enum sb_error run_install(struct sb_flash *devices,
				 const struct sb_front_end *front_end,
				 struct sb_executor *executor,
				 struct sb_buffer *buffer, bool *is_done)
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
		*is_done = true;
		return SB_OK;
	}
	return is_wrong(error) && !sb_executor_has_written(executor) ? SB_OK :
								       error;
}

/*
 * Swap, if the image that this puts in the primary slot is authentic, and so is
 * everything else that the swap needs.  If something is wrong, `is_done` is
 * false, and nothing has changed.
 *
 * If this fails, the primary slot may have parts of both images.
 */
static enum sb_error swap(struct sb_flash *devices,
			  const struct sb_front_end *front_end,
			  const struct sb_image_view *image,
			  const struct sb_pending_swap *pending,
			  struct sb_buffer *buffer, bool *is_done)
{
	*is_done = false;
	struct sb_content content = sb_front_end_content(front_end);
	struct sb_executor executor;
	sb_executor_init_for_install(&executor, &content, image, pending);
	enum sb_error error =
		run_install(devices, front_end, &executor, buffer, is_done);
	sb_executor_deinit(&executor);
	return error;
}

/*
 * Do a swap that has a table.  `mark` is what to record before the next page
 * changes.  The result is as for swap().
 */
static enum sb_error resume_found(struct sb_flash *devices,
				  const struct sb_upgrade *upgrade,
				  struct sb_swap *found, enum sb_mark mark,
				  const struct sb_trusted *trusted,
				  struct sb_buffer *buffer, bool *is_done)
{
	*is_done = false;
	struct sb_image_view image;
	sb_swap_image(found, &image);
	struct sb_front_end front_end;
	enum sb_error error =
		sb_front_end_open(&front_end, devices, &image, trusted->anchors,
				  trusted->count, buffer);
	if (error != SB_OK) {
		return is_wrong(error) ? SB_OK : error;
	}
	/*
	 * The bootloader made the table from this.  If it says something else,
	 * the swap would not end with this image, or would read past the end of
	 * it.
	 */
	if (sb_front_end_size(&front_end) == sb_image_view_size(&image)) {
		struct sb_rollback_check check;
		sb_rollback_check_init_resume(&check, &front_end,
					      &trusted->limits);
		struct sb_pending_swap pending;
		sb_pending_swap_init_resume(&pending, upgrade, found, mark,
					    &check);
		error = swap(devices, &front_end, &image, &pending, buffer,
			     is_done);
		sb_pending_swap_deinit(&pending);
		sb_rollback_check_deinit(&check);
	}
	sb_front_end_deinit(&front_end);
	return error;
}

/* The same, given the table and the direction. */
static enum sb_error resume(struct sb_flash *devices,
			    const struct sb_upgrade *upgrade,
			    const struct sb_table *table,
			    enum sb_direction direction, enum sb_mark mark,
			    const struct sb_trusted *trusted,
			    struct sb_buffer *buffer, bool *is_done)
{
	struct sb_swap found;
	enum sb_error error =
		sb_swap_find(&found, devices, table, direction, buffer);
	if (error != SB_OK) {
		return error;
	}
	error = resume_found(devices, upgrade, &found, mark, trusted, buffer,
			     is_done);
	sb_swap_deinit(&found);
	return error;
}

/*
 * Open the table, if there is one that is valid.  If `found` is true, it has to
 * be paired with sb_table_deinit().
 */
static enum sb_error open_table(struct sb_table *table,
				const struct sb_flash *devices,
				const struct sb_layout *layout,
				struct sb_buffer *buffer, bool *found)
{
	enum sb_error error = sb_table_open(table, devices, layout, buffer);
	*found = error == SB_OK;
	return error == SB_ERROR_INVALID_TABLE ? SB_OK : error;
}

/*
 * Open the new image where the application put it.  If it cannot be accepted,
 * or does not fit, `accepted` is false.  If it is true, this has to be paired
 * with sb_front_end_deinit().
 */
static enum sb_error open_requested(struct sb_front_end *front_end,
				    const struct sb_flash *devices,
				    const struct sb_image_view *image,
				    const struct sb_trusted *trusted,
				    const struct sb_buffer *buffer,
				    bool *accepted)
{
	*accepted = false;
	enum sb_error error =
		sb_front_end_open(front_end, devices, image, trusted->anchors,
				  trusted->count, buffer);
	if (error != SB_OK) {
		return is_wrong(error) ? SB_OK : error;
	}
	if (!sb_pages_has_room_for(sb_image_view_pages(image),
				   sb_front_end_size(front_end))) {
		sb_front_end_deinit(front_end);
		return SB_OK;
	}
	*accepted = true;
	return SB_OK;
}

/* What a new swap needs to know of the old image. */
struct old {
	uint32_t size;
	struct sb_old_counter counter;
};

/*
 * Authenticate the old image.  If there is none that could be started, `found`
 * is false.  That one is lost, so one wrong read must not be enough for it.
 *
 * If it could be started, but what has to be known of it is wrong, this fails
 * with an error that is_wrong() includes.  Nothing else here does.
 */
static enum sb_error find_old(struct sb_flash *devices,
			      const struct sb_pages *pages,
			      const struct sb_trusted *trusted,
			      struct sb_buffer *buffer, struct old *old,
			      bool *found)
{
	*found = false;
	for (unsigned int i = 0; i < 2; i++) {
		struct sb_front_end front_end;
		struct sb_executor executor;
		struct sb_image_counter counter;
		enum sb_error error =
			check_primary(devices, pages, SB_READING_UNSTABLE,
				      trusted, buffer, &front_end, &executor,
				      &counter);
		if (error == SB_OK) {
			old->size = sb_front_end_size(&front_end);
			error = sb_old_counter_read(
				&old->counter, &front_end, devices,
				sb_executor_matched(&executor));
			*found = error == SB_OK;
			sb_executor_deinit(&executor);
			sb_front_end_deinit(&front_end);
			return error;
		}
		if (!is_wrong(error)) {
			return error;
		}
	}
	return SB_OK;
}

/*
 * Copy the new image over what the primary slot has.  There is then nothing to
 * go back to, so it is not tested.
 */
static enum sb_error replace(struct sb_flash *devices,
			     const struct sb_upgrade *upgrade,
			     const struct sb_front_end *front_end,
			     const struct sb_image_view *image,
			     const struct sb_trusted *trusted,
			     struct sb_buffer *buffer, struct outcome *outcome)
{
	struct sb_rollback_check check;
	sb_rollback_check_init_replace(&check, front_end, &trusted->limits);
	struct sb_pending_swap pending;
	sb_pending_swap_init_replace(&pending, upgrade,
				     sb_front_end_size(front_end), &check);
	outcome->after = SB_MARK_FINISHED;
	enum sb_error error = swap(devices, front_end, image, &pending, buffer,
				   &outcome->is_done);
	sb_pending_swap_deinit(&pending);
	sb_rollback_check_deinit(&check);
	return error;
}

/* Make the table, and swap. */
static enum sb_error prepare(struct sb_flash *devices,
			     const struct sb_layout *layout,
			     const struct sb_upgrade *upgrade,
			     const struct sb_front_end *front_end,
			     const struct sb_image_view *image,
			     const struct old *old,
			     const struct sb_trusted *trusted,
			     struct sb_buffer *buffer, struct outcome *outcome)
{
	struct sb_sizes sizes = {
		.old_image = old->size,
		.new_image = sb_front_end_size(front_end),
	};
	struct sb_rollback_check check;
	sb_rollback_check_init_new(&check, front_end, &trusted->limits,
				   &old->counter);
	struct sb_pending_swap pending;
	sb_pending_swap_init_prepare(&pending, upgrade, layout, &sizes, &check);
	outcome->after = SB_MARK_TESTING;
	enum sb_error error = swap(devices, front_end, image, &pending, buffer,
				   &outcome->is_done);
	sb_pending_swap_deinit(&pending);
	sb_rollback_check_deinit(&check);
	return error;
}

/* What became of an install that a table may show. */
enum resumed {
	/* Nothing shows that it had started. */
	RESUMED_NOTHING,
	/* It is complete. */
	RESUMED_ALL,
	/* It had started, and something is wrong with it. */
	RESUMED_WRONG,
	/* The same, but only the table says that it had started. */
	RESUMED_DOUBTFUL,
};

/* Resume an install that has this table, if it had started. */
static enum sb_error resume_table(struct sb_flash *devices,
				  const struct sb_upgrade *upgrade,
				  const struct sb_table *table,
				  const struct sb_trusted *trusted,
				  struct sb_buffer *buffer,
				  enum resumed *resumed)
{
	/*
	 * "Started" may only have been lost, as another mark was to replace it.
	 * The pages may then have been swapped, and the table can no longer be
	 * made from them.
	 */
	bool has_mark = sb_upgrade_has(upgrade, SB_MARK_STARTED);
	bool has_started = has_mark;
	if (!has_mark) {
		enum sb_error error = sb_swap_has_started(devices, table,
							  buffer, &has_started);
		if (error != SB_OK) {
			return error;
		}
	}
	if (!has_started) {
		*resumed = RESUMED_NOTHING;
		return SB_OK;
	}
	/*
	 * Without the mark, the table may only be left from before the old
	 * image was damaged, so a refusal can lead to a replace.  That loses
	 * the old image, so one wrong read must not be enough for it.
	 */
	unsigned int tries = has_mark ? 1 : 2;
	for (unsigned int i = 0; i < tries; i++) {
		bool is_done;
		enum sb_error error = resume(devices, upgrade, table,
					     SB_DIRECTION_INSTALL,
					     SB_MARK_STARTED, trusted, buffer,
					     &is_done);
		if (error != SB_OK) {
			return error;
		}
		if (is_done) {
			*resumed = RESUMED_ALL;
			return SB_OK;
		}
	}
	*resumed = has_mark ? RESUMED_WRONG : RESUMED_DOUBTFUL;
	return SB_OK;
}

/* Resume an install, if there is a table and it had started. */
static enum sb_error resume_install(struct sb_flash *devices,
				    const struct sb_layout *layout,
				    const struct sb_upgrade *upgrade,
				    const struct sb_trusted *trusted,
				    struct sb_buffer *buffer,
				    enum resumed *resumed)
{
	struct sb_table table;
	bool has_table;
	enum sb_error error =
		open_table(&table, devices, layout, buffer, &has_table);
	if (error != SB_OK) {
		return error;
	}
	if (!has_table) {
		/*
		 * The table is complete before "started" is written, so it was
		 * not lost to a power loss.
		 */
		*resumed = sb_upgrade_has(upgrade, SB_MARK_STARTED) ?
				   RESUMED_WRONG :
				   RESUMED_NOTHING;
		return SB_OK;
	}
	error = resume_table(devices, upgrade, &table, trusted, buffer,
			     resumed);
	sb_table_deinit(&table);
	return error;
}

/*
 * Install an image that was accepted, from the start.  `can_swap` is false if
 * the table was found to be wrong.
 */
static enum sb_error install_accepted(struct sb_flash *devices,
				      const struct sb_layout *layout,
				      const struct sb_pages *pages,
				      const struct sb_upgrade *upgrade,
				      const struct sb_front_end *front_end,
				      const struct sb_image_view *image,
				      const struct sb_trusted *trusted,
				      bool can_swap, struct sb_buffer *buffer,
				      struct outcome *outcome)
{
	struct old old;
	bool has_old;
	enum sb_error error =
		find_old(devices, pages, trusted, buffer, &old, &has_old);
	if (error != SB_OK) {
		/*
		 * If something is wrong, the old image could be started, so it
		 * is not replaced.  But what the new image has to be compared
		 * with is wrong.
		 */
		return is_wrong(error) ? SB_OK : error;
	}
	if (!has_old) {
		return replace(devices, upgrade, front_end, image, trusted,
			       buffer, outcome);
	}
	if (!can_swap) {
		/* The table is wrong, but there is an image to start. */
		return SB_OK;
	}
	return prepare(devices, layout, upgrade, front_end, image, &old,
		       trusted, buffer, outcome);
}

/*
 * Install the new image.  The old image is kept if it could be started.  If
 * not, the new one replaces it.
 */
static enum sb_error install(struct sb_flash *devices,
			     const struct sb_layout *layout,
			     const struct sb_pages *pages,
			     const struct sb_upgrade *upgrade,
			     const struct sb_trusted *trusted,
			     struct sb_buffer *buffer, struct outcome *outcome)
{
	enum resumed resumed = RESUMED_WRONG;
	enum sb_error error = resume_install(devices, layout, upgrade, trusted,
					     buffer, &resumed);
	if (error != SB_OK) {
		return error;
	}
	if (resumed == RESUMED_ALL) {
		outcome->is_done = true;
		outcome->after = SB_MARK_TESTING;
		return SB_OK;
	}
	if (resumed == RESUMED_WRONG) {
		return SB_OK;
	}

	struct sb_image_view image;
	sb_image_view_init_requested(&image, pages);
	struct sb_front_end front_end;
	bool accepted;
	error = open_requested(&front_end, devices, &image, trusted, buffer,
			       &accepted);
	if (error != SB_OK || !accepted) {
		return error;
	}
	error = install_accepted(devices, layout, pages, upgrade, &front_end,
				 &image, trusted, resumed == RESUMED_NOTHING,
				 buffer, outcome);
	sb_front_end_deinit(&front_end);
	return error;
}

/* Put the old image back. */
static enum sb_error revert(struct sb_flash *devices,
			    const struct sb_layout *layout,
			    const struct sb_upgrade *upgrade,
			    const struct sb_trusted *trusted,
			    struct sb_buffer *buffer, struct outcome *outcome)
{
	struct sb_table table;
	bool has_table;
	enum sb_error error =
		open_table(&table, devices, layout, buffer, &has_table);
	if (error != SB_OK || !has_table) {
		return error;
	}
	outcome->after = SB_MARK_FINISHED;
	error = resume(devices, upgrade, &table, SB_DIRECTION_REVERT,
		       SB_MARK_REVERT, trusted, buffer, &outcome->is_done);
	sb_table_deinit(&table);
	return error;
}

/* Go on with replacing an old image that could not be started. */
static enum sb_error resume_replace(struct sb_flash *devices,
				    const struct sb_pages *pages,
				    const struct sb_upgrade *upgrade,
				    const struct sb_trusted *trusted,
				    struct sb_buffer *buffer,
				    struct outcome *outcome)
{
	struct sb_image_view image;
	sb_image_view_init_requested(&image, pages);
	struct sb_front_end front_end;
	bool accepted;
	enum sb_error error = open_requested(&front_end, devices, &image,
					     trusted, buffer, &accepted);
	if (error != SB_OK || !accepted) {
		return error;
	}
	error = replace(devices, upgrade, &front_end, &image, trusted, buffer,
			outcome);
	sb_front_end_deinit(&front_end);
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

/*
 * What is known after everything that changes flash.  This is a plain value,
 * which may be copied, and needs no deinit.
 */
struct known {
	/* What is known about the primary slot. */
	enum sb_reading reading;
	/* Whether nothing but the marks had to be settled. */
	bool is_settled;
};

/* Do everything that changes flash, given the marks.  See upgrade(). */
static enum sb_error run_upgrade(struct sb_flash *devices,
				 const struct sb_layout *layout,
				 const struct sb_upgrade *upgrade,
				 const struct sb_pages *pages,
				 const struct sb_trusted *trusted,
				 struct sb_buffer *buffer,
				 struct known *known)
{
	struct outcome outcome = { .is_done = false };
	enum sb_direction direction;
	enum sb_error error = SB_OK;
	known->reading = SB_READING_STABLE;
	switch (sb_upgrade_task(upgrade, &direction)) {
	case SB_TASK_SETTLE:
		error = sb_upgrade_settle(upgrade, devices, buffer);
		known->is_settled = error == SB_OK;
		return error;
	case SB_TASK_SWAP:
		error = direction == SB_DIRECTION_INSTALL ?
				install(devices, layout, pages, upgrade,
					trusted, buffer, &outcome) :
				revert(devices, layout, upgrade, trusted,
				       buffer, &outcome);
		break;
	case SB_TASK_REPLACE:
		error = resume_replace(devices, pages, upgrade, trusted, buffer,
				       &outcome);
		break;
	}
	if (error != SB_OK) {
		return error;
	}
	if (outcome.is_done) {
		return sb_upgrade_write(upgrade, devices, outcome.after,
					buffer);
	}

	/*
	 * What the marks ask for is wrong, and nothing has changed yet.  If the
	 * primary slot has a good image, leave it alone, and the request is
	 * over.  If not, there is nothing to start, and nothing is written.
	 */
	struct sb_start start;
	struct sb_image_counter counter;
	known->reading = SB_READING_UNSTABLE;
	error = find_start(devices, pages, SB_READING_UNSTABLE, trusted, buffer,
			   &start, &counter);
	if (error != SB_OK) {
		return error;
	}
	return finish(devices, upgrade, buffer);
}

/*
 * Do everything that changes flash.  This sets `known` to what is known after
 * it, which means nothing if this fails.
 */
static enum sb_error upgrade(struct sb_flash *devices,
			     const struct sb_layout *layout,
			     const struct sb_pages *pages,
			     const struct sb_trusted *trusted,
			     struct sb_buffer *buffer,
			     struct known *known)
{
	struct sb_upgrade found;
	enum sb_error error = sb_upgrade_open(&found, devices, layout, buffer);
	if (error != SB_OK) {
		return error;
	}
	error = run_upgrade(devices, layout, &found, pages, trusted, buffer,
			    known);
	sb_upgrade_deinit(&found);
	return error;
}

enum sb_error sb_run_boot(struct sb_flash *devices,
			  const struct sb_layout *layout,
			  const struct sb_trusted *trusted,
			  struct sb_buffer *buffer, struct sb_start *start,
			  struct sb_image_counter *counter, bool *is_settled)
{
	/* If the caller ignores an error, there is nothing here to start. */
	sb_start_init(start, SIZE_MAX, UINT32_MAX);
	*is_settled = false;

	struct sb_pages pages;
	enum sb_error error =
		sb_pages_init_from_layout(&pages, layout);
	if (error != SB_OK) {
		return error;
	}
	/*
	 * Whatever goes wrong, there may still be a good image there.  It is
	 * not known what the failure left behind.
	 */
	const struct known unknown = { .reading = SB_READING_UNSTABLE,
				       .is_settled = false };
	struct known known = unknown;
	error = upgrade(devices, layout, &pages, trusted, buffer, &known);
	if (error != SB_ERROR_POWER_LOSS) {
		if (error != SB_OK) {
			known = unknown;
		}
		error = find_start(devices, &pages, known.reading, trusted,
				   buffer, start, counter);
		*is_settled = error == SB_OK && known.is_settled;
	}
	sb_pages_deinit(&pages);
	return error;
}

enum sb_error sb_read_counter_again(struct sb_flash *devices,
				    const struct sb_layout *layout,
				    const struct sb_trusted *trusted,
				    struct sb_buffer *buffer,
				    struct sb_image_counter *counter)
{
	struct sb_pages pages;
	enum sb_error error = sb_pages_init_from_layout(&pages, layout);
	if (error != SB_OK) {
		return error;
	}
	struct sb_front_end front_end;
	struct sb_executor executor;
	error = check_primary(devices, &pages, SB_READING_STABLE, trusted,
			      buffer, &front_end, &executor, counter);
	if (error == SB_OK) {
		sb_executor_deinit(&executor);
		sb_front_end_deinit(&front_end);
	}
	sb_pages_deinit(&pages);
	return error;
}
