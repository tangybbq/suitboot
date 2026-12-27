/* SPDX-License-Identifier: Apache-2.0 */

#include "command.h"

void sb_parameters_set(struct sb_parameters *parameters,
		       const struct sb_parameters *new)
{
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
}

void sb_synthesized_init(struct sb_synthesized *synthesized,
			 enum sb_sequence sequence,
			 const struct sb_digest *digest, uint32_t size)
{
	synthesized->sequence = sequence;
	synthesized->digest = *digest;
	synthesized->size = size;
	synthesized->given = 0;
}

static struct sb_command set_component_index(uint32_t index)
{
	return (struct sb_command){
		.kind = SB_COMMAND_SET_COMPONENT_INDEX,
		.component_index = index,
	};
}

/* Set the digest and the size, and also the source if `is_swap` is set. */
static struct sb_command
override_parameters(const struct sb_synthesized *synthesized, bool is_swap)
{
	return (struct sb_command){
		.kind = SB_COMMAND_OVERRIDE_PARAMETERS,
		.parameters = {
			.has_image_digest = true,
			.image_digest = synthesized->digest,
			.has_image_size = true,
			.image_size = synthesized->size,
			.has_source_component = is_swap,
			.source_component = SB_COMPONENT_UPGRADE,
		},
	};
}

static struct sb_command simple(enum sb_command_kind kind)
{
	return (struct sb_command){ .kind = kind };
}

static bool next_install(const struct sb_synthesized *synthesized,
			 struct sb_command *command)
{
	switch (synthesized->given) {
	case 0:
	case 5:
		*command = set_component_index(SB_COMPONENT_PRIMARY);
		return true;
	case 1:
		*command = override_parameters(synthesized, true);
		return true;
	case 2:
		*command = set_component_index(SB_COMPONENT_UPGRADE);
		return true;
	case 3:
		*command = override_parameters(synthesized, false);
		return true;
	case 4:
	case 7:
		*command = simple(SB_COMMAND_IMAGE_MATCH);
		return true;
	case 6:
		*command = simple(SB_COMMAND_SWAP);
		return true;
	default:
		return false;
	}
}

static bool next_validate(const struct sb_synthesized *synthesized,
			  struct sb_command *command)
{
	switch (synthesized->given) {
	case 0:
		*command = set_component_index(SB_COMPONENT_PRIMARY);
		return true;
	case 1:
		*command = override_parameters(synthesized, false);
		return true;
	case 2:
		*command = simple(SB_COMMAND_IMAGE_MATCH);
		return true;
	default:
		return false;
	}
}

static bool next_invoke(const struct sb_synthesized *synthesized,
			struct sb_command *command)
{
	switch (synthesized->given) {
	case 0:
		*command = set_component_index(SB_COMPONENT_PRIMARY);
		return true;
	case 1:
		*command = simple(SB_COMMAND_INVOKE);
		return true;
	default:
		return false;
	}
}

bool sb_synthesized_next(struct sb_synthesized *synthesized,
			 struct sb_command *command)
{
	bool found = false;
	switch (synthesized->sequence) {
	case SB_SEQUENCE_INSTALL:
		found = next_install(synthesized, command);
		break;
	case SB_SEQUENCE_VALIDATE:
		found = next_validate(synthesized, command);
		break;
	case SB_SEQUENCE_INVOKE:
		found = next_invoke(synthesized, command);
		break;
	}
	if (found) {
		synthesized->given++;
	}
	return found;
}
