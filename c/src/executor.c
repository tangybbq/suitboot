/* SPDX-License-Identifier: Apache-2.0 */

#include "executor.h"

#include "prepare.h"
#include "replace.h"

void sb_start_init(struct sb_start *start, size_t device, uint32_t offset)
{
	start->device = device;
	start->offset = offset;
}

size_t sb_start_device(const struct sb_start *start)
{
	return start->device;
}

uint32_t sb_start_offset(const struct sb_start *start)
{
	return start->offset;
}

void sb_pending_swap_init_prepare(struct sb_pending_swap *pending,
				  const struct sb_upgrade *upgrade,
				  const struct sb_layout *layout,
				  const struct sb_sizes *sizes,
				  const struct sb_rollback_check *check)
{
	pending->upgrade = upgrade;
	pending->begin = SB_BEGIN_PREPARE;
	pending->prepare.layout = layout;
	pending->prepare.sizes = *sizes;
	pending->check = check;
}

void sb_pending_swap_init_replace(struct sb_pending_swap *pending,
				  const struct sb_upgrade *upgrade,
				  uint32_t size,
				  const struct sb_rollback_check *check)
{
	pending->upgrade = upgrade;
	pending->begin = SB_BEGIN_REPLACE;
	pending->replace.size = size;
	pending->check = check;
}

void sb_pending_swap_init_resume(struct sb_pending_swap *pending,
				 const struct sb_upgrade *upgrade,
				 struct sb_swap *swap, enum sb_mark mark,
				 const struct sb_rollback_check *check)
{
	pending->upgrade = upgrade;
	pending->begin = SB_BEGIN_RESUME;
	pending->resume.swap = swap;
	pending->resume.mark = mark;
	pending->check = check;
}

void sb_pending_swap_deinit(struct sb_pending_swap *pending)
{
	pending->upgrade = NULL;
}

/* Start with everything else false, as nothing is known yet. */
static void init(struct sb_executor *executor, const struct sb_content *content)
{
	*executor = (struct sb_executor){ .content = *content };
}

static void set_image(struct sb_executor *executor, uint32_t index,
		      const struct sb_image_view *image)
{
	executor->components[index].has_image = true;
	executor->components[index].image = *image;
}

void sb_executor_init_for_primary(struct sb_executor *executor,
				  const struct sb_content *content,
				  const struct sb_image_view *image)
{
	init(executor, content);
	set_image(executor, SB_COMPONENT_PRIMARY, image);
}

void sb_executor_init_for_install(struct sb_executor *executor,
				  const struct sb_content *content,
				  const struct sb_image_view *image,
				  const struct sb_pending_swap *pending)
{
	init(executor, content);
	set_image(executor, SB_COMPONENT_UPGRADE, image);
	executor->pending = pending;
}

void sb_executor_deinit(struct sb_executor *executor)
{
	executor->selected = SB_SELECTED_NOTHING;
	executor->pending = NULL;
}

bool sb_executor_has_written(const struct sb_executor *executor)
{
	return executor->has_written;
}

bool sb_executor_has_swapped(const struct sb_executor *executor)
{
	return executor->has_swapped;
}

const struct sb_image_view *
sb_executor_image(const struct sb_executor *executor)
{
	for (uint32_t i = 0; i < SB_COMPONENTS; i++) {
		if (executor->components[i].has_image) {
			return &executor->components[i].image;
		}
	}
	return NULL;
}

const struct sb_image_view *
sb_executor_matched(const struct sb_executor *executor)
{
	if (executor->selected != SB_SELECTED_ONE) {
		return NULL;
	}
	const struct sb_component *component =
		&executor->components[executor->current];
	return component->has_image && component->matches ? &component->image :
							    NULL;
}

/* The current component, or NULL if there is not exactly one. */
static struct sb_component *find_current(struct sb_executor *executor)
{
	return executor->selected == SB_SELECTED_ONE ?
		       &executor->components[executor->current] :
		       NULL;
}

/* Whether this component is the current one, and the only one. */
static bool is_current(const struct sb_executor *executor, uint32_t index)
{
	return executor->selected == SB_SELECTED_ONE &&
	       executor->current == index;
}

static enum sb_error set_component_index(struct sb_executor *executor,
					 uint32_t index)
{
	if (index >= SB_COMPONENTS) {
		return SB_ERROR_COMMAND_REFUSED;
	}
	executor->selected = SB_SELECTED_ONE;
	executor->current = index;
	return SB_OK;
}

static enum sb_error set_all_components(struct sb_executor *executor)
{
	executor->selected = SB_SELECTED_ALL;
	return SB_OK;
}

static enum sb_error override_parameters(struct sb_executor *executor,
					 const struct sb_parameters *new)
{
	if (executor->selected == SB_SELECTED_ALL) {
		for (uint32_t i = 0; i < SB_COMPONENTS; i++) {
			sb_parameters_set(&executor->components[i].parameters,
					  new);
		}
		return SB_OK;
	}
	struct sb_component *component = find_current(executor);
	if (component == NULL) {
		return SB_ERROR_COMMAND_REFUSED;
	}
	sb_parameters_set(&component->parameters, new);
	return SB_OK;
}

