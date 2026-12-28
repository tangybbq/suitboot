/* SPDX-License-Identifier: Apache-2.0 */

/*
 * The C side of the check that src/ffi.rs matches the headers.
 *
 * Rust cannot see the headers, so its declarations are written by hand.
 * Everything that they assume is repeated here, where the compiler can
 * compare it with the headers:
 *
 * - The functions are declared again, and the function pointers assigned.
 *   This does not compile if a type differs.
 * - The values of the enum, and the layout of each struct, are given to Rust
 *   as a list of numbers, for a test to compare with its own.
 *
 * Change this file only together with src/ffi.rs.
 */

#include "suitboot/application.h"
#include "suitboot/boot.h"
#include "suitboot/buffer.h"
#include "suitboot/hash.h"
#include "suitboot/swap.h"
#include "suitboot/table.h"
#include "suitboot/trailer.h"

#ifdef SIM_ROLLBACK_COUNTER
#include "suitboot/counter.h"
#endif

#include "../../c/src/command.h"
#include "internals.h"

#ifdef SIM_FRONT_END_TEST
#include "suitboot/front_end/accept_list.h"
#define SIM_HAS_FRONT_END
#endif
#ifdef SIM_FRONT_END_MCUBOOT
#include "../../c/src/signature.h"
#include "suitboot/front_end/mcuboot.h"
#define SIM_HAS_FRONT_END
#define SIM_HAS_SIGNATURES
#endif
#ifdef SIM_FRONT_END_SUIT
#include "../../c/src/signature.h"
#include "suitboot/front_end/suit.h"
#define SIM_HAS_FRONT_END
#define SIM_HAS_SIGNATURES
#endif

/*
 * The functions that src/ffi.rs declares, in the same order.  Those that
 * src/ffi/internals.rs does are in internals.h, or at the end here.
 */
uint32_t sb_flash_size(const struct sb_flash *);
uint32_t sb_flash_erase_size(const struct sb_flash *);
uint32_t sb_flash_write_size(const struct sb_flash *);
bool sb_flash_erased_value(const struct sb_flash *, uint8_t *);
bool sb_flash_has_ecc(const struct sb_flash *);
bool sb_flash_can_read_erased(const struct sb_flash *);
enum sb_error sb_flash_read(const struct sb_flash *, uint32_t, uint8_t *,
			    size_t);
enum sb_error sb_flash_read_unstable(const struct sb_flash *, uint32_t,
				     uint8_t *, size_t);
enum sb_error sb_flash_looks_erased(const struct sb_flash *, uint32_t, uint32_t,
				    bool *);
enum sb_error sb_flash_write(struct sb_flash *, uint32_t, const uint8_t *,
			     size_t);
enum sb_error sb_flash_erase(struct sb_flash *, uint32_t, uint32_t);
void sb_slot_init(struct sb_slot *, size_t, uint32_t, uint32_t);
void sb_slot_deinit(struct sb_slot *);
enum sb_error sb_layout_init(struct sb_layout *, const struct sb_flash *,
			     size_t, const struct sb_slot *,
			     const struct sb_slot *);
void sb_layout_deinit(struct sb_layout *);
enum sb_error sb_trailers_init(struct sb_trailers *,
			       const struct sb_layout *);
void sb_trailers_deinit(struct sb_trailers *);
const struct sb_trailer *sb_trailers_primary(const struct sb_trailers *);
const struct sb_trailer *sb_trailers_upgrade(const struct sb_trailers *);
uint32_t sb_trailer_pages(const struct sb_trailer *);
bool sb_trailer_image_end(const struct sb_trailer *, uint32_t *);
enum sb_error sb_hasher_init(struct sb_hasher *);
void sb_hasher_deinit(struct sb_hasher *);
enum sb_error sb_hasher_update(struct sb_hasher *, const uint8_t *, size_t);
enum sb_error sb_hasher_finish(struct sb_hasher *,
			       uint8_t[SB_PAGE_HASH_SIZE]);
bool sb_page_hash_equals(const uint8_t[SB_PAGE_HASH_SIZE],
			 const uint8_t[SB_PAGE_HASH_SIZE]);
uint32_t sb_buffer_minimum_size(const struct sb_layout *);
enum sb_error sb_buffer_init(struct sb_buffer *, const struct sb_layout *,
			     uint8_t *, size_t);
