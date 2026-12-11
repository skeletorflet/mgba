#ifndef ORACLE_PNG_H
#define ORACLE_PNG_H

// `gui-runner.c` reads savestate screenshots through libpng. The oracle never links the
// runner object, so the types and functions it mentions only need declarations here.
#include <stddef.h>

struct VFile;

typedef struct png_struct_def* png_structp;
typedef struct png_info_def* png_infop;
typedef struct png_unknown_chunk_def* png_unknown_chunkp;

png_infop png_create_info_struct(png_structp png);
unsigned png_get_image_width(png_structp png, png_infop info);
unsigned png_get_image_height(png_structp png, png_infop info);

#endif
