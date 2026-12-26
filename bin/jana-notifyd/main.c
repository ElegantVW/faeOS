/* jana-notifyd — the house notification daemon.
 *
 * Owns org.freedesktop.Notifications on the session bus and paints popups
 * in the starship chrome, stacked top-right. Replaces dunst: Grove's
 * desktop is Jana, and notifications should speak the house's own visual
 * language instead of a foreign one.
 *
 * Spec coverage: Notify, CloseNotification, GetCapabilities,
 * GetServerInformation, NotificationClosed, ActionInvoked. Actions are
 * honored for a "default" key (clicking the popup invokes it); button
 * rendering can come later if a caller ever needs it.
 *
 * Urgency 2 (critical) and timeout=0 stick until clicked; everything else
 * expires after NOTIF_DEFAULT_MS. */
#include "chrome.h"
#include "chrome_geom.h"
#include "theme.h"

#include <errno.h>
#include <poll.h>
#include <signal.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/time.h>
#include <time.h>
#include <unistd.h>

#include <X11/Xlib.h>
#include <X11/Xatom.h>
#include <X11/Xutil.h>
#include <cairo/cairo-xlib.h>
#include <pango/pangocairo.h>
#include <systemd/sd-bus.h>

#define NOTIF_BODY_COLS   38     /* body width in character cells */
#define NOTIF_GAP         8
#define NOTIF_MARGIN      12
#define NOTIF_MAX_OPEN    6
#define NOTIF_MAX_LINES   10
#define NOTIF_DEFAULT_MS  6000
#define NOTIF_PATH        "/org/freedesktop/Notifications"
#define NOTIF_IFACE       "org.freedesktop.Notifications"

typedef struct notif {
    uint32_t id;
    char     app[96];
    char     summary[256];
    char     body[2048];
    long     deadline;            /* ms since boot; 0 = sticky */
    Window   w;
    Pixmap   pix;
    cairo_surface_t *surf;
    GC       gc;
    Visual  *vis;
    int      depth;
    Colormap cmap;
    int      pw, ph;
    char     *action_default;     /* "default" action key, or NULL */
    struct notif *next;
} notif_t;

static Display *dpy;
static int scr;
static Window root;
static notif_t *notifs;
static uint32_t next_id = 1;
static sd_bus *bus;
static volatile sig_atomic_t g_run = 1;
static const char *g_log_path;

static int n_open_count(void)
{
    int k = 0;
    for (notif_t *n = notifs; n; n = n->next) k++;
    return k;
}

static long now_ms(void)
{
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return ts.tv_sec * 1000L + ts.tv_nsec / 1000000L;
}

static void nlog(const char *fmt, ...)
{
    FILE *f;
    va_list ap;
    time_t now = time(NULL);
    struct tm tm;
    if (!g_log_path) return;
    f = fopen(g_log_path, "a");
    if (!f) return;
    localtime_r(&now, &tm);
    fprintf(f, "%02d:%02d:%02d pid=%d ", tm.tm_hour, tm.tm_min, tm.tm_sec,
            (int)getpid());
    va_start(ap, fmt);
    vfprintf(f, fmt, ap);
    va_end(ap);
    fputc('\n', f);
    fclose(f);
}

static void on_signal(int sig)
{
    (void)sig;
    g_run = 0;
}

/* ── popup geometry ──────────────────────────────────────────────────────── */

static int measure(notif_t *n, int *sum_h, int *body_h, int *cell_w, int *cell_h)
{
    cairo_surface_t *img = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, 1, 1);
    cairo_t *cr = cairo_create(img);
    PangoContext *ctx = pango_font_map_create_context(
        pango_cairo_font_map_get_default());
    PangoLayout *lay = pango_layout_new(ctx);
    PangoFontDescription *f;
    chrome_body_t body;
    int pad;

    f = pango_font_description_from_string(THEME_FONT ":size=13");
    pango_layout_set_font_description(lay, f);
    pango_layout_set_text(lay, "M", -1);
    chrome_cell_size(lay, cell_w, cell_h);
    pango_font_description_free(f);

    body.x = 2 * *cell_w;
    body.y = *cell_h;
    body.width = NOTIF_BODY_COLS * *cell_w;
    pad = *cell_h / 3 + 2;

    f = pango_font_description_from_string(THEME_FONT ":size=13");
    pango_layout_set_font_description(lay, f);
    pango_layout_set_text(lay, n->summary[0] ? n->summary : " ", -1);
    pango_layout_get_pixel_size(lay, NULL, sum_h);
    pango_font_description_free(f);

    f = pango_font_description_from_string(THEME_FONT ":size=11");
    pango_layout_set_font_description(lay, f);
    pango_layout_set_width(lay, body.width * PANGO_SCALE);
    pango_layout_set_wrap(lay, PANGO_WRAP_WORD_CHAR);
    pango_layout_set_ellipsize(lay, PANGO_ELLIPSIZE_END);
    {
        /* Cap the body at NOTIF_MAX_LINES: measure one line, bound the box. */
        int lh = 0;
        pango_layout_set_text(lay, "M", -1);
        pango_layout_get_pixel_size(lay, NULL, &lh);
        if (lh < 1) lh = 1;
        pango_layout_set_height(lay, lh * NOTIF_MAX_LINES * PANGO_SCALE);
        pango_layout_set_text(lay, n->body[0] ? n->body : " ", -1);
        pango_layout_get_pixel_size(lay, NULL, body_h);
        if (*body_h < lh) *body_h = lh;
    }
    pango_font_description_free(f);

    n->pw = (*cell_w * (NOTIF_BODY_COLS + 4));
    n->ph = body.y + *sum_h + pad + *body_h + pad + *cell_h;

    g_object_unref(lay);
    g_object_unref(ctx);
    cairo_destroy(cr);
    cairo_surface_destroy(img);
    return 0;
}

