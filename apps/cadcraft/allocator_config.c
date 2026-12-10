#include <mimalloc.h>

__attribute__((constructor))
static void configure_cadcraft_allocator(void) {
    // Purge unused pages promptly even when the application goes idle after closing a drawing.
    mi_option_set_default(mi_option_purge_delay, 0);
}
