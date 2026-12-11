#ifndef ORACLE_GUI_FORCE_INCLUDE_H
#define ORACLE_GUI_FORCE_INCLUDE_H

#include <mgba/gba/interface.h>

// MSVC has no strcasestr. `gui-config.c` only runs on the GUI ports upstream, where the
// BSD/GNU function is available; the oracle supplies an ASCII implementation.
char* oracle_strcasestr(const char* haystack, const char* needle);
#define strcasestr(haystack, needle) oracle_strcasestr((haystack), (needle))

#endif