void sb_buffer_deinit(struct sb_buffer *);
enum sb_error sb_table_open(struct sb_table *, const struct sb_flash *,
			    const struct sb_layout *, struct sb_buffer *);
void sb_table_deinit(struct sb_table *);
const struct sb_sizes *sb_table_sizes(const struct sb_table *);
enum sb_error sb_table_write(struct sb_flash *, const struct sb_layout *,
			     const struct sb_sizes *, struct sb_buffer *);
enum sb_error sb_swap(struct sb_flash *, const struct sb_table *,
		      enum sb_direction, struct sb_buffer *);
#ifdef SIM_ROLLBACK_COUNTER
enum sb_error sb_boot_with_counter(struct sb_flash *, const struct sb_layout *,
				   const struct sb_trust_anchor *, size_t,
				   struct sb_security_counter *,
				   struct sb_buffer *, struct sb_start *,
				   enum sb_error *);
#else
enum sb_error sb_boot(struct sb_flash *, const struct sb_layout *,
		      const struct sb_trust_anchor *, size_t,
		      struct sb_buffer *, struct sb_start *);
#endif
size_t sb_start_device(const struct sb_start *);
uint32_t sb_start_offset(const struct sb_start *);
void sb_digest_init_sha256(struct sb_digest *,
			   const uint8_t[SB_SHA256_SIZE]);
#ifdef SIM_FRONT_END_TEST
void sb_trust_anchor_init(struct sb_trust_anchor *, const struct sb_digest *,
			  uint32_t, uint32_t);
struct sb_trust_anchor
sb_trust_anchor_with_counter(const struct sb_trust_anchor *, uint64_t);
struct sb_trust_anchor
sb_trust_anchor_with_failing_counter(const struct sb_trust_anchor *,
				     enum sb_error);
#endif
#ifdef SIM_FRONT_END_MCUBOOT
enum sb_error sb_trust_anchor_from_spki(struct sb_trust_anchor *,
					const uint8_t *, size_t, bool *);
#endif
#ifdef SIM_FRONT_END_SUIT
enum sb_error sb_trust_anchor_from_spki(struct sb_trust_anchor *,
					const uint8_t *, size_t, uint32_t,
					bool *);
#endif
#ifdef SIM_HAS_SIGNATURES
void sb_trust_anchor_deinit(struct sb_trust_anchor *);
#endif
enum sb_error sb_clean_up(struct sb_flash *, const struct sb_layout *,
			  struct sb_buffer *);
enum sb_error sb_request(struct sb_flash *, const struct sb_layout *,
			 struct sb_buffer *);
enum sb_error sb_confirm(struct sb_flash *, const struct sb_layout *,
			 struct sb_buffer *);

/* Those that src/ffi/internals.rs declares. */
enum sb_error sim_run_commands(struct sb_flash *, const struct sb_layout *,
			       struct sb_buffer *, bool,
			       const struct sb_content *,
			       const struct sim_command *, size_t,
			       struct sim_run *);
size_t sim_synthesize(uint32_t, const uint8_t[32], uint32_t,
		      struct sim_command *);
enum sb_error sim_suit_read(const struct sb_flash *, const struct sb_layout *,
			    uint32_t, uint32_t, size_t, struct sim_command *,
			    size_t, struct sim_suit *);
#ifdef SIM_HAS_FRONT_END
enum sb_error sim_open(struct sb_flash *, const struct sb_layout *,
		       struct sb_buffer *, const struct sb_trust_anchor *,
		       size_t, struct sb_front_end *);
enum sb_error sim_commands(const struct sb_flash *, const struct sb_layout *,
			   const struct sb_buffer *,
			   const struct sb_front_end *, uint32_t,
			   struct sim_command *, size_t, size_t *);
enum sb_error sim_counter(const struct sb_flash *, const struct sb_layout *,
			  const struct sb_front_end *, bool, bool, uint64_t *);
enum sb_error sim_check_without_numbers(void);
#endif
#ifdef SIM_HAS_SIGNATURES
bool sb_p256_signature_from_der(uint8_t[SB_P256_RAW_SIGNATURE_SIZE],
				const uint8_t *, size_t);