static void notif_paint(notif_t *n)
{
    cairo_t *cr;
    PangoContext *ctx;
    PangoLayout *lay;
    PangoFontDescription *f;
    chrome_body_t body;
    int pad, y;

    if (!n->surf) return;
    cr = cairo_create(n->surf);
    cairo_set_operator(cr, CAIRO_OPERATOR_SOURCE);
    cairo_set_source_rgba(cr, 0, 0, 0, 0);
    cairo_paint(cr);
    cairo_set_operator(cr, CAIRO_OPERATOR_OVER);

    ctx = pango_font_map_create_context(pango_cairo_font_map_get_default());
    lay = pango_layout_new(ctx);
    f = pango_font_description_from_string(THEME_FONT ":size=13");
    pango_layout_set_font_description(lay, f);
    pango_font_description_free(f);

    body = chrome_paint_frame(cr, lay, n->app, n->pw, n->ph, 1.0);
    pad = body.cell_h / 3 + 2;
    y = body.y + pad;

    if (n->summary[0]) {
        f = pango_font_description_from_string(THEME_FONT ":size=13");
        pango_layout_set_font_description(lay, f);
        pango_layout_set_text(lay, n->summary, -1);
        cairo_set_source_rgb(cr, 0xe8 / 255.0, 0x79 / 255.0, 0xa0 / 255.0);
        cairo_move_to(cr, body.x, y);
        pango_cairo_show_layout(cr, lay);
        {
            int sh;
            pango_layout_get_pixel_size(lay, NULL, &sh);
            y += sh + pad;
        }
        pango_font_description_free(f);
    }
    if (n->body[0]) {
        f = pango_font_description_from_string(THEME_FONT ":size=11");
        pango_layout_set_font_description(lay, f);
        pango_layout_set_width(lay, body.width * PANGO_SCALE);
        pango_layout_set_wrap(lay, PANGO_WRAP_WORD_CHAR);
        pango_layout_set_ellipsize(lay, PANGO_ELLIPSIZE_END);
        {
            int lh = 0;
            pango_layout_set_text(lay, "M", -1);
            pango_layout_get_pixel_size(lay, NULL, &lh);
            if (lh < 1) lh = 1;
            pango_layout_set_height(lay, lh * NOTIF_MAX_LINES * PANGO_SCALE);
        }
        pango_layout_set_text(lay, n->body, -1);
        cairo_set_source_rgb(cr, 0xd0 / 255.0, 0xd0 / 255.0, 0xd0 / 255.0);
        cairo_move_to(cr, body.x, y);
        pango_cairo_show_layout(cr, lay);
        pango_font_description_free(f);
    }

    g_object_unref(lay);
    g_object_unref(ctx);
    cairo_destroy(cr);
    cairo_surface_flush(n->surf);
    if (n->gc == None) n->gc = XCreateGC(dpy, n->w, 0, NULL);
    XCopyArea(dpy, n->pix, n->w, n->gc, 0, 0, n->pw, n->ph, 0, 0);
    XFlush(dpy);
}

/* Top-right stack, oldest first. */
static void relayout(void)
{
    int y = NOTIF_MARGIN;
    int sw = DisplayWidth(dpy, scr);
    for (notif_t *n = notifs; n; n = n->next) {
        int x = sw - n->pw - NOTIF_MARGIN;
        if (x < 0) x = 0;
        if (n->w != None) XMoveWindow(dpy, n->w, x, y);
        y += n->ph + NOTIF_GAP;
    }
    XFlush(dpy);
}

