/* jana-shot — the house screenshot tool.
 *
 *   jana-shot              full screen -> ~/Pictures/shots/jana-<stamp>.png
 *   jana-shot -s           drag a rectangle, shoot that region
 *   jana-shot out.png      explicit destination
 *
 * No ImageMagick, no scrot: Xlib plus cairo's PNG writer is the whole
 * dependency list. The rubber band is a 32-bit overlay so the region is
 * visible over any wallpaper. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#include <X11/Xlib.h>
#include <X11/Xatom.h>
#include <X11/Xutil.h>
#include <X11/keysym.h>
#include <cairo/cairo.h>

static Display *dpy;
static int scr;
static Window root;

static void die(const char *msg)
{
    fprintf(stderr, "jana-shot: %s\n", msg);
    exit(1);
}

/* ZPixmap 24/32-bit little-endian -> ARGB32. The wire layout is BGRX; ARGB32
 * is BGRA premultiplied, so only the alpha byte needs writing. */
static cairo_surface_t *grab_region(int x, int y, int w, int h)
{
    XImage *img = XGetImage(dpy, root, x, y, (unsigned)w, (unsigned)h,
                            AllPlanes, ZPixmap);
    cairo_surface_t *surf;
    unsigned char *out;
    int i, px;
    if (!img) die("XGetImage failed");
    out = malloc((size_t)w * h * 4);
    if (!out) die("out of memory");
    px = 0;
    for (i = 0; i < w * h; i++) {
        const unsigned char *src = (unsigned char *)img->data + i * 4;
        out[px++] = src[0];
        out[px++] = src[1];
        out[px++] = src[2];
        out[px++] = 0xff;
    }
    XDestroyImage(img);
    surf = cairo_image_surface_create_for_data(out, CAIRO_FORMAT_ARGB32,
                                               w, h, w * 4);
    cairo_surface_set_user_data(surf, (cairo_user_data_key_t *)"buf",
                                out, free);
    return surf;
}

/* Drag a rectangle on a dimmed overlay. Returns 0 on success. */
static int select_region(int *ox, int *oy, int *ow, int *oh)
{
    int sw = DisplayWidth(dpy, scr), sh = DisplayHeight(dpy, scr);
    XSetWindowAttributes attr;
    unsigned vmask;
    XVisualInfo tpl, *vi;
    int nvi = 0;
    Visual *vis;
    int depth;
    Colormap cmap = None;
    Window w;
    GC gc;
    Pixmap pix;
    int sx = -1, sy = -1, cx = 0, cy = 0;
    int armed = 0, done = 0;

    memset(&attr, 0, sizeof attr);
    attr.override_redirect = True;
    attr.background_pixel = 0;
    attr.event_mask = ExposureMask | KeyPressMask |
                      ButtonPressMask | ButtonReleaseMask |
                      PointerMotionMask;
    vmask = CWOverrideRedirect | CWBackPixel | CWEventMask;
    vis = DefaultVisual(dpy, scr);
    depth = DefaultDepth(dpy, scr);
    memset(&tpl, 0, sizeof tpl);
    tpl.screen = scr;
    tpl.depth = 32;
    tpl.class = TrueColor;
    vi = XGetVisualInfo(dpy, VisualScreenMask | VisualDepthMask |
                        VisualClassMask, &tpl, &nvi);
    if (vi && nvi > 0) {
        vis = vi[0].visual;
        depth = 32;
        cmap = XCreateColormap(dpy, root, vis, AllocNone);
        attr.colormap = cmap;
        vmask |= CWColormap;
        XFree(vi);
    }
    w = XCreateWindow(dpy, root, 0, 0, (unsigned)sw, (unsigned)sh, 0, depth,
                      InputOutput, vis, vmask, &attr);
    XGrabPointer(dpy, w, False, ButtonPressMask | ButtonReleaseMask |
                 PointerMotionMask, GrabModeAsync, GrabModeAsync,
                 None, None, CurrentTime);
    XGrabKeyboard(dpy, w, True, GrabModeAsync, GrabModeAsync, CurrentTime);
    XMapRaised(dpy, w);
    XFlush(dpy);

    gc = XCreateGC(dpy, w, 0, NULL);
    pix = XCreatePixmap(dpy, w, (unsigned)sw, (unsigned)sh, (unsigned)depth);

    while (!done) {
        XEvent ev;
        XNextEvent(dpy, &ev);
        switch (ev.type) {
        case Expose:
            /* dim + current band */
            XSetForeground(dpy, gc, 0x00000000);
            XFillRectangle(dpy, pix, gc, 0, 0, (unsigned)sw, (unsigned)sh);
            if (armed) {
                XGCValues gv;
                gv.foreground = 0x80e879a0;   /* translucent house pink */
                XChangeGC(dpy, gc, GCForeground, &gv);
                XFillRectangle(dpy, pix, gc,
                               sx < cx ? sx : cx, sy < cy ? sy : cy,
                               (unsigned)abs(cx - sx), (unsigned)abs(cy - sy));
                gv.foreground = 0xffe879a0;
                XChangeGC(dpy, gc, GCForeground, &gv);
                XDrawRectangle(dpy, pix, gc,
                               sx < cx ? sx : cx, sy < cy ? sy : cy,
                               (unsigned)abs(cx - sx), (unsigned)abs(cy - sy));
            }
            XCopyArea(dpy, pix, w, gc, 0, 0, (unsigned)sw, (unsigned)sh, 0, 0);
            XFlush(dpy);
            break;
        case ButtonPress:
            if (ev.xbutton.button == Button1) {
                sx = ev.xbutton.x_root;
                sy = ev.xbutton.y_root;
                cx = sx; cy = sy;
                armed = 1;
            } else if (ev.xbutton.button == Button3) {
                armed = 0; done = 1;   /* right click: cancel */
            }
            break;
        case MotionNotify:
            if (armed) {
                cx = ev.xmotion.x_root;
                cy = ev.xmotion.y_root;
                XExposeEvent fake;
                fake.type = Expose;
                fake.window = w;
                fake.count = 0;
                XSendEvent(dpy, w, False, ExposureMask, (XEvent *)&fake);
            }
            break;
        case ButtonRelease:
            if (ev.xbutton.button == Button1 && armed) done = 1;
            break;
        case KeyPress:
            if (XLookupKeysym(&ev.xkey, 0) == XK_Escape) {
                armed = 0; done = 1;
            }
            break;
        }
    }

    XFreeGC(dpy, gc);
    XFreePixmap(dpy, pix);
    XDestroyWindow(dpy, w);
    if (cmap != None) XFreeColormap(dpy, cmap);
    XUngrabKeyboard(dpy, CurrentTime);
    XUngrabPointer(dpy, CurrentTime);
    XSync(dpy, False);

    if (!armed || sx < 0) return -1;
    *ox = sx < cx ? sx : cx;
    *oy = sy < cy ? sy : cy;
    *ow = abs(cx - sx);
    *oh = abs(cy - sy);
    if (*ow < 2 || *oh < 2) return -1;   /* a click is not a selection */
    return 0;
}

