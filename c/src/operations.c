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

const struct sb_page *
sb_operation_replaced(const struct sb_operation *operation)
{
	return &operation->replaced;
}

const uint8_t *sb_operation_before(const struct sb_operation *operation)
{
	return operation->before;
}

enum sb_image sb_direction_target(enum sb_direction direction)
{
	return direction == SB_DIRECTION_INSTALL ? SB_IMAGE_NEW : SB_IMAGE_OLD;
}

/*
 * Find where an upgrade in this direction copies a page of an image from, and
 * where to.  The image has `size` bytes, and must have the page.
 */
static void find_places(const struct sb_pages *pages,
			enum sb_direction direction, enum sb_image image,
			uint32_t page, uint32_t size, struct sb_page *source,
			struct sb_page *dest)
{
	struct sb_page primary = sb_pages_primary(pages, page, size);
	struct sb_page upgrade = sb_pages_upgrade(pages, image, page, size);
	bool to_primary = image == sb_direction_target(direction);
	*source = to_primary ? upgrade : primary;
	*dest = to_primary ? primary : upgrade;
}

/* The number of pages in each image, which decides what a swap copies. */
struct counts {
	uint32_t old_image;
	uint32_t new_image;
};

static struct counts find_counts(const struct sb_pages *pages,
				 const struct sb_sizes *sizes)
{
	return (struct counts){
		.old_image = sb_pages_count(pages, sizes->old_image),
		.new_image = sb_pages_count(pages, sizes->new_image),
	};
}

static uint32_t smaller(const struct counts *counts)
{
	return counts->old_image < counts->new_image ? counts->old_image :
						       counts->new_image;
}

/*
 * How many pairs of copies there are.  An install only has them for the pages
 * that both images have.
 */
static uint32_t pairs(const struct counts *counts, enum sb_direction direction)
{
	return direction == SB_DIRECTION_INSTALL ? smaller(counts) :
						   counts->new_image;
}

/*
 * Find the page of the other image that a copy of this one overwrites.  If
 * there is none, this is false, and the swap does not make the copy.
 */
static bool find_replaced(const struct counts *counts,
			  enum sb_direction direction, enum sb_image image,
			  uint32_t page, uint32_t *replaced)
{
	bool is_old = image == SB_IMAGE_OLD;
	uint32_t count = is_old ? counts->old_image : counts->new_image;
	uint32_t other = is_old ? counts->new_image : counts->old_image;
	if (image == sb_direction_target(direction)) {
		/* Both are in the same place in the primary slot. */
		*replaced = page;
	} else if (is_old) {
		/* The upgrade slot has the old image one page further. */
		*replaced = page + 1;
	} else if (page != 0) {
		*replaced = page - 1;
	} else {
		return false;
	}
	return page < count && *replaced < other;
}

/*
 * Find the position of the copy that moves a page of an image.  This is false
 * if the swap does not copy that page.  It counts the copies that are left out.
 */
static bool find_position(const struct counts *counts,
			  enum sb_direction direction, enum sb_image image,
			  uint32_t page, uint32_t *position)
{
	/* The destination has to have a page of the other image already. */
	uint32_t replaced;
	if (!find_replaced(counts, direction, image, page, &replaced)) {
		return false;
	}
	uint32_t pair = direction == SB_DIRECTION_INSTALL ?
				pairs(counts, direction) - 1 - page :
				page;
	/* Each pair first moves one image out of the way of the other. */
	bool is_second = image == sb_direction_target(direction);
	*position = 2 * pair + (is_second ? 1 : 0);
	return true;
}

/* Find which copy has this position.  This gives the image, and its page. */
static enum sb_image find_copy(const struct counts *counts,
			       enum sb_direction direction, uint32_t position,
			       uint32_t *page)
{
	enum sb_image target = sb_direction_target(direction);
	*page = direction == SB_DIRECTION_INSTALL ?
			pairs(counts, direction) - 1 - position / 2 :
			position / 2;
	return position % 2 == 0 ? sb_image_other(target) : target;
}

void sb_copies_init_in_advance(struct sb_copies *copies,
			       const struct sb_pages *pages,
			       const struct sb_sizes *sizes)
{
	struct counts counts = find_counts(pages, sizes);
	copies->direction = SB_DIRECTION_INSTALL;
	if (counts.new_image <= counts.old_image) {
		copies->image = SB_IMAGE_OLD;
		copies->first = counts.new_image - 1;
		copies->end = counts.old_image;
	} else {
		copies->image = SB_IMAGE_NEW;
		copies->first = counts.old_image;
		copies->end = counts.new_image;
	}
	copies->size = sb_sizes_of(sizes, copies->image);
}

void sb_copies_init_to_repair(struct sb_copies *copies,
			      const struct sb_pages *pages,
			      const struct sb_sizes *sizes)
{
	struct counts counts = find_counts(pages, sizes);
	*copies = (struct sb_copies){
		.direction = SB_DIRECTION_REVERT,
		.image = SB_IMAGE_OLD,
		.size = sizes->old_image,
		.first = smaller(&counts),
		.end = counts.old_image,
	};
}

