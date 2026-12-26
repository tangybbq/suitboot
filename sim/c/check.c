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

/* The functions that src/ffi.rs declares, in the same order. */
uint32_t sb_flash_size(const struct sb_flash *);
uint32_t sb_flash_erase_size(const struct sb_flash *);
uint32_t sb_flash_write_size(const struct sb_flash *);
bool sb_flash_erased_value(const struct sb_flash *, uint8_t *);
bool sb_flash_has_ecc(const struct sb_flash *);
enum sb_error sb_flash_read(const struct sb_flash *, uint32_t, uint8_t *,
			    size_t);
enum sb_error sb_flash_read_unstable(const struct sb_flash *, uint32_t,
				     uint8_t *, size_t);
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
enum sb_error sb_hasher_finish(struct sb_hasher *, uint8_t *);
bool sb_page_hash_equals(const uint8_t *, const uint8_t *);
uint32_t sb_buffer_minimum_size(const struct sb_layout *);
enum sb_error sb_buffer_init(struct sb_buffer *, const struct sb_layout *,
			     uint8_t *, size_t);
void sb_buffer_deinit(struct sb_buffer *);
enum sb_error sb_table_open(struct sb_table *, const struct sb_flash *,
			    const struct sb_layout *, struct sb_buffer *);
void sb_table_deinit(struct sb_table *);
uint32_t sb_table_count(const struct sb_table *);
enum sb_error sb_table_write(struct sb_flash *, const struct sb_layout *,
			     uint32_t, struct sb_buffer *);
enum sb_error sb_swap(struct sb_flash *, const struct sb_table *,
		      enum sb_direction, struct sb_buffer *);
enum sb_error sb_boot(struct sb_flash *, const struct sb_layout *,
		      struct sb_buffer *);
enum sb_error sb_clean_up(struct sb_flash *, const struct sb_layout *,
			  struct sb_buffer *);
enum sb_error sb_request(struct sb_flash *, const struct sb_layout *, uint32_t,
			 struct sb_buffer *);
enum sb_error sb_confirm(struct sb_flash *, const struct sb_layout *,
			 struct sb_buffer *);

/* The types of the callbacks in `struct sb_flash`. */
void sb_check_callbacks(const struct sb_flash *flash);
void sb_check_callbacks(const struct sb_flash *flash)
{
	uint32_t (*number)(void *);
	bool (*optional_byte)(void *, uint8_t *);
	bool (*flag)(void *);
	enum sb_error (*read)(void *, uint32_t, uint8_t *, size_t);
	enum sb_error (*write)(void *, uint32_t, const uint8_t *, size_t);
	enum sb_error (*erase)(void *, uint32_t, uint32_t);

	number = flash->size;
	number = flash->erase_size;
	number = flash->write_size;
	optional_byte = flash->erased_value;
	flag = flash->has_ecc;
	read = flash->read;
	read = flash->read_unstable;
	write = flash->write;
	erase = flash->erase;
	(void)number;
	(void)optional_byte;
	(void)flag;
	(void)read;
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
	case SB_ERROR_PAGE_COUNT:
	case SB_ERROR_NOT_ERASED:
	case SB_ERROR_INVALID_TABLE:
	case SB_ERROR_PAGE_MISMATCH:
	case SB_ERROR_UPGRADE_IN_PROGRESS:
	case SB_ERROR_NOT_AUTHENTICATED:
	case SB_ERROR_COMMAND_REFUSED:
	case SB_ERROR_IMAGE_BOUNDS:
	case SB_ERROR_CRYPTO:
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
		SB_ERROR_PAGE_COUNT,
		SB_ERROR_NOT_ERASED,
		SB_ERROR_INVALID_TABLE,
		SB_ERROR_PAGE_MISMATCH,
		SB_ERROR_UPGRADE_IN_PROGRESS,
		SB_ERROR_NOT_AUTHENTICATED,
		SB_ERROR_COMMAND_REFUSED,
		SB_ERROR_IMAGE_BOUNDS,
		SB_ERROR_CRYPTO,
		TYPE(struct sb_flash),
		FIELD(struct sb_flash, context),
		FIELD(struct sb_flash, size),
		FIELD(struct sb_flash, erase_size),
		FIELD(struct sb_flash, write_size),
		FIELD(struct sb_flash, erased_value),
		FIELD(struct sb_flash, has_ecc),
		FIELD(struct sb_flash, read),
		FIELD(struct sb_flash, read_unstable),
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
		TYPE(struct sb_pages),
		FIELD(struct sb_pages, primary),
		FIELD(struct sb_pages, upgrade),
		FIELD(struct sb_pages, page_size),
		FIELD(struct sb_pages, largest_count),
		FIELD(struct sb_pages, last_len),
		FIELD(struct sb_pages, fill),
		TYPE(struct sb_table),
		FIELD(struct sb_table, pages),
		FIELD(struct sb_table, offset),
		FIELD(struct sb_table, id),
		FIELD(struct sb_table, count),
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
