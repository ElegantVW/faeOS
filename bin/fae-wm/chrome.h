/* chrome.h — cairo/pango starship box painter. */
#ifndef FAE_WM_CHROME_H
#define FAE_WM_CHROME_H

#include <cairo/cairo.h>
#include <pango/pangocairo.h>

typedef struct {
    int x, y;
    int width, height;
    int cell_w, cell_h;
    int inner_cols;
} chrome_body_t;

/* Body origin is two cells from the left (the border plus its space pad) and
 * one cell below the top rule. Body width excludes both inner space pads. */
void chrome_cell_size(PangoLayout *layout, int *cell_w, int *cell_h);
chrome_body_t chrome_paint_frame(cairo_t *cr, PangoLayout *layout,
                                 const char *title, int pixel_w, int pixel_h,
                                 double alpha);

#endif /* FAE_WM_CHROME_H */
