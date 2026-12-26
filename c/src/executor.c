/* SPDX-License-Identifier: Apache-2.0 */

#include "executor.h"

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

void sb_pending_swap_init(struct sb_pending_swap *pending,
			  const struct sb_upgrade *upgrade,
			  struct sb_swap *swap, enum sb_mark mark)
{
	pending->upgrade = upgrade;
	pending->swap = swap;
	pending->mark = mark;
}

void sb_pending_swap_deinit(struct sb_pending_swap *pending)
{
	pending->swap = NULL;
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
	executor->has_current = false;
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
sb_executor_matched(const struct sb_executor *executor)
{
	if (!executor->has_current) {
		return NULL;
	}
	const struct sb_component *component =
		&executor->components[executor->current];
	return component->has_image && component->matches ? &component->image :
							    NULL;
}

/* The current component, or NULL if none has been set. */
static struct sb_component *find_current(struct sb_executor *executor)
{
	return executor->has_current ?
		       &executor->components[executor->current] :
		       NULL;
}

/* Whether this component is the current one. */
static bool is_current(const struct sb_executor *executor, uint32_t index)
{
	return executor->has_current && executor->current == index;
}

static enum sb_error set_component_index(struct sb_executor *executor,
					 uint32_t index)
{
	if (index >= SB_COMPONENTS) {
		return SB_ERROR_COMMAND_REFUSED;
	}
	executor->has_current = true;
	executor->current = index;
	return SB_OK;
}

static enum sb_error override_parameters(struct sb_executor *executor,
					 const struct sb_parameters *new)
{
	struct sb_component *component = find_current(executor);
	if (component == NULL) {
		return SB_ERROR_COMMAND_REFUSED;
	}
	struct sb_parameters *parameters = &component->parameters;
	if (new->has_image_digest) {
		parameters->has_image_digest = true;
		parameters->image_digest = new->image_digest;
	}
	if (new->has_image_size) {
		parameters->has_image_size = true;
		parameters->image_size = new->image_size;
	}
	if (new->has_source_component) {
		parameters->has_source_component = true;
		parameters->source_component = new->source_component;
	}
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

static enum sb_error swap(struct sb_executor *executor,
			  struct sb_flash *devices,
			  const struct sb_buffer *buffer)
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
	struct sb_progress progress = sb_swap_progress(pending->swap);
	enum sb_error error = sb_check_pages(
		devices, sb_swap_table(pending->swap), &progress, buffer);
	if (error != SB_OK) {
		return error;
	}

	/* From here on, nothing that was found out about either counts. */
	executor->has_written = true;
	for (uint32_t i = 0; i < SB_COMPONENTS; i++) {
		executor->components[i].has_image = false;
		executor->components[i].matches = false;
	}
	error = sb_upgrade_write(pending->upgrade, devices, pending->mark,
				 buffer);
	if (error == SB_OK) {
		error = sb_swap_run(pending->swap, devices, buffer);
	}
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
				  const struct sb_buffer *buffer,
				  struct sb_start *start, bool *started)
{
	*started = false;
	switch (command->kind) {
	case SB_COMMAND_SET_COMPONENT_INDEX:
		return set_component_index(executor, command->component_index);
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