/*
 * Calculate the digest of the content, with the function that `like` is from.
 */
static enum sb_error hash_content(const struct sb_image_view *image,
				  const struct sb_flash *devices,
				  const struct sb_content *content,
				  const struct sb_digest *like,
				  const struct sb_buffer *buffer,
				  struct sb_digest *digest)
{
	struct sb_digest_hasher hasher;
	enum sb_error error = sb_digest_hasher_init(&hasher, like->function);
	if (error != SB_OK) {
		return error;
	}
	error = sb_image_view_hash(image, devices, content->offset,
				   content->size, &hasher, buffer);
	if (error == SB_OK) {
		error = sb_digest_hasher_finish(&hasher, digest);
	}
	sb_digest_hasher_deinit(&hasher);
	return error;
}

static enum sb_error image_match(struct sb_executor *executor,
				 const struct sb_flash *devices,
				 const struct sb_buffer *buffer)
{
	struct sb_component *component = find_current(executor);
	if (component == NULL) {
		return SB_ERROR_COMMAND_REFUSED;
	}
	component->matches = false;
	const struct sb_parameters *parameters = &component->parameters;
	if (!component->has_image || !parameters->has_image_digest ||
	    !parameters->has_image_size) {
		return SB_ERROR_COMMAND_REFUSED;
	}
	/* The front end may have the other one from something not signed. */
	if (parameters->image_size != executor->content.size) {
		return SB_ERROR_NOT_AUTHENTICATED;
	}
	struct sb_digest digest;
	enum sb_error error = hash_content(&component->image, devices,
					   &executor->content,
					   &parameters->image_digest, buffer,
					   &digest);
	if (error != SB_OK) {
		return error;
	}
	if (!sb_digest_equals(&digest, &parameters->image_digest)) {
		return SB_ERROR_NOT_AUTHENTICATED;
	}
	component->matches = true;
	return SB_OK;
}

/*
 * Note that flash is about to change, so nothing that was found out about
 * either image still counts.
 */
static void forget_matches(struct sb_executor *executor)
{
	executor->has_written = true;
	for (uint32_t i = 0; i < SB_COMPONENTS; i++) {
		executor->components[i].has_image = false;
		executor->components[i].matches = false;
	}
}

/* Make the table, and then swap. */
static enum sb_error swap_prepared(struct sb_executor *executor,
				   struct sb_flash *devices,
				   const struct sb_image_view *image,
				   const struct sb_pending_swap *pending,
				   struct sb_buffer *buffer)
{
	const struct sb_layout *layout = pending->prepare.layout;
	struct sb_preparation left;
	enum sb_error error = sb_preparation_find(
		&left, devices, layout, sb_image_view_pages(image),
		pending->upgrade, &pending->prepare.sizes, buffer);
	if (error != SB_OK) {
		return error;
	}
	forget_matches(executor);
	/*
	 * The table is made from the pages as they are, so there is no need to
	 * compare them with it.
	 */
	struct sb_table table;
	bool can_be_replaced = sb_preparation_can_be_replaced(&left);
	error = sb_preparation_run(&left, devices, layout, pending->upgrade,
				   buffer, &table);
	sb_preparation_deinit(&left);
	/*
	 * Neither image has changed yet.  If what was written is wrong, or
	 * cannot be, and there is no erase, then another boot could do no
	 * better.  The request has to end, or it would be under way for ever,
	 * and the application could not clean up.
	 */
	executor->has_written =
		can_be_replaced || error != SB_ERROR_PAGE_MISMATCH;
	if (error != SB_OK) {
		return error;
	}
	struct sb_swap swap;
	error = sb_swap_init_whole(&swap, devices, &table,
				   SB_DIRECTION_INSTALL);
	if (error == SB_OK) {
		error = sb_swap_run(&swap, devices, buffer);
		sb_swap_deinit(&swap);
	}
	sb_table_deinit(&table);
	return error;
}

/* Only copy the new image. */
static enum sb_error swap_replacing(struct sb_executor *executor,
				    struct sb_flash *devices,
				    const struct sb_pages *pages,
				    const struct sb_pending_swap *pending,
				    const struct sb_buffer *buffer)
{
	uint32_t size = pending->replace.size;
	enum sb_error error = sb_replace_check(devices, pages, size, buffer);
	if (error != SB_OK) {
		return error;
	}
	forget_matches(executor);
	return sb_replace_run(devices, pages, pending->upgrade, size, buffer);
}