static void notif_destroy(notif_t *n)
{
    if (!n) return;
    if (n->surf) cairo_surface_destroy(n->surf);
    if (n->pix != None) XFreePixmap(dpy, n->pix);
    if (n->gc != None) XFreeGC(dpy, n->gc);
    if (n->w != None) XDestroyWindow(dpy, n->w);
    free(n->action_default);
    free(n);
}

static void emit_closed(uint32_t id, uint32_t reason)
{
    sd_bus_emit_signal(bus, NOTIF_PATH, NOTIF_IFACE,
                       "NotificationClosed", "uu", id, reason);
}

/* reason: 1 expired, 2 dismissed by user, 3 closed by call, 4 superseded */
static void notif_close(notif_t *n, uint32_t reason)
{
    notif_t **pp;
    uint32_t id;
    if (!n) return;
    id = n->id;
    for (pp = &notifs; *pp; pp = &(*pp)->next)
        if (*pp == n) break;
    if (*pp) *pp = n->next;
    relayout();
    notif_destroy(n);
    emit_closed(id, reason);
}

static notif_t *notif_create(const char *app, const char *summary,
                             const char *body, long timeout_ms,
                             const char *default_action)
{
    notif_t *n = calloc(1, sizeof *n);
    XSetWindowAttributes attr;
    unsigned vmask;
    XVisualInfo tpl, *vi;
    int nvi = 0, cw, ch, sum_h = 0, body_h = 0;
    Visual *vis;
    int depth;
    int sw = DisplayWidth(dpy, scr), sh = DisplayHeight(dpy, scr);

    if (!n) return NULL;
    snprintf(n->app, sizeof n->app, "%s", app && *app ? app : "notice");
    snprintf(n->summary, sizeof n->summary, "%s", summary ? summary : "");
    snprintf(n->body, sizeof n->body, "%s", body ? body : "");
    n->deadline = timeout_ms > 0 ? now_ms() + timeout_ms : 0;
    n->action_default = default_action ? strdup(default_action) : NULL;
    n->id = next_id++;

    measure(n, &sum_h, &body_h, &cw, &ch);
    if (n->ph > sh - 2 * NOTIF_MARGIN) n->ph = sh - 2 * NOTIF_MARGIN;
    if (n->pw > sw - 2 * NOTIF_MARGIN) n->pw = sw - 2 * NOTIF_MARGIN;

    memset(&attr, 0, sizeof attr);
    attr.override_redirect = True;
    attr.background_pixel = 0;
    attr.border_pixel = 0;
    attr.event_mask = ExposureMask | ButtonPressMask;
    vmask = CWOverrideRedirect | CWBackPixel | CWBorderPixel | CWEventMask;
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
        n->vis = vis;
        n->depth = 32;
        n->cmap = XCreateColormap(dpy, root, vis, AllocNone);
        attr.colormap = n->cmap;
        vmask |= CWColormap;
        XFree(vi);
    } else {
        if (vi) XFree(vi);
        n->vis = vis;
        n->depth = depth;
    }
    {
        int x = sw - n->pw - NOTIF_MARGIN, y = NOTIF_MARGIN;
        if (x < 0) x = 0;
        n->w = XCreateWindow(dpy, root, x, y, n->pw, n->ph, 0, depth,
                             InputOutput, vis, vmask, &attr);
    }
    XStoreName(dpy, n->w, "jana-notifyd");
    n->pix = XCreatePixmap(dpy, n->w, n->pw, n->ph, (unsigned)n->depth);
    n->surf = cairo_xlib_surface_create(dpy, n->pix, n->vis, n->pw, n->ph);
    /* prepend: newest on top of the stack, painted first */
    n->next = notifs;
    notifs = n;
    relayout();
    notif_paint(n);
    XMapRaised(dpy, n->w);
    XFlush(dpy);
    return n;
}

/* ── D-Bus plumbing ──────────────────────────────────────────────────────── */