enum sb_error sb_public_key_verifies(const struct sb_public_key *,
				     const struct sb_digest *, const uint8_t *,
				     size_t, bool *);
enum sb_error sb_public_key_verifies_raw(const struct sb_public_key *,
					 const struct sb_digest *,
					 const uint8_t *, size_t, bool *);
#endif

/* The types of the callbacks in `struct sb_flash`. */
void sb_check_callbacks(const struct sb_flash *flash);
void sb_check_callbacks(const struct sb_flash *flash)
{
	uint32_t (*number)(void *);
	bool (*optional_byte)(void *, uint8_t *);
	bool (*flag)(void *);
	enum sb_error (*read)(void *, uint32_t, uint8_t *, size_t);
	enum sb_error (*check)(void *, uint32_t, uint32_t, bool *);
	enum sb_error (*write)(void *, uint32_t, const uint8_t *, size_t);
	enum sb_error (*erase)(void *, uint32_t, uint32_t);

	number = flash->size;
	number = flash->erase_size;
	number = flash->write_size;
	optional_byte = flash->erased_value;
	flag = flash->has_ecc;
	flag = flash->can_read_erased;
	read = flash->read;
	read = flash->read_unstable;
	check = flash->looks_erased;
	write = flash->write;
	erase = flash->erase;
	(void)number;
	(void)optional_byte;
	(void)flag;
	(void)read;
	(void)check;
	(void)write;
	(void)erase;
}

/*
 * The compiler warns about a value that is missing from one of these, which is
 * an error.  Then add it to the list below as well.
 */
bool sb_check_known_error(enum sb_error error);
bool sb_check_known_error(enum sb_error error)
{
	switch (error) {
	case SB_OK:
	case SB_ERROR_POWER_LOSS:
	case SB_ERROR_ECC:
	case SB_ERROR_DEVICE:
	case SB_ERROR_UNKNOWN_DEVICE:
	case SB_ERROR_SLOT_ALIGNMENT:
	case SB_ERROR_SLOT_BOUNDS:
	case SB_ERROR_ERASE_SIZE_MISMATCH:
	case SB_ERROR_SLOT_OVERLAP:
	case SB_ERROR_SLOT_TOO_SMALL:
	case SB_ERROR_BUFFER_TOO_SMALL:
	case SB_ERROR_IMAGE_SIZE:
	case SB_ERROR_NOT_ERASED:
	case SB_ERROR_INVALID_TABLE:
	case SB_ERROR_PAGE_MISMATCH:
	case SB_ERROR_UPGRADE_IN_PROGRESS:
	case SB_ERROR_NOT_AUTHENTICATED:
	case SB_ERROR_COMMAND_REFUSED:
	case SB_ERROR_IMAGE_BOUNDS:
	case SB_ERROR_CRYPTO:
	case SB_ERROR_TOO_OLD:
		return true;
	}
	return false;
}

bool sb_check_known_direction(enum sb_direction direction);
bool sb_check_known_direction(enum sb_direction direction)
{
	switch (direction) {
	case SB_DIRECTION_INSTALL:
	case SB_DIRECTION_REVERT:
		return true;
	}
	return false;
}

/*
 * What Rust sets aside for a hasher.  It has the state of PSA, so its size
 * depends on how that is configured, and Rust cannot know it.
 */
#define HASHER_ROOM 512
#define HASHER_ALIGNMENT 16

_Static_assert(sizeof(struct sb_hasher) <= HASHER_ROOM,
	       "there is not enough room for a hasher in src/ffi.rs");
_Static_assert(_Alignof(struct sb_hasher) <= HASHER_ALIGNMENT,
	       "a hasher in src/ffi.rs is not aligned enough");
_Static_assert(sizeof(psa_key_id_t) == sizeof(uint32_t),
	       "a key ID in src/ffi/psa.rs has the wrong size");

#define TYPE(type) sizeof(type), _Alignof(type)
#define FIELD(type, field) offsetof(type, field), sizeof(((type *)0)->field)

/*
 * Give one of the numbers that src/ffi.rs has to agree with.  The return
 * value is how many there are.
 */
