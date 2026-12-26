/* chrome.c — cairo/pango starship box painter. */
#include "chrome.h"
#include "chrome_geom.h"
#include "theme.h"

#include <stdio.h>
#include <string.h>

typedef struct { double r, g, b; } chrome_rgb_t;

static chrome_rgb_t color(const char *hex)
{
    unsigned v = 0;
    chrome_rgb_t c = { 0, 0, 0 };
    if (hex && hex[0] == '#') sscanf(hex + 1, "%06x", &v);
    c.r = ((v >> 16) & 0xff) / 255.0;
    c.g = ((v >> 8) & 0xff) / 255.0;
    c.b = (v & 0xff) / 255.0;
    return c;
}

static PangoFontDescription *theme_font(PangoLayout *layout)
{
    const PangoFontDescription *current = pango_layout_get_font_description(layout);
    PangoFontDescription *font = current ? pango_font_description_copy(current)
                                         : pango_font_description_from_string(THEME_FONT_ROW);
    pango_font_description_set_family(font, THEME_FONT);
    return font;
}

static void draw_glyph(PangoLayout *layout, cairo_t *cr, const char *text,
                       double x, double y, chrome_rgb_t c, double alpha)
{
    pango_layout_set_text(layout, text, -1);
    cairo_set_source_rgba(cr, c.r, c.g, c.b, alpha);
    cairo_move_to(cr, x, y);
    pango_cairo_show_layout(cr, layout);
}

void chrome_cell_size(PangoLayout *layout, int *cell_w, int *cell_h)
{
    PangoFontDescription *old, *font;
    int rw = 0, rh = 0, mw = 0, mh = 0;
    if (!layout) {
        if (cell_w) *cell_w = 1;
        if (cell_h) *cell_h = 1;
        return;
    }
    old = pango_layout_get_font_description(layout)
        ? pango_font_description_copy(pango_layout_get_font_description(layout))
        : NULL;
    font = theme_font(layout);
    pango_layout_set_font_description(layout, font);
    pango_layout_set_text(layout, "\xe2\x94\x80", -1);
    pango_layout_get_pixel_size(layout, &rw, &rh);
    pango_layout_set_text(layout, "M", -1);
    pango_layout_get_pixel_size(layout, &mw, &mh);
    if (cell_w) *cell_w = rw > mw ? rw : mw;
    if (cell_h) *cell_h = rh > mh ? rh : mh;
    if (cell_w && *cell_w < 1) *cell_w = 1;
    if (cell_h && *cell_h < 1) *cell_h = 1;
    pango_layout_set_font_description(layout, old);
    if (old) pango_font_description_free(old);
    pango_font_description_free(font);
}

chrome_body_t chrome_paint_frame(cairo_t *cr, PangoLayout *layout,
                                 const char *title, int pixel_w, int pixel_h,
                                 double alpha)
{
    chrome_body_t body = { 0, 0, 0, 0, 1, 1, 0 };
    PangoFontDescription *old, *font;
    chrome_rgb_t bg = color(THEME_BG);
    chrome_rgb_t frame = color(THEME_ROSE);
    chrome_rgb_t pink = color(THEME_PINK);
    char clipped[256], segment[320];
    int outer, span, segment_len, dashes;

    if (!cr || !layout || pixel_w < 1 || pixel_h < 1) return body;
    if (alpha < 0) alpha = 0;
    if (alpha > 1) alpha = 1;
    chrome_cell_size(layout, &body.cell_w, &body.cell_h);
    outer = pixel_w / body.cell_w;
    if (outer < 4) outer = 4;
    body.inner_cols = outer - 4;
    span = chrome_span(body.inner_cols);
    body.x = 2 * body.cell_w;
    body.y = body.cell_h;
    body.width = body.inner_cols * body.cell_w;
    body.height = pixel_h - 2 * body.cell_h;
    if (body.height < 0) body.height = 0;

    old = pango_layout_get_font_description(layout)
        ? pango_font_description_copy(pango_layout_get_font_description(layout))
        : NULL;
    font = theme_font(layout);
    pango_layout_set_font_description(layout, font);
    cairo_set_source_rgba(cr, bg.r, bg.g, bg.b, alpha);
    cairo_rectangle(cr, 0, 0, pixel_w, pixel_h);
    cairo_fill(cr);

    chrome_ellipsize_title(clipped, sizeof clipped, title, body.inner_cols);
    segment_len = chrome_title_segment(segment, sizeof segment, clipped);
    if (segment_len < 0) segment_len = 0;
    dashes = chrome_dash_len(span, segment_len);
    draw_glyph(layout, cr, "\xe2\x95\xad", 0, 0, frame, alpha * 0.9);
    draw_glyph(layout, cr, "\xe2\x94\x80", body.cell_w, 0, frame, alpha * 0.9);
    draw_glyph(layout, cr, segment, 2 * body.cell_w, 0, pink, alpha);
    for (int i = 0; i < dashes; i++)
        draw_glyph(layout, cr, "\xe2\x94\x80",
                   (2 + segment_len + i) * body.cell_w, 0, frame, alpha * 0.9);
    draw_glyph(layout, cr, "\xe2\x95\xae", (outer - 1) * body.cell_w, 0,
               frame, alpha * 0.9);

    for (int y = body.cell_h; y < pixel_h - body.cell_h; y += body.cell_h) {
        draw_glyph(layout, cr, "\xe2\x94\x82", 0, y, frame, alpha * 0.9);
        draw_glyph(layout, cr, "\xe2\x94\x82", (outer - 1) * body.cell_w, y,
                   frame, alpha * 0.9);
    }
    {
        int bottom_y = pixel_h - body.cell_h;
        draw_glyph(layout, cr, "\xe2\x95\xb0", 0, bottom_y, frame, alpha * 0.9);
        for (int i = 0; i < span; i++)
            draw_glyph(layout, cr, "\xe2\x94\x80", (i + 1) * body.cell_w,
                       bottom_y, frame, alpha * 0.9);
        draw_glyph(layout, cr, "\xe2\x95\xaf", (outer - 1) * body.cell_w,
                   bottom_y, frame, alpha * 0.9);
    }

    pango_layout_set_font_description(layout, old);
    if (old) pango_font_description_free(old);
    pango_font_description_free(font);
    return body;
}
