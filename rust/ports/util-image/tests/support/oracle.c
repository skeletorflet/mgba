/* Test oracle for the mGBA image utilities.
 *
 * The C structures are exposed through flat accessors over `struct mImage`. PNG is exercised
 * through `mImageSaveVF`/`mImageLoadVF` over an in-memory VFile, so the vendored libpng output is
 * the reference the Rust PNG encoder/decoder is compared against.
 */

#include <mgba-util/common.h>
#include <mgba-util/image.h>
#include <mgba-util/image/export.h>
#include <mgba-util/image/png-io.h>
#include <mgba-util/vfs.h>

struct mImage* oracle_image_create(unsigned width, unsigned height, unsigned stride, int format) {
	return mImageCreateWithStride(width, height, stride, (enum mColorFormat) format);
}

struct mImage* oracle_image_from_buffer(unsigned width, unsigned height, unsigned stride, int format, const void* pixels) {
	return mImageCreateFromConstBuffer(width, height, stride, (enum mColorFormat) format, pixels);
}

struct mImage* oracle_image_convert(const struct mImage* image, int format) {
	return mImageConvertToFormat(image, (enum mColorFormat) format);
}

void oracle_image_destroy(struct mImage* image) {
	if (image) {
		mImageDestroy(image);
	}
}

unsigned oracle_image_width(const struct mImage* image) {
	return image->width;
}

unsigned oracle_image_height(const struct mImage* image) {
	return image->height;
}

unsigned oracle_image_stride(const struct mImage* image) {
	return image->stride;
}

unsigned oracle_image_depth(const struct mImage* image) {
	return image->depth;
}

int oracle_image_format(const struct mImage* image) {
	return image->format;
}

unsigned oracle_image_pal_size(const struct mImage* image) {
	return image->palSize;
}

uint32_t oracle_image_palette(const struct mImage* image, unsigned index) {
	return image->palette ? image->palette[index] : 0;
}

const uint8_t* oracle_image_data(const struct mImage* image) {
	return image->data;
}

size_t oracle_image_data_size(const struct mImage* image) {
	return (size_t) image->stride * image->height * image->depth;
}

uint32_t oracle_get_pixel_raw(const struct mImage* image, unsigned x, unsigned y) {
	return mImageGetPixelRaw(image, x, y);
}

uint32_t oracle_get_pixel(const struct mImage* image, unsigned x, unsigned y) {
	return mImageGetPixel(image, x, y);
}

void oracle_set_pixel_raw(struct mImage* image, unsigned x, unsigned y, uint32_t color) {
	mImageSetPixelRaw(image, x, y, color);
}

void oracle_set_pixel(struct mImage* image, unsigned x, unsigned y, uint32_t color) {
	mImageSetPixel(image, x, y, color);
}

void oracle_set_palette_size(struct mImage* image, unsigned count) {
	mImageSetPaletteSize(image, count);
}

void oracle_set_palette_entry(struct mImage* image, unsigned index, uint32_t color) {
	mImageSetPaletteEntry(image, index, color);
}

void oracle_blit(struct mImage* image, const struct mImage* source, int x, int y) {
	mImageBlit(image, source, x, y);
}

void oracle_composite(struct mImage* image, const struct mImage* source, int x, int y) {
	mImageComposite(image, source, x, y);
}

void oracle_composite_alpha(struct mImage* image, const struct mImage* source, int x, int y, float alpha) {
	mImageCompositeWithAlpha(image, source, x, y, alpha);
}

uint32_t oracle_color_convert(uint32_t color, int from, int to) {
	return mColorConvert(color, (enum mColorFormat) from, (enum mColorFormat) to);
}

uint32_t oracle_image_color_convert(uint32_t color, const struct mImage* image, int to) {
	return mImageColorConvert(color, image, (enum mColorFormat) to);
}

uint32_t oracle_mix_argb8(uint32_t colorA, uint32_t colorB) {
	return mColorMixARGB8(colorA, colorB);
}

struct OraclePainter {
	struct mPainter p;
};

struct OraclePainter* oracle_painter_create(struct mImage* backing) {
	struct OraclePainter* painter = calloc(1, sizeof(*painter));
	if (!painter) {
		return NULL;
	}
	mPainterInit(&painter->p, backing);
	return painter;
}