int main(int argc, char **argv)
{
    int region = 0;
    const char *out = NULL;
    int x = 0, y = 0, w, h;
    cairo_surface_t *surf;
    char path[1024];
    cairo_status_t st;

    for (int i = 1; i < argc; i++) {
        if (!strcmp(argv[i], "-s")) region = 1;
        else if (argv[i][0] == '-') {
            fprintf(stderr, "usage: jana-shot [-s] [file.png]\n");
            return 2;
        } else out = argv[i];
    }

    dpy = XOpenDisplay(NULL);
    if (!dpy) die("cannot open display");
    scr = DefaultScreen(dpy);
    root = DefaultRootWindow(dpy);

    if (region) {
        if (select_region(&x, &y, &w, &h) != 0) {
            XCloseDisplay(dpy);
            return 0;   /* cancelled: not an error */
        }
    } else {
        w = DisplayWidth(dpy, scr);
        h = DisplayHeight(dpy, scr);
    }

    surf = grab_region(x, y, w, h);
    if (!out) {
        time_t now = time(NULL);
        struct tm tm;
        const char *home = getenv("HOME");
        char dir[896];
        localtime_r(&now, &tm);
        snprintf(dir, sizeof dir, "%s/Pictures/shots", home ? home : ".");
        snprintf(path, sizeof path, "%s/jana-%04d%02d%02d-%02d%02d%02d.png",
                 dir, tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday,
                 tm.tm_hour, tm.tm_min, tm.tm_sec);
        out = path;
        {
            char cmd[1100];
            snprintf(cmd, sizeof cmd, "mkdir -p '%s'", dir);
            if (system(cmd) != 0) { /* mkdir failure surfaces at write */ }
        }
    }
    st = cairo_surface_write_to_png(surf, out);
    cairo_surface_destroy(surf);
    XCloseDisplay(dpy);
    if (st != CAIRO_STATUS_SUCCESS) {
        fprintf(stderr, "jana-shot: %s\n", cairo_status_to_string(st));
        return 1;
    }
    printf("%s\n", out);
    return 0;
}
