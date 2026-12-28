/* SPDX-License-Identifier: Apache-2.0 */

/*
 * What to build if no image format is selected.  It accepts no image, so a
 * bootloader that is built like this never starts anything.  There is nothing
 * that can be trusted, so `struct sb_trust_anchor` is never defined.
 */

#include "../front_end.h"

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
	(void)front_end;
	(void)devices;
	(void)image;
	(void)anchors;
	(void)count;
	(void)buffer;
	return SB_ERROR_NOT_AUTHENTICATED;
}

/* The rest is never used, as no image is ever accepted. */

void sb_front_end_deinit(struct sb_front_end *front_end)
{
	(void)front_end;
}

struct sb_content sb_front_end_content(const struct sb_front_end *front_end)
{
	(void)front_end;
	return (struct sb_content){ .offset = 0, .size = 0, .start = 0 };
}

uint32_t sb_front_end_size(const struct sb_front_end *front_end)
{
	(void)front_end;
	return 0;
}

void sb_front_end_commands(const struct sb_front_end *front_end,
			   enum sb_sequence sequence,
			   struct sb_commands *commands)
{
	(void)front_end;
	(void)sequence;
	(void)commands;
}

enum sb_error sb_front_end_next(const struct sb_front_end *front_end,
				struct sb_commands *commands,
				const struct sb_flash *devices,
				const struct sb_image_view *image, bool matches,
				const struct sb_buffer *buffer,
				struct sb_command *command, bool *found)
{
	(void)front_end;
	(void)commands;
	(void)devices;
	(void)image;
	(void)matches;
	(void)buffer;
	(void)command;
	*found = false;
	return SB_OK;
}

enum sb_error sb_front_end_counter(const struct sb_front_end *front_end,
				   const struct sb_flash *devices,
				   const struct sb_image_view *image,
				   bool matches, uint64_t *counter)
{
	(void)front_end;
	(void)devices;
	(void)image;
	(void)matches;
	(void)counter;
	return SB_ERROR_COMMAND_REFUSED;
}
