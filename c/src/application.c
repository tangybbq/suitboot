/* SPDX-License-Identifier: Apache-2.0 */

#include "suitboot/application.h"

enum sb_error sb_request(struct sb_flash *devices, size_t count,
			 const struct sb_layout *layout)
{
	(void)devices;
	(void)count;
	(void)layout;
	return SB_ERROR_NOT_IMPLEMENTED;
}

enum sb_error sb_confirm(struct sb_flash *devices, size_t count,
			 const struct sb_layout *layout)
{
	(void)devices;
	(void)count;
	(void)layout;
	return SB_ERROR_NOT_IMPLEMENTED;
}

enum sb_error sb_clean_up(struct sb_flash *devices, size_t count,
			  const struct sb_layout *layout)
{
	(void)devices;
	(void)count;
	(void)layout;
	return SB_ERROR_NOT_IMPLEMENTED;
}
