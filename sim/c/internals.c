/* SPDX-License-Identifier: Apache-2.0 */

#include "internals.h"

#include "../../c/src/executor.h"
#include "../../c/src/swap.h"
#include "../../c/src/table.h"
#include "../../c/src/upgrade.h"

static struct sb_command to_command(const struct sim_command *from)
{
	struct sb_command command = {
		.kind = (enum sb_command_kind)from->kind,
	};
	if (command.kind == SB_COMMAND_SET_COMPONENT_INDEX) {
		command.component_index = from->component_index;
	}
	if (command.kind == SB_COMMAND_OVERRIDE_PARAMETERS) {
		struct sb_parameters *parameters = &command.parameters;
		parameters->has_image_digest =
			(from->parameters & SIM_HAS_DIGEST) != 0;
		sb_digest_init_sha256(&parameters->image_digest,
				      from->image_digest);
		parameters->has_image_size =
			(from->parameters & SIM_HAS_SIZE) != 0;
		parameters->image_size = from->image_size;
		parameters->has_source_component =
			(from->parameters & SIM_HAS_SOURCE) != 0;
		parameters->source_component = from->source_component;
	}
	return command;
}

/* Only what counts is set, so that the rest of the tests see nothing else. */
static struct sim_command from_command(const struct sb_command *from)
{
	struct sim_command command = { .kind = (uint32_t)from->kind };
	if (from->kind == SB_COMMAND_SET_COMPONENT_INDEX) {
		command.component_index = from->component_index;
	}
	if (from->kind != SB_COMMAND_OVERRIDE_PARAMETERS) {
		return command;
	}
	const struct sb_parameters *parameters = &from->parameters;
	if (parameters->has_image_digest) {
		const uint8_t *bytes =
			sb_digest_bytes(&parameters->image_digest);
		command.parameters |= SIM_HAS_DIGEST;
		for (size_t i = 0; i < sizeof(command.image_digest); i++) {
			command.image_digest[i] = bytes[i];
		}
	}
	if (parameters->has_image_size) {
		command.parameters |= SIM_HAS_SIZE;
		command.image_size = parameters->image_size;
	}
	if (parameters->has_source_component) {
		command.parameters |= SIM_HAS_SOURCE;
		command.source_component = parameters->source_component;
	}
	return command;
}

static enum sb_error run_all(struct sb_executor *executor,
			     struct sb_flash *devices,
			     struct sb_buffer *buffer,
			     const struct sim_command *commands, size_t count,
			     struct sim_run *result)
{
	enum sb_error error = SB_OK;
	result->ready = true;
	for (size_t i = 0; i < count && error == SB_OK && !result->started;
	     i++) {
		struct sb_command command = to_command(&commands[i]);
		error = sb_executor_execute(executor, devices, &command, buffer,
					    &result->start, &result->started);
	}
	result->has_swapped = sb_executor_has_swapped(executor);
	result->matches = sb_executor_matched(executor) != NULL;
	return error;
}

enum sb_error sim_run_commands(struct sb_flash *devices,
			       const struct sb_layout *layout,
			       struct sb_buffer *buffer, bool is_install,
			       const struct sb_content *content,
			       const struct sim_command *commands, size_t count,
			       struct sim_run *result)
{
	*result = (struct sim_run){ 0 };
	struct sb_upgrade upgrade;
	enum sb_error error =
		sb_upgrade_open(&upgrade, devices, layout, buffer);
	if (error != SB_OK) {
		return error;
	}
	struct sb_table table;
	error = sb_table_open(&table, devices, layout, buffer);
	if (error != SB_OK) {
		sb_upgrade_deinit(&upgrade);
		return error;
	}
	struct sb_image_view image;
	struct sb_executor executor;
	if (!is_install) {
		sb_image_view_init_primary(&image, sb_table_pages(&table),
					   SB_READING_STABLE);
		sb_executor_init_for_primary(&executor, content, &image);
		error = run_all(&executor, devices, buffer, commands, count,
				result);
		sb_executor_deinit(&executor);
		sb_table_deinit(&table);
		sb_upgrade_deinit(&upgrade);
		return error;
	}

