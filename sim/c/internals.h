/* SPDX-License-Identifier: Apache-2.0 */

/*
 * What the tests use of the C that is private to the library, through
 * src/ffi/internals.rs.  They have the same cases for the Rust, where they are
 * unit tests.
 */

#ifndef SIM_INTERNALS_H
#define SIM_INTERNALS_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "../../c/src/front_end.h"
#include "../../c/src/front_end/suit/metadata.h"
#include "suitboot/boot.h"

/* The parameters that a command has. */
#define SIM_HAS_DIGEST UINT32_C(1)
#define SIM_HAS_SIZE UINT32_C(2)
#define SIM_HAS_SOURCE UINT32_C(4)

/* A command without a union, which is simpler to share.  It has SHA-256. */
struct sim_command {
	uint32_t kind;
	uint32_t component_index;
	uint32_t parameters;
	uint32_t image_size;
	uint32_t source_component;
	uint8_t image_digest[32];
};

/* What some commands did. */
struct sim_run {
	/* Whether everything could be set up for them. */
	bool ready;
	bool started;
	bool has_swapped;
	/* Whether the front end would then be told that the image matches. */
	bool matches;
	struct sb_start start;
};

/*
 * Run commands up to the first that fails, or that starts the image.  They are
 * for the image in the primary slot, or to install the one that was requested.
 */
enum sb_error sim_run_commands(struct sb_flash *devices,
			       const struct sb_layout *layout,
			       struct sb_buffer *buffer, bool is_install,
			       const struct sb_content *content,
			       const struct sim_command *commands, size_t count,
			       struct sim_run *result);

/*
 * Give the commands of a sequence for an image without any, and return how many
 * there are.  There is room for SIM_MOST_COMMANDS.
 */
#define SIM_MOST_COMMANDS 16
size_t sim_synthesize(uint32_t sequence, const uint8_t digest[32],
		      uint32_t size, struct sim_command *commands);

/* Open the image in the primary slot, which is stable, with the front end. */
enum sb_error sim_open(struct sb_flash *devices, const struct sb_layout *layout,
		       struct sb_buffer *buffer,
		       const struct sb_trust_anchor *anchors, size_t count,
		       struct sb_front_end *front_end);

/*
 * Give the commands of a sequence of that image, up to the first mistake.  This
 * sets `count` in any case.
 */
enum sb_error sim_commands(const struct sb_flash *devices,
			   const struct sb_layout *layout,
			   const struct sb_buffer *buffer,
			   const struct sb_front_end *front_end,
			   uint32_t sequence, struct sim_command *commands,
			   size_t room, size_t *count);

/*
 * Give the security counter of that image, which is now in the upgrade slot if
 * `is_requested` is true.
 */
enum sb_error sim_counter(const struct sb_flash *devices,
			  const struct sb_layout *layout,
			  const struct sb_front_end *front_end,
			  bool is_requested, bool matches, uint64_t *counter);

/* Run the check of a new swap that was not given what to compare. */
enum sb_error sim_check_without_numbers(void);

/* What was read of a SUIT envelope before the first error. */
struct sim_suit {
	bool has_envelope;
	struct sb_suit_envelope envelope;
	bool has_manifest;
	uint64_t sequence_number;
	uint32_t components;
	/* How many commands each sequence has, by its number. */
	size_t counts[3];
};

/*
 * Read the SUIT envelope at this place in the image, and then the commands of
 * every sequence.  Each of those has `room` commands, one after the other.  The
 * image is the one that was requested, and then the one in the primary slot,
 * which is used after `moves_after` commands of each sequence.
 */
enum sb_error sim_suit_read(const struct sb_flash *devices,
			    const struct sb_layout *layout, uint32_t offset,
			    uint32_t len, size_t moves_after,
			    struct sim_command *commands, size_t room,
			    struct sim_suit *result);

/*
 * What c/src/boot.c calls instead of sb_front_end_next(), which this passes the
 * call on to.  If a test wants to know, it first reads the image that it was
 * given, and passes that to sim_watch().
 */
enum sb_error sim_front_end_next(const struct sb_front_end *front_end,
				 struct sb_commands *commands,
				 const struct sb_flash *devices,
				 const struct sb_image_view *image,
				 bool matches, const struct sb_buffer *buffer,
				 struct sb_command *command, bool *found);

/* The largest image that can be read for that. */
#define SIM_MOST_WATCHED 256

/* These are in src/ffi/internals.rs. */
bool sim_is_watched(void);
void sim_watch(const uint8_t *contents, size_t len, bool matches);

#endif