static int method_notify(sd_bus_message *m, void *userdata,
                         sd_bus_error *ret_error)
{
    const char *app_name = "", *app_icon = "", *summary = "", *body = "";
    uint32_t replaces_id = 0;
    int32_t timeout = -1;
    uint8_t urgency = 1;
    const char *default_action = NULL;
    notif_t *n;
    int r;

    (void)userdata;
    (void)ret_error;
    r = sd_bus_message_read(m, "susss", &app_name, &replaces_id, &app_icon,
                            &summary, &body);
    if (r < 0) return r;
    r = sd_bus_message_enter_container(m, SD_BUS_TYPE_ARRAY, "s");
    if (r < 0) return r;
    {
        const char *a = NULL;
        int have_key = 0;
        while ((r = sd_bus_message_read(m, "s", &a)) > 0) {
            if (!have_key) {
                if (!strcmp(a, "default")) default_action = a;
                have_key = 1;
            } else {
                have_key = 0;
            }
        }
        if (r < 0) return r;
    }
    r = sd_bus_message_exit_container(m);
    if (r < 0) return r;
    r = sd_bus_message_enter_container(m, SD_BUS_TYPE_ARRAY, "{sv}");
    if (r < 0) return r;
    for (;;) {
        const char *key;
        r = sd_bus_message_enter_container(m, SD_BUS_TYPE_DICT_ENTRY, "sv");
        if (r <= 0) break;
        r = sd_bus_message_read(m, "s", &key);
        if (r < 0) return r;
        if (!strcmp(key, "urgency")) {
            r = sd_bus_message_read(m, "v", "y", &urgency);
            if (r < 0) return r;
        } else {
            r = sd_bus_message_skip(m, "v");
            if (r < 0) return r;
        }
        r = sd_bus_message_exit_container(m);
        if (r < 0) return r;
    }
    if (r < 0) return r;
    r = sd_bus_message_exit_container(m);
    if (r < 0) return r;
    r = sd_bus_message_read(m, "i", &timeout);
    if (r < 0) return r;

    if (replaces_id > 0) {
        for (notif_t *o = notifs; o; o = o->next) {
            if (o->id == replaces_id) {
                notif_close(o, 4);
                break;
            }
        }
    }

    long ms = timeout == 0 ? 0 : timeout > 0 ? timeout : NOTIF_DEFAULT_MS;
    if (urgency >= 2) ms = 0;   /* critical sticks until acknowledged */

    while (n_open_count() >= NOTIF_MAX_OPEN) {
        notif_t *oldest = notifs;
        if (!oldest) break;
        while (oldest->next) oldest = oldest->next;
        notif_close(oldest, 4);
    }
    n = notif_create(app_name, summary, body, ms, default_action);
    if (!n) return -ENOMEM;
    nlog("notify id=%u app=%s urgency=%u timeout=%ld%s", n->id, app_name,
         urgency, ms, urgency >= 2 ? " (critical)" : "");
    return sd_bus_reply_method_return(m, "u", n->id);
}

static int method_close(sd_bus_message *m, void *userdata,
                        sd_bus_error *ret_error)
{
    uint32_t id = 0;
    (void)userdata;
    (void)ret_error;
    if (sd_bus_message_read(m, "u", &id) < 0) return -EINVAL;
    for (notif_t *n = notifs; n; n = n->next) {
        if (n->id == id) {
            notif_close(n, 3);
            break;
        }
    }
    return sd_bus_reply_method_return(m, "");
}

static int method_caps(sd_bus_message *m, void *userdata,
                       sd_bus_error *ret_error)
{
    sd_bus_message *reply = NULL;
    int r;
    (void)userdata;
    (void)ret_error;
    r = sd_bus_message_new_method_return(m, &reply);
    if (r < 0) return r;
    r = sd_bus_message_open_container(reply, SD_BUS_TYPE_ARRAY, "s");
    if (r >= 0) {
        const char *caps[] = { "body", "actions", "urgency" };
        for (size_t i = 0; i < sizeof caps / sizeof caps[0]; i++)
            r = sd_bus_message_append(reply, "s", caps[i]);
        r = sd_bus_message_close_container(reply);
    }
    if (r >= 0) r = sd_bus_send(NULL, reply, NULL);
    sd_bus_message_unref(reply);
    return r;
}

static int method_info(sd_bus_message *m, void *userdata,
                       sd_bus_error *ret_error)
{
    (void)userdata;
    (void)ret_error;
    return sd_bus_reply_method_return(m, "ssss",
                                      "jana-notifyd", "Grove", "1.0", "1.2");
}

static const sd_bus_vtable notify_vtable[] = {
    SD_BUS_VTABLE_START(0),
    SD_BUS_METHOD("Notify", "susssasa{sv}i", "u", method_notify, 0),
    SD_BUS_METHOD("CloseNotification", "u", "", method_close, 0),
    SD_BUS_METHOD("GetCapabilities", "", "as", method_caps, 0),
    SD_BUS_METHOD("GetServerInformation", "", "ssss", method_info, 0),
    SD_BUS_SIGNAL("NotificationClosed", "uu", 0),
    SD_BUS_SIGNAL("ActionInvoked", "us", 0),
    SD_BUS_VTABLE_END
};

