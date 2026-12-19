// Check the entropy stream before the Rust decoder renders a JPEG. Some
// decoders synthesize pixels after premature EOF, even with an EOI marker.
// Keep libjpeg's nonlocal error handling entirely within C.
#include <stddef.h>
#include <stdio.h>
#include <setjmp.h>
#include <string.h>
#include <jpeglib.h>

struct errors {
    struct jpeg_error_mgr base;
    jmp_buf jump;
};

static void fail(j_common_ptr c) {
    longjmp(((struct errors *)c->err)->jump, 1);
}

static void message(j_common_ptr c, int level) {
    if (level < 0) fail(c);
}

static int check(j_decompress_ptr c, struct errors *errors,
                 const unsigned char *data, size_t len, unsigned w, unsigned h) {
    c->err = jpeg_std_error(&errors->base);
    c->err->error_exit = fail;
    c->err->emit_message = message;
    if (setjmp(errors->jump)) return 0;
    jpeg_create_decompress(c);
    jpeg_mem_src(c, data, len);
    jpeg_save_markers(c, JPEG_APP0 + 2, 14);
    if (jpeg_read_header(c, TRUE) != JPEG_HEADER_OK ||
        c->image_width != w || c->image_height != h) return 0;
    // Retain just the APP2 prefix to detect incomplete or duplicate ICC
    // segments that the pixel decoder would otherwise silently drop.
    unsigned char seen[256] = {0};
    unsigned expected = 0, parts = 0;
    for (jpeg_saved_marker_ptr m = c->marker_list; m; m = m->next) {
        if (m->data_length < 12 || memcmp(m->data, "ICC_PROFILE", 12)) continue;
        if (m->data_length != 14) return -2;
        unsigned index = m->data[12], total = m->data[13];
        if (!index || index > total || seen[index] || (expected && total != expected))
            return -2;
        seen[index] = 1;
        expected = total;
        ++parts;
    }
    if (parts != expected) return -2;
    // Traverse every MCU, with minimal IDCT work and a single scratch row.
    c->scale_num = 1;
    c->scale_denom = 8;
    if (!jpeg_start_decompress(c)) return 0;
    JSAMPARRAY row = (*c->mem->alloc_sarray)((j_common_ptr)c, JPOOL_IMAGE,
        c->output_width * c->output_components, 1);
    while (c->output_scanline < c->output_height)
        if (jpeg_read_scanlines(c, row, 1) != 1) return 0;
    if (!jpeg_finish_decompress(c)) return 0;
    if (c->src->bytes_in_buffer) return -1;
    return parts ? 2 : 1;
}

int jpeg_check(const unsigned char *data, size_t len, unsigned w, unsigned h) {
    struct jpeg_decompress_struct c = {0};
    struct errors errors;
    int result = check(&c, &errors, data, len, w, h);
    jpeg_destroy_decompress(&c);
    return result;
}