/* Go on with a swap that has a table. */
static enum sb_error swap_resumed(struct sb_executor *executor,
				  struct sb_flash *devices,
				  const struct sb_pending_swap *pending,
				  const struct sb_buffer *buffer)
{
	struct sb_swap *found = pending->resume.swap;
	struct sb_progress progress = sb_swap_progress(found);
	enum sb_error error = sb_check_pages(devices, sb_swap_table(found),
					     &progress, buffer);
	if (error != SB_OK) {
		return error;
	}
	forget_matches(executor);
	error = sb_upgrade_write(pending->upgrade, devices,
				 pending->resume.mark, buffer);
	if (error != SB_OK) {
		return error;
	}
	return sb_swap_run(found, devices, buffer);
}

/*
 * Begin a swap in the way that it says.  Before anything is written, each of
 * these finds whatever could stop the swap later.  `image` is the source, which
 * matches.
 */
static enum sb_error run_pending(struct sb_executor *executor,
				 struct sb_flash *devices,
				 const struct sb_image_view *image,
				 const struct sb_pending_swap *pending,
				 struct sb_buffer *buffer)
{
	enum sb_error error =
		sb_rollback_check_run(pending->check, devices, image);
	if (error != SB_OK) {
		return error;
	}
	switch (pending->begin) {
	case SB_BEGIN_PREPARE:
		return swap_prepared(executor, devices, image, pending, buffer);
	case SB_BEGIN_REPLACE:
		return swap_replacing(executor, devices,
				      sb_image_view_pages(image), pending,
				      buffer);
	case SB_BEGIN_RESUME:
		return swap_resumed(executor, devices, pending, buffer);
	}
	/* This is not a way that there is. */
	return SB_ERROR_COMMAND_REFUSED;
}

static enum sb_error swap(struct sb_executor *executor,
			  struct sb_flash *devices, struct sb_buffer *buffer)
{
	struct sb_component *primary =
		&executor->components[SB_COMPONENT_PRIMARY];
	const struct sb_component *source =
		&executor->components[SB_COMPONENT_UPGRADE];
	if (!is_current(executor, SB_COMPONENT_PRIMARY) ||
	    !primary->parameters.has_source_component ||
	    primary->parameters.source_component != SB_COMPONENT_UPGRADE) {
		return SB_ERROR_COMMAND_REFUSED;
	}
	if (!source->matches || !source->has_image) {
		return SB_ERROR_COMMAND_REFUSED;
	}
	const struct sb_pending_swap *pending = executor->pending;
	executor->pending = NULL;
	if (pending == NULL) {
		return SB_ERROR_COMMAND_REFUSED;
	}
	const struct sb_pages *pages = sb_image_view_pages(&source->image);
	enum sb_error error =
		run_pending(executor, devices, &source->image, pending, buffer);
	if (error != SB_OK) {
		return error;
	}
	executor->has_swapped = true;
	/*
	 * The source is now the other image, which has metadata of its own, so
	 * there is nothing to compare it with.
	 */
	sb_image_view_init_primary(&primary->image, pages, SB_READING_STABLE);
	primary->has_image = true;
	return SB_OK;
}

static enum sb_error invoke(const struct sb_executor *executor,
			    struct sb_start *start, bool *started)
{
	/* Only the primary slot is ever started. */
	if (!is_current(executor, SB_COMPONENT_PRIMARY)) {
		return SB_ERROR_COMMAND_REFUSED;
	}
	const struct sb_image_view *image = sb_executor_matched(executor);
	if (image == NULL) {
		return SB_ERROR_COMMAND_REFUSED;
	}
	const struct sb_content *content = &executor->content;
	/*
	 * As the content matches, it is within the image, and nothing here can
	 * overflow.  If there is none, there is nowhere to start.
	 */
	if (content->start < content->offset ||
	    content->start - content->offset >= content->size) {
		return SB_ERROR_IMAGE_BOUNDS;
	}
	const struct sb_slot *slot =
		sb_pages_primary_slot(sb_image_view_pages(image));
	sb_start_init(start, sb_slot_device(slot),
		      sb_slot_offset(slot) + content->start);
	*started = true;
	return SB_OK;
}

enum sb_error sb_executor_execute(struct sb_executor *executor,
				  struct sb_flash *devices,
				  const struct sb_command *command,
				  struct sb_buffer *buffer,
				  struct sb_start *start, bool *started)
{
	*started = false;
	switch (command->kind) {
	case SB_COMMAND_SET_COMPONENT_INDEX:
		return set_component_index(executor, command->component_index);
	case SB_COMMAND_SET_ALL_COMPONENTS:
		return set_all_components(executor);
	case SB_COMMAND_OVERRIDE_PARAMETERS:
		return override_parameters(executor, &command->parameters);
	case SB_COMMAND_IMAGE_MATCH:
		return image_match(executor, devices, buffer);
	case SB_COMMAND_SWAP:
		return swap(executor, devices, buffer);
	case SB_COMMAND_INVOKE:
		return invoke(executor, start, started);
	}
	/* This is not a command that there is. */
	return SB_ERROR_COMMAND_REFUSED;
}