size_t sb_check_abi(size_t index, size_t *value);
size_t sb_check_abi(size_t index, size_t *value)
{
	const size_t values[] = {
		TYPE(enum sb_error),
		SB_OK,
		SB_ERROR_POWER_LOSS,
		SB_ERROR_ECC,
		SB_ERROR_DEVICE,
		SB_ERROR_UNKNOWN_DEVICE,
		SB_ERROR_SLOT_ALIGNMENT,
		SB_ERROR_SLOT_BOUNDS,
		SB_ERROR_ERASE_SIZE_MISMATCH,
		SB_ERROR_SLOT_OVERLAP,
		SB_ERROR_SLOT_TOO_SMALL,
		SB_ERROR_BUFFER_TOO_SMALL,
		SB_ERROR_IMAGE_SIZE,
		SB_ERROR_NOT_ERASED,
		SB_ERROR_INVALID_TABLE,
		SB_ERROR_PAGE_MISMATCH,
		SB_ERROR_UPGRADE_IN_PROGRESS,
		SB_ERROR_NOT_AUTHENTICATED,
		SB_ERROR_COMMAND_REFUSED,
		SB_ERROR_IMAGE_BOUNDS,
		SB_ERROR_CRYPTO,
		SB_ERROR_TOO_OLD,
		TYPE(struct sb_flash),
		FIELD(struct sb_flash, context),
		FIELD(struct sb_flash, size),
		FIELD(struct sb_flash, erase_size),
		FIELD(struct sb_flash, write_size),
		FIELD(struct sb_flash, erased_value),
		FIELD(struct sb_flash, has_ecc),
		FIELD(struct sb_flash, can_read_erased),
		FIELD(struct sb_flash, read),
		FIELD(struct sb_flash, read_unstable),
		FIELD(struct sb_flash, looks_erased),
		FIELD(struct sb_flash, write),
		FIELD(struct sb_flash, erase),
		TYPE(struct sb_slot),
		FIELD(struct sb_slot, device),
		FIELD(struct sb_slot, offset),
		FIELD(struct sb_slot, size),
		TYPE(struct sb_layout),
		FIELD(struct sb_layout, primary),
		FIELD(struct sb_layout, upgrade),
		FIELD(struct sb_layout, page_size),
		FIELD(struct sb_layout, primary_write_size),
		FIELD(struct sb_layout, upgrade_write_size),
		FIELD(struct sb_layout, upgrade_needs_erase),
		TYPE(struct sb_trailer),
		FIELD(struct sb_trailer, pages),
		FIELD(struct sb_trailer, image_end),
		FIELD(struct sb_trailer, shared),
		TYPE(struct sb_trailers),
		FIELD(struct sb_trailers, primary),
		FIELD(struct sb_trailers, upgrade),
		FIELD(struct sb_trailers, largest_count),
		FIELD(struct sb_trailers, table),
		TYPE(struct sb_table_space),
		FIELD(struct sb_table_space, offset),
		FIELD(struct sb_table_space, size),
		FIELD(struct sb_table_space, own_pages),
		SB_PAGE_HASH_SIZE,
		SB_HASH_FUNCTION,
		HASHER_ROOM,
		HASHER_ALIGNMENT,
		TYPE(struct sb_buffer),
		FIELD(struct sb_buffer, data),
		FIELD(struct sb_buffer, len),
		FIELD(struct sb_buffer, used),
		FIELD(struct sb_buffer, piece),
		TYPE(struct sb_start),
		FIELD(struct sb_start, device),
		FIELD(struct sb_start, offset),
#ifdef SIM_ROLLBACK_COUNTER
		TYPE(struct sb_security_counter),
		FIELD(struct sb_security_counter, context),
		FIELD(struct sb_security_counter, read),
		FIELD(struct sb_security_counter, raise),
		FIELD(struct sb_security_counter, highest),
#endif
		SB_COMMAND_SET_COMPONENT_INDEX,
		SB_COMMAND_SET_ALL_COMPONENTS,
		SB_COMMAND_OVERRIDE_PARAMETERS,
		SB_COMMAND_IMAGE_MATCH,
		SB_COMMAND_SWAP,
		SB_COMMAND_INVOKE,
		SB_SEQUENCE_INSTALL,
		SB_SEQUENCE_VALIDATE,
		SB_SEQUENCE_INVOKE,
		SB_COMPONENT_PRIMARY,
		SB_COMPONENT_UPGRADE,
		SIM_MOST_COMMANDS,
		TYPE(struct sb_content),
		FIELD(struct sb_content, offset),
		FIELD(struct sb_content, size),
		FIELD(struct sb_content, start),
		TYPE(struct sim_command),
		FIELD(struct sim_command, kind),
		FIELD(struct sim_command, component_index),
		FIELD(struct sim_command, parameters),
		FIELD(struct sim_command, image_size),
		FIELD(struct sim_command, source_component),
		FIELD(struct sim_command, image_digest),
		TYPE(struct sim_run),
		FIELD(struct sim_run, ready),
		FIELD(struct sim_run, started),
		FIELD(struct sim_run, has_swapped),
		FIELD(struct sim_run, matches),
		FIELD(struct sim_run, start),
		TYPE(struct sb_range),
		FIELD(struct sb_range, offset),
		FIELD(struct sb_range, len),
		TYPE(struct sb_suit_envelope),
		FIELD(struct sb_suit_envelope, digest),
		FIELD(struct sb_suit_envelope, digest_bytes),
		FIELD(struct sb_suit_envelope, protected_header),
		FIELD(struct sb_suit_envelope, key_id),
		FIELD(struct sb_suit_envelope, signature),
		FIELD(struct sb_suit_envelope, hashed),
		FIELD(struct sb_suit_envelope, manifest),
		TYPE(struct sim_suit),
		FIELD(struct sim_suit, has_envelope),
		FIELD(struct sim_suit, envelope),
		FIELD(struct sim_suit, has_manifest),
		FIELD(struct sim_suit, sequence_number),
		FIELD(struct sim_suit, components),
		FIELD(struct sim_suit, counts),
#ifdef SIM_HAS_FRONT_END
		TYPE(struct sb_front_end),
		/* The largest one of the union. */
		FIELD(struct sb_front_end, manifest),
		FIELD(struct sb_front_end, content),
		FIELD(struct sb_front_end, size),
#endif
#ifdef SIM_FRONT_END_TEST
		TYPE(struct sb_digest),
		FIELD(struct sb_digest, function),
		FIELD(struct sb_digest, sha256),
		TYPE(struct sb_trust_anchor),
		FIELD(struct sb_trust_anchor, digest),
		FIELD(struct sb_trust_anchor, size),
		FIELD(struct sb_trust_anchor, start),
		FIELD(struct sb_trust_anchor, counter),
		FIELD(struct sb_trust_anchor, counter_error),
#endif
#ifdef SIM_HAS_SIGNATURES
		TYPE(struct sb_digest),
		FIELD(struct sb_digest, function),
		FIELD(struct sb_digest, sha256),
		TYPE(struct sb_public_key),
		FIELD(struct sb_public_key, algorithm),
		FIELD(struct sb_public_key, ecdsa_p256),
#endif
#ifdef SIM_FRONT_END_MCUBOOT
		TYPE(struct sb_trust_anchor),
		FIELD(struct sb_trust_anchor, key),
		FIELD(struct sb_trust_anchor, hash),
#endif
#ifdef SIM_FRONT_END_SUIT
		TYPE(struct sb_trust_anchor),
		FIELD(struct sb_trust_anchor, key),
		FIELD(struct sb_trust_anchor, key_id),
		FIELD(struct sb_trust_anchor, header_size),
#endif
		TYPE(struct sb_pages),
		FIELD(struct sb_pages, primary),
		FIELD(struct sb_pages, upgrade),
		FIELD(struct sb_pages, page_size),
		FIELD(struct sb_pages, largest_count),
		FIELD(struct sb_pages, last_len),
		TYPE(struct sb_sizes),
		FIELD(struct sb_sizes, old_image),
		FIELD(struct sb_sizes, new_image),
		TYPE(struct sb_table),
		FIELD(struct sb_table, pages),
		FIELD(struct sb_table, offset),
		FIELD(struct sb_table, sizes),
		TYPE(enum sb_direction),
		SB_DIRECTION_INSTALL,
		SB_DIRECTION_REVERT,
	};
	const size_t count = sizeof(values) / sizeof(values[0]);

	if (index < count) {
		*value = values[index];
	}
	return count;
}
