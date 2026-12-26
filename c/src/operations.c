/* SPDX-License-Identifier: Apache-2.0 */

#include "operations.h"

#include "table.h"

const struct sb_page *sb_operation_source(const struct sb_operation *operation)
{
	return &operation->source;
}

const struct sb_page *sb_operation_dest(const struct sb_operation *operation)
{
	return &operation->dest;
}

const uint8_t *sb_operation_contents(const struct sb_operation *operation)
{
	return operation->contents;
}

const uint8_t *sb_operation_before(const struct sb_operation *operation)
{
	return operation->before;
}

void sb_operations_first_copy(const struct sb_pages *pages, uint32_t count,
			      struct sb_page *source, struct sb_page *dest)
{
	*source = sb_pages_primary(pages, count - 1);
	*dest = sb_pages_upgrade(pages, count);
	sb_page_limit_to(source, dest);
}

void sb_operations_init(struct sb_operations *operations,
			const struct sb_table *table,
			enum sb_direction direction)
{
	operations->table = table;
	operations->direction = direction;
	/*
	 * The first copy is always left out.  For an install, the application
	 * has made it.  For a revert, the page is still where it would be
	 * copied to.
	 */
	operations->next = 1;
}

void sb_operations_deinit(struct sb_operations *operations)
{
	operations->table = NULL;
}

/*
 * Each pair of copies moves a page of the old image out of the way, and then
 * the same page of the new image into its place.  This starts from the last
 * page.
 */
static enum sb_error install(const struct sb_table *table,
			     const struct sb_flash *devices,
			     uint32_t position, struct sb_operation *operation)
{
	const struct sb_pages *pages = sb_table_pages(table);
	uint32_t page = sb_table_count(table) - 1 - position / 2;
	bool first = position % 2 == 0;
	uint8_t *old = first ? operation->contents : operation->before;
	enum sb_error error = sb_table_old_hash(table, devices, page, old);
	if (error != SB_OK) {
		return error;
	}
	if (first) {
		/* The last page never gets here, as its copy is left out. */
		operation->source = sb_pages_primary(pages, page);
		operation->dest = sb_pages_upgrade(pages, page + 1);
		return sb_table_new_hash(table, devices, page + 1,
					 operation->before);
	}
	operation->source = sb_pages_upgrade(pages, page);
	operation->dest = sb_pages_primary(pages, page);
	return sb_table_new_hash(table, devices, page, operation->contents);
}

/* This undoes the copies of an install, starting from the first page. */
static enum sb_error revert(const struct sb_table *table,
			    const struct sb_flash *devices, uint32_t position,
			    struct sb_operation *operation)
{
	const struct sb_pages *pages = sb_table_pages(table);
	uint32_t page = position / 2;
	bool first = position % 2 == 0;
	uint8_t *new = first ? operation->contents : operation->before;
	enum sb_error error = sb_table_new_hash(table, devices, page, new);
	if (error != SB_OK) {
		return error;
	}
	if (first) {
		/* The first page never gets here, as its copy is left out. */
		operation->source = sb_pages_primary(pages, page);
		operation->dest = sb_pages_upgrade(pages, page);
		return sb_table_old_hash(table, devices, page - 1,
					 operation->before);
	}
	operation->source = sb_pages_upgrade(pages, page + 1);
	operation->dest = sb_pages_primary(pages, page);
	return sb_table_old_hash(table, devices, page, operation->contents);
}

/* Whether the copy would leave its destination as it is. */
static bool changes_nothing(const struct sb_operation *operation)
{
	return sb_page_hash_equals(operation->before, operation->contents);
}

enum sb_error sb_operations_next(struct sb_operations *operations,
				 const struct sb_flash *devices,
				 struct sb_operation *operation, bool *found)
{
	const struct sb_table *table = operations->table;
	/* The table has more than 2 bytes for each page, so this fits. */
	while (operations->next < 2 * sb_table_count(table)) {
		uint32_t position = operations->next++;
		struct sb_operation next;
		enum sb_error error =
			operations->direction == SB_DIRECTION_INSTALL ?
				install(table, devices, position, &next) :
				revert(table, devices, position, &next);
		if (error != SB_OK) {
			return error;
		}
		/*
		 * If a copy would change nothing, there is no way to tell
		 * whether it has happened, so it is left out.
		 */
		if (changes_nothing(&next)) {
			continue;
		}
		/*
		 * The two can only differ for the last page of the largest
		 * image, which is no longer than the shorter of them.
		 */
		sb_page_limit_to(&next.source, &next.dest);
		*operation = next;
		*found = true;
		return SB_OK;
	}
	*found = false;
	return SB_OK;
}