/* ── X events ────────────────────────────────────────────────────────────── */

static void handle_button(notif_t *n)
{
    if (n->action_default) {
        sd_bus_emit_signal(bus, NOTIF_PATH, NOTIF_IFACE, "ActionInvoked",
                           "us", n->id, n->action_default);
        nlog("action id=%u key=default", n->id);
    }
    notif_close(n, 2);
}

static void handle_x(void)
{
    while (XPending(dpy)) {
        XEvent ev;
        XNextEvent(dpy, &ev);
        if (ev.type == Expose) {
            for (notif_t *n = notifs; n; n = n->next)
                if (n->w == ev.xexpose.window) notif_paint(n);
        } else if (ev.type == ButtonPress) {
            for (notif_t *n = notifs; n; n = n->next)
                if (n->w == ev.xbutton.window) { handle_button(n); break; }
        }
    }
}

int main(int argc, char **argv)
{
    (void)argc;
    (void)argv;
    struct sigaction sa;
    int r, xfd, busfd;

    g_log_path = getenv("JANA_NOTIFYD_LOG");
    if (!g_log_path || !*g_log_path) {
        static char path[1024];
        const char *rt = getenv("XDG_RUNTIME_DIR");
        snprintf(path, sizeof path, "%s/jana-notifyd.log",
                 rt && *rt ? rt : "/tmp");
        g_log_path = path;
    }

    dpy = XOpenDisplay(NULL);
    if (!dpy) {
        fprintf(stderr, "jana-notifyd: cannot open display\n");
        return 1;
    }
    scr = DefaultScreen(dpy);
    root = DefaultRootWindow(dpy);

    r = sd_bus_open_user(&bus);
    if (r < 0) {
        fprintf(stderr, "jana-notifyd: cannot open session bus: %s\n",
                strerror(-r));
        return 1;
    }
    r = sd_bus_add_object_vtable(bus, NULL, NOTIF_PATH, NOTIF_IFACE,
                                 notify_vtable, NULL);
    if (r < 0) {
        fprintf(stderr, "jana-notifyd: vtable: %s\n", strerror(-r));
        return 1;
    }
    r = sd_bus_request_name(bus, "org.freedesktop.Notifications",
                            SD_BUS_NAME_REPLACE_EXISTING |
                            SD_BUS_NAME_ALLOW_REPLACEMENT);
    if (r < 0) {
        fprintf(stderr, "jana-notifyd: cannot own the notification name: %s\n",
                strerror(-r));
        return 1;
    }
    nlog("up: owning org.freedesktop.Notifications");

    memset(&sa, 0, sizeof sa);
    sa.sa_handler = on_signal;
    sigaction(SIGINT, &sa, NULL);
    sigaction(SIGTERM, &sa, NULL);

    xfd = ConnectionNumber(dpy);
    busfd = sd_bus_get_fd(bus);

    while (g_run) {
        struct pollfd fds[2];
        long now = now_ms(), timeout = -1;
        int pr;

        /* reap expired */
        {
            long best = 0;
            for (notif_t *n = notifs; n; n = n->next)
                if (n->deadline && (!best || n->deadline < best))
                    best = n->deadline;
            while (best && now >= best) {
                notif_t *victim = NULL;
                for (notif_t *n = notifs; n; n = n->next)
                    if (n->deadline && n->deadline <= now) {
                        victim = n;
                        break;
                    }
                if (!victim) break;
                notif_close(victim, 1);
            }
            for (notif_t *n = notifs; n; n = n->next)
                if (n->deadline && (!best || n->deadline < best))
                    best = n->deadline;
            if (best) {
                timeout = best - now_ms();
                if (timeout < 0) timeout = 0;
                else if (timeout > 60000) timeout = 60000;
            } else {
                timeout = -1;   /* no pending expirations: block until an event */
            }
        }

        fds[0].fd = xfd;
        fds[0].events = POLLIN;
        fds[1].fd = busfd;
        fds[1].events = POLLIN;
        pr = poll(fds, 2, (int)timeout);
        if (pr < 0) {
            if (errno == EINTR) continue;
            break;
        }
        if (fds[0].revents & POLLIN) handle_x();
        if (fds[1].revents & POLLIN) {
            while ((r = sd_bus_process(bus, NULL)) > 0) {}
            if (r < 0) break;
        }
        sd_bus_flush(bus);
    }

    nlog("down");
    while (notifs) notif_close(notifs, 3);
    sd_bus_release_name(bus, "org.freedesktop.Notifications");
    sd_bus_flush_close_unref(bus);
    XCloseDisplay(dpy);
    return 0;
}