	struct sb_swap swap;
	error = sb_swap_find(&swap, devices, &table, SB_DIRECTION_INSTALL,
			     buffer);
	if (error == SB_OK) {
		sb_swap_image(&swap, &image);
		struct sb_pending_swap pending;
		sb_pending_swap_init_resume(&pending, &upgrade, &swap,
					    SB_MARK_STARTED);
		sb_executor_init_for_install(&executor, content, &image,
					     &pending);
		error = run_all(&executor, devices, buffer, commands, count,
				result);
		sb_executor_deinit(&executor);
		sb_pending_swap_deinit(&pending);
		sb_swap_deinit(&swap);
	}
	sb_table_deinit(&table);
	sb_upgrade_deinit(&upgrade);
	return error;
}

size_t sim_synthesize(uint32_t sequence, const uint8_t digest[32],
		      uint32_t size, struct sim_command *commands)
{
	struct sb_digest value;
	sb_digest_init_sha256(&value, digest);
	struct sb_synthesized synthesized;
	sb_synthesized_init(&synthesized, (enum sb_sequence)sequence, &value,
			    size);
	struct sb_command command;
	size_t count = 0;
	while (count < SIM_MOST_COMMANDS &&
	       sb_synthesized_next(&synthesized, &command)) {
		commands[count++] = from_command(&command);
	}
	return count;
}

enum sb_error sim_open(struct sb_flash *devices, const struct sb_layout *layout,
		       struct sb_buffer *buffer,
		       const struct sb_trust_anchor *anchors, size_t count,
		       struct sb_front_end *front_end)
{
	struct sb_pages pages;
	enum sb_error error =
		sb_pages_init_from_layout(&pages, devices, layout);
	if (error != SB_OK) {
		return error;
	}
	struct sb_image_view image;
	sb_image_view_init_primary(&image, &pages, SB_READING_STABLE);
	error = sb_front_end_open(front_end, devices, &image, anchors, count,
				  buffer);
	sb_pages_deinit(&pages);
	return error;
}

size_t sim_commands(const struct sb_front_end *front_end,
		    const struct sb_flash *devices,
		    const struct sb_buffer *buffer, uint32_t sequence,
		    struct sim_command *commands)
{
	/* It has no pages, as nothing is to be read from it. */
	const struct sb_image_view image = { 0 };
	struct sb_commands place;
	sb_front_end_commands(front_end, (enum sb_sequence)sequence, &place);
	size_t count = 0;
	while (count < SIM_MOST_COMMANDS) {
		struct sb_command command;
		bool found = false;
		enum sb_error error =
			sb_front_end_next(front_end, &place, devices, &image,
					  false, buffer, &command, &found);
		if (error != SB_OK || !found) {
			break;
		}
		commands[count++] = from_command(&command);
	}
	return count;
}

enum sb_error sim_front_end_next(const struct sb_front_end *front_end,
				 struct sb_commands *commands,
				 const struct sb_flash *devices,
				 const struct sb_image_view *image,
				 bool matches, const struct sb_buffer *buffer,
				 struct sb_command *command, bool *found)
{
	if (sim_is_watched()) {
		uint8_t contents[SIM_MOST_WATCHED];
		uint32_t size = sb_image_view_size(image);
		if (size > sizeof(contents)) {
			return SB_ERROR_BUFFER_TOO_SMALL;
		}
		enum sb_error error =
			sb_image_view_read(image, devices, 0, contents, size);
		if (error != SB_OK) {
			return error;
		}
		sim_watch(contents, size, matches);
	}
	return sb_front_end_next(front_end, commands, devices, image, matches,
				 buffer, command, found);
}
