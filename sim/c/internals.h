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

/* The same as sim_synthesize(), for an image that was opened. */
size_t sim_commands(const struct sb_front_end *front_end,
		    const struct sb_flash *devices,
		    const struct sb_buffer *buffer, uint32_t sequence,
		    struct sim_command *commands);

#endif
