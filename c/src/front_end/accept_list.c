/* SPDX-License-Identifier: Apache-2.0 */

#include "suitboot/front_end/accept_list.h"

#include "../front_end.h"

void sb_trust_anchor_init(struct sb_trust_anchor *anchor,
			  const struct sb_digest *digest, uint32_t size,
			  uint32_t start)
{
	anchor->digest = *digest;
	anchor->size = size;
	anchor->start = start;
	anchor->counter = 0;
	anchor->counter_error = SB_OK;
}

struct sb_trust_anchor
sb_trust_anchor_with_counter(const struct sb_trust_anchor *anchor,
			     uint64_t counter)
{
	struct sb_trust_anchor changed = *anchor;
	changed.counter = counter;
	changed.counter_error = SB_OK;
	return changed;
}

struct sb_trust_anchor
sb_trust_anchor_with_failing_counter(const struct sb_trust_anchor *anchor,
				     enum sb_error error)
{
	struct sb_trust_anchor changed = *anchor;
	changed.counter_error = error;
	return changed;
}

/* Find whether this is the image, or what comes first in it. */
static enum sb_error matches(const struct sb_trust_anchor *anchor,
			     const struct sb_flash *devices,
			     const struct sb_image_view *image,
			     const struct sb_buffer *buffer, bool *result)
{
	*result = false;
	if (anchor->size > sb_image_view_size(image)) {
		return SB_OK;
	}
	struct sb_digest_hasher hasher;
	enum sb_error error =
		sb_digest_hasher_init(&hasher, anchor->digest.function);
	if (error != SB_OK) {
		return error;
	}
	struct sb_digest digest;
	error = sb_image_view_hash(image, devices, 0, anchor->size, &hasher,
				   buffer);
	if (error == SB_OK) {
		error = sb_digest_hasher_finish(&hasher, &digest);
	}
	sb_digest_hasher_deinit(&hasher);
	if (error == SB_ERROR_NOT_AUTHENTICATED) {
		/* Another on the list may be shorter, and not need that part. */
		return SB_OK;
	}
	if (error != SB_OK) {
		return error;
	}
	*result = sb_digest_equals(&digest, &anchor->digest);
	return SB_OK;
}

uint32_t sb_front_end_longest_read(void)
{
	/* Nothing has to be read in one piece. */
	return 0;
}

enum sb_error sb_front_end_open(struct sb_front_end *front_end,
				const struct sb_flash *devices,
				const struct sb_image_view *image,
				const struct sb_trust_anchor *anchors,
				size_t count, const struct sb_buffer *buffer)
{
	for (size_t i = 0; i < count; i++) {
		bool is_match;
		enum sb_error error = matches(&anchors[i], devices, image,
					      buffer, &is_match);
		if (error != SB_OK) {
			return error;
		}
		if (is_match) {
			front_end->listed.digest = anchors[i].digest;
			front_end->listed.counter = anchors[i].counter;
			front_end->listed.counter_error =
				anchors[i].counter_error;
			front_end->content = (struct sb_content){
				.offset = 0,
				.size = anchors[i].size,
				.start = anchors[i].start,
			};
			front_end->size = anchors[i].size;
			return SB_OK;
		}
	}
	return SB_ERROR_NOT_AUTHENTICATED;
}

void sb_front_end_deinit(struct sb_front_end *front_end)
{
	(void)front_end;
}

struct sb_content sb_front_end_content(const struct sb_front_end *front_end)
{
	return front_end->content;
}

uint32_t sb_front_end_size(const struct sb_front_end *front_end)
{
	return front_end->size;
}

void sb_front_end_commands(const struct sb_front_end *front_end,
			   enum sb_sequence sequence,
			   struct sb_commands *commands)
{
	sb_synthesized_init(&commands->synthesized, sequence,
			    &front_end->listed.digest,
			    front_end->content.size);
}

enum sb_error sb_front_end_next(const struct sb_front_end *front_end,
				struct sb_commands *commands,
				const struct sb_flash *devices,
				const struct sb_image_view *image, bool matches,
				const struct sb_buffer *buffer,
				struct sb_command *command, bool *found)
{
	(void)front_end;
	(void)devices;
	(void)image;
	(void)matches;
	(void)buffer;
	*found = sb_synthesized_next(&commands->synthesized, command);
	return SB_OK;
}

enum sb_error sb_front_end_counter(const struct sb_front_end *front_end,
				   const struct sb_flash *devices,
				   const struct sb_image_view *image,
				   bool matches, uint64_t *counter)
{
	(void)devices;
	(void)image;
	/* The list can be trusted, so this is only for the other formats. */
	if (!matches) {
		return SB_ERROR_COMMAND_REFUSED;
	}
	if (front_end->listed.counter_error != SB_OK) {
		return front_end->listed.counter_error;
	}
	*counter = front_end->listed.counter;
	return SB_OK;
}