void sb_copies_init_of_new(struct sb_copies *copies,
			   const struct sb_pages *pages, uint32_t size)
{
	*copies = (struct sb_copies){
		.direction = SB_DIRECTION_INSTALL,
		.image = SB_IMAGE_NEW,
		.size = size,
		.first = 0,
		.end = sb_pages_count(pages, size),
	};
}

enum sb_image sb_copies_image(const struct sb_copies *copies)
{
	return copies->image;
}

uint32_t sb_copies_first(const struct sb_copies *copies)
{
	return copies->first;
}

uint32_t sb_copies_end(const struct sb_copies *copies)
{
	return copies->end;
}

void sb_copies_places(const struct sb_copies *copies,
		      const struct sb_pages *pages, uint32_t page,
		      struct sb_page *source, struct sb_page *dest)
{
	find_places(pages, copies->direction, copies->image, page, copies->size,
		    source, dest);
}

void sb_progress_init(struct sb_progress *progress,
		      const struct sb_table *table,
		      enum sb_direction direction,
		      const struct sb_operation *first)
{
	progress->direction = direction;
	progress->sizes = *sb_table_sizes(table);
	struct counts counts =
		find_counts(sb_table_pages(table), &progress->sizes);
	/* The table has more than 2 bytes for each page, so this fits. */
	progress->position = first != NULL ? first->position :
					     2 * pairs(&counts, direction);
}

uint32_t sb_progress_size(const struct sb_progress *progress,
			  enum sb_image image)
{
	return sb_sizes_of(&progress->sizes, image);
}

struct sb_page sb_progress_place(const struct sb_progress *progress,
				 const struct sb_pages *pages,
				 enum sb_image image, uint32_t page,
				 enum sb_reading *reading)
{
	uint32_t size = sb_progress_size(progress, image);
	struct sb_page source;
	struct sb_page dest;
	find_places(pages, progress->direction, image, page, size, &source,
		    &dest);
	struct counts counts = find_counts(pages, &progress->sizes);
	uint32_t position;
	if (find_position(&counts, progress->direction, image, page,
			  &position)) {
		bool moved = position < progress->position;
		*reading = moved ? SB_READING_STABLE : SB_READING_UNSTABLE;
		return moved ? dest : source;
	}
	*reading = SB_READING_STABLE;
	return progress->direction == SB_DIRECTION_REVERT ?
		       sb_pages_upgrade(pages, image, page, size) :
		       dest;
}

void sb_operations_init(struct sb_operations *operations,
			const struct sb_table *table,
			enum sb_direction direction)
{
	operations->table = table;
	operations->direction = direction;
	operations->next = 0;
}

void sb_operations_deinit(struct sb_operations *operations)
{
	operations->table = NULL;
}

/*
 * Work out one operation, which copies a page of an image over the page
 * `replaced` of the other one.  Its position is already there.
 */
static enum sb_error fill_operation(const struct sb_operations *operations,
				    const struct sb_flash *devices,
				    enum sb_image image, uint32_t page,
				    uint32_t replaced,
				    struct sb_operation *operation)
{
	const struct sb_table *table = operations->table;
	const struct sb_pages *pages = sb_table_pages(table);
	const struct sb_sizes *sizes = sb_table_sizes(table);
	enum sb_image other = sb_image_other(image);
	uint32_t other_size = sb_sizes_of(sizes, other);
	find_places(pages, operations->direction, image, page,
		    sb_sizes_of(sizes, image), &operation->source,
		    &operation->dest);
	operation->replaced =
		image == sb_direction_target(operations->direction) ?
			sb_pages_primary(pages, replaced, other_size) :
			sb_pages_upgrade(pages, other, replaced, other_size);
	enum sb_error error = sb_table_hash(table, devices, image, page,
					    operation->contents);
	if (error != SB_OK) {
		return error;
	}
	return sb_table_hash(table, devices, other, replaced,
			     operation->before);
}

enum sb_error sb_operations_next(struct sb_operations *operations,
				 const struct sb_flash *devices,
				 struct sb_operation *operation, bool *found)
{
	const struct sb_table *table = operations->table;
	enum sb_direction direction = operations->direction;
	struct counts counts =
		find_counts(sb_table_pages(table), sb_table_sizes(table));
	*found = false;
	/* The table has more than 2 bytes for each page, so this fits. */
	while (operations->next < 2 * pairs(&counts, direction)) {
		struct sb_operation next = { .position = operations->next++ };
		uint32_t page;
		enum sb_image image =
			find_copy(&counts, direction, next.position, &page);
		uint32_t replaced;
		if (!find_replaced(&counts, direction, image, page,
				   &replaced)) {
			continue;
		}
		enum sb_error error = fill_operation(operations, devices, image,
						     page, replaced, &next);
		if (error != SB_OK) {
			return error;
		}
		/*
		 * Copying the same contents would only take time and wear.  A
		 * hash covers no more than the image has there, so these also
		 * differ if only the lengths do.
		 */
		if (!sb_page_hash_equals(next.before, next.contents)) {
			*operation = next;
			*found = true;
			return SB_OK;
		}
	}
	return SB_OK;
}
