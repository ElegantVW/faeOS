/* wall.c — the house wallpaper, painted by Jana herself.
 *
 * feh was the last foreign hand on the root window. This paints the config's
 * `wallpaper` image onto a root-sized pixmap (cover-fit, centered) and makes
 * it the root background. PNG only — the house wallpaper is a PNG, and
 * pulling Imlib or gdk-pixbuf in for JPEGs is a dependency we don't want. */
#include "wall.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <X11/Xlib.h>
#include <cairo/cairo-xlib.h>

static char *expand_tilde(const char *path)
{
    static char buf[1024];
    const char *home;
    if (path[0] != '~') return (char *)path;
    home = getenv("HOME");
    if (!home) return (char *)path;
    snprintf(buf, sizeof buf, "%s%s", home, path + 1);
    return buf;
}

void wall_apply(wm_t *wm, const char *path)
{
    cairo_surface_t *img, *surf;
    cairo_t *cr;
    Pixmap pix;
    double iw, ih, scale;
    int sw = wm->sw, sh = wm->sh;

    if (!path || !*path) return;
    img = cairo_image_surface_create_from_png(expand_tilde(path));
    if (cairo_surface_status(img) != CAIRO_STATUS_SUCCESS) {
        cairo_surface_destroy(img);
        return;   /* missing or broken wallpaper: leave the root alone */
    }
    iw = cairo_image_surface_get_width(img);
    ih = cairo_image_surface_get_height(img);
    if (iw < 1 || ih < 1 || sw < 1 || sh < 1) {
        cairo_surface_destroy(img);
        return;
    }

    pix = XCreatePixmap(wm->dpy, wm->root, (unsigned)sw, (unsigned)sh,
                        (unsigned)DefaultDepth(wm->dpy, wm->scr));
    surf = cairo_xlib_surface_create(wm->dpy, pix,
                                     DefaultVisual(wm->dpy, wm->scr),
                                     sw, sh);
    cr = cairo_create(surf);
    cairo_set_operator(cr, CAIRO_OPERATOR_SOURCE);
    cairo_set_source_rgb(cr, 0x0d / 255.0, 0x05 / 255.0, 0x0a / 255.0);
    cairo_paint(cr);
    scale = sw / iw > sh / ih ? sw / iw : sh / ih;
    cairo_translate(cr, (sw - iw * scale) / 2.0, (sh - ih * scale) / 2.0);
    cairo_scale(cr, scale, scale);
    cairo_set_source_surface(cr, img, 0, 0);
    cairo_paint(cr);
    cairo_destroy(cr);
    cairo_surface_destroy(surf);
    cairo_surface_destroy(img);

    XSetWindowBackgroundPixmap(wm->dpy, wm->root, pix);
    XClearWindow(wm->dpy, wm->root);
    XFreePixmap(wm->dpy, pix);   /* X keeps its own reference */
    XFlush(wm->dpy);
}
