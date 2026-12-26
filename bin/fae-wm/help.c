/* help.c — Super+h overlay: Jana box frame and fade. */
#include "help.h"
#include "theme.h"
#include "chrome.h"
#include "chrome_geom.h"
#include "mon.h"

#include <string.h>
#include <time.h>
#include <X11/Xlib.h>
#include <X11/Xatom.h>
#include <X11/Xutil.h>
#include <cairo/cairo-xlib.h>
#include <pango/pangocairo.h>

#define HELP_MS 180

static const char *HELP =
    "Super+d           launch\n"
    "Super+Shift+q     close\n"
    "titlebar – ▢ ×    min / max / close\n"
    "Super+m           minimize\n"
    "Super+Shift+f     maximize\n"
    "Super+f           fullscreen\n"
    "Super+v / s       next split stacked / columns\n"
    "Super+e           even this split\n"
    "Super+t           dwindle / master-stack\n"
    "Super+r then hjkl grow (tile) or resize (float)\n"
    "Super+Shift+Space float / tile\n"
    "Super+j k l ;     focus (crosses screens)\n"
    "Super+Shift+jkl;  swap, or send to the other screen\n"
    "Super+1..0        both screens\n"
    "Super+Return      terminal\n"
    "Super+= / -       dock size\n"
    "\n"
    "Super+h or Esc    close this";

static Window help_w = None;
static int help_width;
static int help_height;
static Pixmap help_pix = None;
static cairo_surface_t *help_surf = NULL;
static GC help_gc = None;
static Visual *help_vis;
static int help_depth;
static Colormap help_cmap;
static int help_on;
static int help_out; /* fading out */
static long help_t0;

static long now_ms(void)
{
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return ts.tv_sec * 1000L + ts.tv_nsec / 1000000L;
}

static double ease(double t)
{
    if (t < 0) t = 0;
    if (t > 1) t = 1;
    return 1.0 - (1.0 - t) * (1.0 - t);
}

int help_visible(void)
{
    return help_w != None;
}

static void help_buffer_free(Display *dpy)
{
    if (help_surf) { cairo_surface_destroy(help_surf); help_surf = NULL; }
    if (help_pix != None) { XFreePixmap(dpy, help_pix); help_pix = None; }
}

static int help_buffer_ok(Display *dpy, Window root)
{
    if (help_pix != None && help_surf) return 1;
    help_buffer_free(dpy);
    int depth = help_depth ? help_depth : DefaultDepth(dpy, DefaultScreen(dpy));
    Visual *vis = help_vis ? help_vis : DefaultVisual(dpy, DefaultScreen(dpy));
    help_pix = XCreatePixmap(dpy, help_w ? help_w : root,
                             (unsigned)help_width, (unsigned)help_height,
                             (unsigned)depth);
    help_surf = cairo_xlib_surface_create(dpy, help_pix, vis,
                                          help_width, help_height);
    if (help_gc == None && help_w != None)
        help_gc = XCreateGC(dpy, help_w, 0, NULL);
    return help_pix != None && help_surf != NULL;
}

static double help_alpha(void)
{
    double t = (double)(now_ms() - help_t0) / (double)HELP_MS;
    t = ease(t);
    if (help_out) return 1.0 - t;
    return t;
}

static void help_paint(wm_t *wm)
{
    if (help_w == None || !help_buffer_ok(wm->dpy, wm->root)) return;
    cairo_t *cr = cairo_create(help_surf);
    cairo_set_operator(cr, CAIRO_OPERATOR_SOURCE);
    cairo_set_source_rgba(cr, 0, 0, 0, 0);
    cairo_paint(cr);
    cairo_set_operator(cr, CAIRO_OPERATOR_OVER);

    cairo_push_group(cr);
    PangoContext *ctx =
        pango_font_map_create_context(pango_cairo_font_map_get_default());
    PangoLayout *lay = pango_layout_new(ctx);
    PangoFontDescription *desc =
        pango_font_description_from_string(THEME_FONT ":size=11");
    pango_layout_set_font_description(lay, desc);
    chrome_body_t body = chrome_paint_frame(cr, lay, "Jana - Help",
                                             help_width, help_height, 1.0);
    pango_layout_set_text(lay, HELP, -1);
    pango_layout_set_width(lay, body.width * PANGO_SCALE);
    cairo_set_source_rgb(cr, 0xff / 255.0, 0xe3 / 255.0, 0xee / 255.0);
    cairo_move_to(cr, body.x, body.y + 6);
    pango_cairo_show_layout(cr, lay);

    cairo_pop_group_to_source(cr);
    cairo_paint_with_alpha(cr, help_alpha());

    cairo_destroy(cr);
    pango_font_description_free(desc);
    g_object_unref(lay);
    g_object_unref(ctx);
    cairo_surface_flush(help_surf);
    if (help_gc == None)
        help_gc = XCreateGC(wm->dpy, help_w, 0, NULL);
    XCopyArea(wm->dpy, help_pix, help_w, help_gc, 0, 0,
              (unsigned)help_width, (unsigned)help_height, 0, 0);
    XFlush(wm->dpy);
}