void oracle_painter_destroy(struct OraclePainter* painter) {
	free(painter);
}

void oracle_painter_set(struct OraclePainter* painter, int blend, int fill, unsigned strokeWidth,
	uint32_t strokeColor, uint32_t fillColor) {
	painter->p.blend = blend;
	painter->p.fill = fill;
	painter->p.strokeWidth = strokeWidth;
	painter->p.strokeColor = strokeColor;
	painter->p.fillColor = fillColor;
}

uint32_t oracle_painter_fill_color(const struct OraclePainter* painter) {
	return painter->p.fillColor;
}

uint32_t oracle_painter_stroke_color(const struct OraclePainter* painter) {
	return painter->p.strokeColor;
}

void oracle_painter_draw_rectangle(struct OraclePainter* painter, int x, int y, int width, int height) {
	mPainterDrawRectangle(&painter->p, x, y, width, height);
}

void oracle_painter_draw_line(struct OraclePainter* painter, int x1, int y1, int x2, int y2) {
	mPainterDrawLine(&painter->p, x1, y1, x2, y2);
}

void oracle_painter_draw_circle(struct OraclePainter* painter, int x, int y, int diameter) {
	mPainterDrawCircle(&painter->p, x, y, diameter);
}

void oracle_painter_draw_mask(struct OraclePainter* painter, const struct mImage* mask, int x, int y) {
	mPainterDrawMask(&painter->p, mask, x, y);
}

static uint8_t* _slurp(struct VFile* vf, size_t* size) {
	ssize_t fileSize = vf->size(vf);
	if (fileSize < 0) {
		*size = 0;
		return NULL;
	}
	uint8_t* buffer = malloc((size_t) fileSize + 1);
	if (!buffer) {
		*size = 0;
		return NULL;
	}
	vf->seek(vf, 0, SEEK_SET);
	size_t read = vf->read(vf, buffer, (size_t) fileSize);
	*size = read;
	buffer[read] = '\0';
	return buffer;
}

bool oracle_is_png(const uint8_t* data, size_t size) {
	struct VFile* vf = VFileMemChunk(data, size);
	if (!vf) {
		return false;
	}
	bool is = isPNG(vf);
	vf->close(vf);
	return is;
}

bool oracle_save_png(const struct mImage* image, uint8_t** out, size_t* size) {
	*out = NULL;
	*size = 0;
	struct VFile* vf = VFileMemChunk(NULL, 0);
	if (!vf) {
		return false;
	}
	bool ok = mImageSaveVF(image, vf, "png");
	if (ok) {
		*out = _slurp(vf, size);
		ok = *out != NULL;
	}
	vf->close(vf);
	return ok;
}

struct mImage* oracle_load_png(const uint8_t* data, size_t size) {
	struct VFile* vf = VFileMemChunk(data, size);
	if (!vf) {
		return NULL;
	}
	struct mImage* image = mImageLoadVF(vf);
	vf->close(vf);
	return image;
}

struct mImage* oracle_load_file(const char* path) {
	return mImageLoad(path);
}

bool oracle_save_file(const struct mImage* image, const char* path, const char* format) {
	return mImageSave(image, path, format);
}

void oracle_free(void* pointer) {
	free(pointer);
}

bool oracle_export_riff(const uint16_t* colors, size_t entries, uint8_t** out, size_t* size) {
	*out = NULL;
	*size = 0;
	struct VFile* vf = VFileMemChunk(NULL, 0);
	if (!vf) {
		return false;
	}
	bool ok = mPaletteExportRIFF(vf, entries, colors);
	if (ok) {
		*out = _slurp(vf, size);
		ok = *out != NULL;
	}
	vf->close(vf);
	return ok;
}

bool oracle_export_act(const uint16_t* colors, size_t entries, uint8_t** out, size_t* size) {
	*out = NULL;
	*size = 0;
	struct VFile* vf = VFileMemChunk(NULL, 0);
	if (!vf) {
		return false;
	}
	bool ok = mPaletteExportACT(vf, entries, colors);
	if (ok) {
		*out = _slurp(vf, size);
		ok = *out != NULL;
	}
	vf->close(vf);
	return ok;
}
