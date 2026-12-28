/* SPDX-License-Identifier: Apache-2.0 */

#include "internals.h"

#include "../../c/src/executor.h"
#include "../../c/src/rollback.h"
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
		/* Without a front end, the device counter would refuse this. */
		const struct sb_limits limits = { 0, UINT64_MAX };
		struct sb_rollback_check check;
		sb_rollback_check_init_resume(&check, NULL, &limits);
		struct sb_pending_swap pending;
		sb_pending_swap_init_resume(&pending, &upgrade, &swap,
					    SB_MARK_STARTED, &check);
		sb_executor_init_for_install(&executor, content, &image,
					     &pending);
		error = run_all(&executor, devices, buffer, commands, count,
				result);
		sb_executor_deinit(&executor);
		sb_pending_swap_deinit(&pending);
		sb_rollback_check_deinit(&check);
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
		sb_pages_init_from_layout(&pages, layout);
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

enum sb_error sim_commands(const struct sb_flash *devices,
			   const struct sb_layout *layout,
			   const struct sb_buffer *buffer,
			   const struct sb_front_end *front_end,
			   uint32_t sequence, struct sim_command *commands,
			   size_t room, size_t *count)
{
	*count = 0;
	struct sb_pages pages;
	enum sb_error error =
		sb_pages_init_from_layout(&pages, layout);
	if (error != SB_OK) {
		return error;
	}
	struct sb_image_view image;
	sb_image_view_init_primary(&image, &pages, SB_READING_STABLE);
	struct sb_commands place;
	sb_front_end_commands(front_end, (enum sb_sequence)sequence, &place);
	bool found = true;
	while (error == SB_OK && found) {
		struct sb_command command;
		error = sb_front_end_next(front_end, &place, devices, &image,
					  false, buffer, &command, &found);
		if (error == SB_OK && found) {
			if (*count == room) {
				error = SB_ERROR_BUFFER_TOO_SMALL;
			} else {
				commands[(*count)++] = from_command(&command);
			}
		}
	}
	sb_pages_deinit(&pages);
	return error;
}

enum sb_error sim_counter(const struct sb_flash *devices,
			  const struct sb_layout *layout,
			  const struct sb_front_end *front_end,
			  bool is_requested, bool matches, uint64_t *counter)
{
	struct sb_pages pages;
	enum sb_error error =
		sb_pages_init_from_layout(&pages, layout);
	if (error != SB_OK) {
		return error;
	}
	struct sb_image_view image;
	if (is_requested) {
		sb_image_view_init_requested(&image, &pages);
	} else {
		sb_image_view_init_primary(&image, &pages, SB_READING_STABLE);
	}
	error = sb_front_end_counter(front_end, devices, &image, matches,
				     counter);
	sb_pages_deinit(&pages);
	return error;
}

enum sb_error sim_check_without_numbers(void)
{
	struct sb_old_counter old = { 0 };
	const struct sb_limits limits = { 0, UINT64_MAX };
	struct sb_rollback_check check;
	sb_rollback_check_init_new(&check, NULL, &limits, &old);
	enum sb_error error = sb_rollback_check_run(&check, NULL, NULL);
	sb_rollback_check_deinit(&check);
	return error;
}

/* Read the commands of one sequence. */
static enum sb_error read_sequence(const struct sb_flash *devices,
				   const struct sb_image_view views[2],
				   const struct sb_suit_manifest *manifest,
				   enum sb_sequence sequence,
				   size_t moves_after,
				   struct sim_command *commands, size_t room,
				   size_t *count)
{
	struct sb_suit_commands place;
	sb_suit_commands_init(&place, manifest, sequence);
	bool found = true;
	while (found) {
		const struct sb_image_view *view =
			&views[*count >= moves_after ? 1 : 0];
		struct sb_command command;
		enum sb_error error = sb_suit_commands_next(
			&place, devices, view, &command, &found);
		if (error != SB_OK) {
			return error;
		}
		if (found) {
			if (*count == room) {
				return SB_ERROR_BUFFER_TOO_SMALL;
			}
			commands[(*count)++] = from_command(&command);
		}
	}
	/* It stays at the end. */
	struct sb_command command;
	enum sb_error error = sb_suit_commands_next(&place, devices, &views[1],
						    &command, &found);
	return found ? SB_ERROR_COMMAND_REFUSED : error;
}

enum sb_error sim_suit_read(const struct sb_flash *devices,
			    const struct sb_layout *layout, uint32_t offset,
			    uint32_t len, size_t moves_after,
			    struct sim_command *commands, size_t room,
			    struct sim_suit *result)
{
	*result = (struct sim_suit){ 0 };
	struct sb_pages pages;
	enum sb_error error =
		sb_pages_init_from_layout(&pages, layout);
	if (error != SB_OK) {
		return error;
	}
	struct sb_image_view views[2];
	sb_image_view_init_requested(&views[0], &pages);
	sb_image_view_init_primary(&views[1], &pages, SB_READING_STABLE);

	struct sb_range range;
	error = sb_range_init(&range, offset, len);
	if (error == SB_OK) {
		error = sb_suit_envelope_open(&result->envelope, devices,
					      &views[0], &range);
	}
	struct sb_suit_manifest manifest;
	if (error == SB_OK) {
		result->has_envelope = true;
		error = sb_suit_manifest_open(&manifest, devices, &views[0],
					      &result->envelope.manifest);
	}
	if (error == SB_OK) {
		result->has_manifest = true;
		result->sequence_number =
			sb_suit_manifest_sequence_number(&manifest);
		result->components = sb_suit_manifest_components(&manifest);
	}
	for (uint32_t i = 0; i < 3 && error == SB_OK; i++) {
		error = read_sequence(devices, views, &manifest,
				      (enum sb_sequence)i, moves_after,
				      &commands[i * room], room,
				      &result->counts[i]);
	}
	sb_pages_deinit(&pages);
	return error;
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