static void help_destroy(wm_t *wm)
{
    help_buffer_free(wm->dpy);
    if (help_gc != None) {
        XFreeGC(wm->dpy, help_gc);
        help_gc = None;
    }
    if (help_w != None) {
        XDestroyWindow(wm->dpy, help_w);
        help_w = None;
    }
    help_on = 0;
    help_out = 0;
}

void help_hide(wm_t *wm)
{
    if (help_w == None) return;
    if (help_out) return;
    help_out = 1;
    help_t0 = now_ms();
    help_paint(wm);
}

void help_toggle(wm_t *wm)
{
    if (help_w != None && !help_out) {
        help_hide(wm);
        return;
    }
    if (help_w != None)
        help_destroy(wm);

    int mx, my, mw, mh, x, y, text_w, text_h, cell_w, cell_h, inner;
    PangoContext *ctx;
    PangoLayout *lay;
    PangoFontDescription *desc;
    char title_seg[64];
    int title_len;
    mon_rect(wm, mon_of(wm, wm->focus), &mx, &my, &mw, &mh);
    ctx = pango_font_map_create_context(pango_cairo_font_map_get_default());
    lay = pango_layout_new(ctx);
    desc = pango_font_description_from_string(THEME_FONT ":size=11");
    pango_layout_set_font_description(lay, desc);
    pango_layout_set_text(lay, HELP, -1);
    pango_layout_get_pixel_size(lay, &text_w, &text_h);
    chrome_cell_size(lay, &cell_w, &cell_h);
    inner = (text_w + cell_w - 1) / cell_w;
    title_len = chrome_title_segment(title_seg, sizeof title_seg, "Jana - Help");
    if (inner < title_len - 1) inner = title_len - 1;
    help_width = chrome_outer(chrome_span(inner)) * cell_w;
    help_height = 2 * cell_h + text_h + 12;
    pango_font_description_free(desc);
    g_object_unref(lay);
    g_object_unref(ctx);
    x = mx + (mw - help_width) / 2;
    y = my + (mh - help_height) / 2;
    Display *dpy = wm->dpy;
    int scr = wm->scr;
    XSetWindowAttributes attr;
    memset(&attr, 0, sizeof attr);
    attr.override_redirect = True;
    attr.background_pixel = 0;
    attr.border_pixel = 0;
    attr.event_mask = ExposureMask | KeyPressMask;
    unsigned vmask = CWOverrideRedirect | CWBackPixel | CWBorderPixel | CWEventMask;
    Visual *vis = DefaultVisual(dpy, scr);
    int depth = DefaultDepth(dpy, scr);
    XVisualInfo tpl;
    memset(&tpl, 0, sizeof tpl);
    tpl.screen = scr;
    tpl.depth = 32;
    tpl.class = TrueColor;
    int nvi = 0;
    XVisualInfo *vi = XGetVisualInfo(dpy,
        VisualScreenMask | VisualDepthMask | VisualClassMask, &tpl, &nvi);
    if (vi && nvi > 0) {
        vis = vi[0].visual;
        depth = 32;
        help_vis = vis;
        help_depth = 32;
        help_cmap = XCreateColormap(dpy, wm->root, vis, AllocNone);
        attr.colormap = help_cmap;
        vmask |= CWColormap;
        XFree(vi);
    } else {
        if (vi) XFree(vi);
        help_vis = vis;
        help_depth = depth;
    }
    help_w = XCreateWindow(dpy, wm->root, x, y, (unsigned)help_width,
                           (unsigned)help_height, 0, depth, InputOutput, vis,
                           vmask, &attr);
    XStoreName(dpy, help_w, "fae-help");
    {
        XClassHint ch;
        ch.res_name = "fae-help";
        ch.res_class = "fae-help";
        XSetClassHint(dpy, help_w, &ch);
    }
    XMapRaised(dpy, help_w);
    help_on = 1;
    help_out = 0;
    help_t0 = now_ms();
    help_paint(wm);
}

int help_is_win(Window w)
{
    return help_w != None && w == help_w;
}

void help_expose(wm_t *wm)
{
    if (help_w != None) help_paint(wm);
}

void help_tick(wm_t *wm)
{
    if (help_w == None) return;
    long el = now_ms() - help_t0;
    if (el < HELP_MS) {
        help_paint(wm);
        return;
    }
    if (help_out)
        help_destroy(wm);
}
