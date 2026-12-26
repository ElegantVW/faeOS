/* client.c — managed windows, focus stack, workspaces, geometry.
 *
 * Every client lives reparented inside a titlebar frame (frame.c). Borders,
 * raises, maps and paints all address the frame; the client area geometry
 * in c->x/y/w/h is the source of truth and the frame derives from it.
 */
#include "client.h"
#include "tile.h"
#include "frame.h"
#include "dock.h"
#include "theme.h"
#include "wm.h"
#include "takeover.h"
#include "mon.h"

#include <stdlib.h>
#include <string.h>
#include <time.h>

#include <X11/Xlib.h>
#include <X11/Xatom.h>
#include <X11/Xutil.h>

static unsigned long get_pixel(Display *dpy, int scr, const char *hex)
{
    XColor c;
    Colormap cm = DefaultColormap(dpy, scr);
    if (!XParseColor(dpy, cm, hex, &c)) return BlackPixel(dpy, scr);
    if (!XAllocColor(dpy, cm, &c)) return BlackPixel(dpy, scr);
    return c.pixel;
}

void client_colors(wm_t *wm, const char *focus, const char *unfocus)
{
    wm->col_focus = get_pixel(wm->dpy, wm->scr, focus);
    wm->col_unfocus = get_pixel(wm->dpy, wm->scr, unfocus);
}

static void stack_add(wm_t *wm, Window xid)
{
    for (int i = 0; i < wm->nstack; i++)
        if (wm->stack[i] == xid) return;
    if (wm->nstack < WM_STACK_MAX) wm->stack[wm->nstack++] = xid;
}

static void stack_del(wm_t *wm, Window xid)
{
    for (int i = 0; i < wm->nstack; i++)
        if (wm->stack[i] == xid) {
            memmove(&wm->stack[i], &wm->stack[i + 1],
                    (size_t)(wm->nstack - i - 1) * sizeof(Window));
            wm->nstack--;
            return;
        }
}

/* Raise the frame, keeping above-layer windows on top. */
static void stack_raise(wm_t *wm, client_t *c)
{
    stack_del(wm, c->xid);
    int at = wm->nstack;
    for (int i = 0; i < wm->nstack; i++) {
        client_t *o = client_find(wm, wm->stack[i]);
        if (o && o->above) { at = i; break; }
    }
    if (wm->nstack < WM_STACK_MAX) {
        memmove(&wm->stack[at + 1], &wm->stack[at],
                (size_t)(wm->nstack - at) * sizeof(Window));
        wm->stack[at] = c->xid;
        wm->nstack++;
    }
    if (c->frame) XRaiseWindow(wm->dpy, c->frame);
    else XRaiseWindow(wm->dpy, c->xid);
    for (int i = 0; i < wm->nstack; i++) {
        client_t *o = client_find(wm, wm->stack[i]);
        if (o && o->above && o != c && o->frame)
            XRaiseWindow(wm->dpy, o->frame);
    }
}

static void ewmh_sync(wm_t *wm)
{
    ewmh_update_clients(wm->dpy, wm->root, &wm->atoms, wm->stack, wm->nstack);
    ewmh_update_active(wm->dpy, wm->root, &wm->atoms,
                       wm->focus ? wm->focus->xid : None);
}

static int win_type_is(Display *dpy, atoms_t *a, Window w, Atom t)
{
    Atom actual_type;
    int actual_format;
    unsigned long nitems, bytes_after;
    unsigned char *data = NULL;
    if (XGetWindowProperty(dpy, w, a->wm_window_type, 0, 8, False, XA_ATOM,
                           &actual_type, &actual_format, &nitems,
                           &bytes_after, &data) != Success)
        return 0;
    int hit = 0;
    if (data && actual_format == 32)
        for (unsigned long i = 0; i < nitems; i++)
            if (((Atom *)data)[i] == t) hit = 1;
    if (data) XFree(data);
    return hit;
}

static void front(wm_t *wm, client_t *c)
{
    client_t **pp = &wm->clients;
    while (*pp && *pp != c) pp = &(*pp)->next;
    if (*pp) {
        *pp = c->next;
        c->next = wm->clients;
        wm->clients = c;
    }
}

static void constrain_mon(wm_t *wm, int m, int *x, int *y, int w, int h)
{
    int g = wm->gap;
    int mx, my, mw, mh, work_h;
    mon_rect(wm, m, &mx, &my, &mw, &mh);
    work_h = mh;
    if (m == mon_primary(wm))
        work_h = mh - dock_reserve(wm);
    if (*x < mx + g) *x = mx + g;
    if (*y < my + g) *y = my + g;
    if (*x + w > mx + mw - g) *x = mx + mw - g - w;
    if (*y + h > my + work_h - g) *y = my + work_h - g - h;
    if (*x < mx + g) *x = mx + g;
    if (*y < my + g) *y = my + g;
}

static void constrain(wm_t *wm, int *x, int *y, int w, int h)
{
    constrain_mon(wm, mon_at(wm, *x + w / 2, *y + h / 2), x, y, w, h);
}

/* Honor WM_SIZE_HINTS when WE choose a client's size: clamp to the
 * declared minimum, then round to its resize increments (terminal grids
 * count cells, not pixels — this is why kitty resize felt fuzzy). */
void client_fit_hints(wm_t *wm, client_t *c, int *w, int *h)
{
    XSizeHints hints;
    long supplied = 0;
    int min_w = 1, min_h = 1, base_w = 0, base_h = 0;
    if (!c || !w || !h) return;
    memset(&hints, 0, sizeof hints);
    if (!XGetWMNormalHints(wm->dpy, c->xid, &hints, &supplied)) return;
    if (hints.flags & PMinSize) {
        if (hints.min_width > 0) min_w = hints.min_width;
        if (hints.min_height > 0) min_h = hints.min_height;
    }
    if (hints.flags & PBaseSize) {
        if (hints.base_width > 0) base_w = hints.base_width;
        if (hints.base_height > 0) base_h = hints.base_height;
    }
    if (base_w < min_w) base_w = min_w;
    if (base_h < min_h) base_h = min_h;
    if (*w < min_w) *w = min_w;
    if (*h < min_h) *h = min_h;
    if (hints.flags & PResizeInc) {
        int iw = hints.width_inc > 0 ? hints.width_inc : 1;
        int ih = hints.height_inc > 0 ? hints.height_inc : 1;
        *w = base_w + ((*w - base_w) / iw) * iw;
        *h = base_h + ((*h - base_h) / ih) * ih;
    }
    if (*w < min_w) *w = min_w;
    if (*h < min_h) *h = min_h;
}

static void paint_borders(wm_t *wm)
{
    for (client_t *o = wm->clients; o; o = o->next) {
        Window w = o->frame ? o->frame : o->xid;
        if (o->fullscreen) {
            XSetWindowBorderWidth(wm->dpy, w, 0);
            continue;
        }
        XSetWindowBorderWidth(wm->dpy, w, (unsigned)wm->border_w);
        XSetWindowBorder(wm->dpy, w,
                         o == wm->focus ? wm->col_focus : wm->col_unfocus);
        if (o->frame) frame_paint(wm, o);
    }
}

/* Honor _NET_WM_STATE the client mapped with (kiosk browsers demand
 * fullscreen from the first frame; session restore demands maximized). */
static void apply_initial_state(wm_t *wm, client_t *c)
{
    Atom actual_type;
    int actual_format;
    unsigned long nitems, bytes_after;
    unsigned char *data = NULL;
    if (XGetWindowProperty(wm->dpy, c->xid, wm->atoms.wm_state, 0, 16, False,
                           XA_ATOM, &actual_type, &actual_format, &nitems,
                           &bytes_after, &data) != Success)
        return;
    int full = 0, maxv = 0, maxh = 0;
    if (data && actual_format == 32)
        for (unsigned long i = 0; i < nitems; i++) {
            Atom s = ((Atom *)data)[i];
            if (s == wm->atoms.wm_state_fullscreen) full = 1;
            else if (s == wm->atoms.wm_state_maxv) maxv = 1;
            else if (s == wm->atoms.wm_state_maxh) maxh = 1;
        }
    if (data) XFree(data);
    if (full) {
        int mx, my, mw, mh;
        c->sx = c->x; c->sy = c->y; c->sw = c->w; c->sh = c->h;
        c->fullscreen = 1;
        mon_rect(wm, mon_of(wm, c), &mx, &my, &mw, &mh);
        c->x = mx; c->y = my; c->w = mw; c->h = mh;
        wmlog("initial fullscreen %s", c->title);
    } else if (maxv && maxh) {
        int x, y, w, h;
        c->sx = c->x; c->sy = c->y; c->sw = c->w; c->sh = c->h;
        c->maximized = 1;
        mon_work(wm, mon_of(wm, c), &x, &y, &w, &h);
        c->x = x; c->y = y; c->w = w; c->h = h;
        wmlog("initial maximized %s", c->title);
    }
}

void client_manage(wm_t *wm, Window xid)
{
    if (client_find(wm, xid)) return;
    XWindowAttributes at;
    if (!XGetWindowAttributes(wm->dpy, xid, &at)) return;
    if (at.override_redirect) return;

    client_t *c = calloc(1, sizeof *c);
    if (!c) return;
    c->xid = xid;
    c->title = ewmh_title(wm->dpy, &wm->atoms, xid);
    c->x = at.x; c->y = at.y;
    c->w = at.width; c->h = at.height;
    c->desk = wm->cur_desk;
    c->mon = wm->focus ? mon_of(wm, wm->focus) : mon_at(wm, at.x, at.y);
    if (wm->nmon > 0 && (c->mon < 0 || c->mon >= wm->nmon))
        c->mon = mon_primary(wm);
    c->above = win_type_is(wm->dpy, &wm->atoms, xid, wm->atoms.wm_window_type_dock) ||
               win_type_is(wm->dpy, &wm->atoms, xid, wm->atoms.wm_window_type_desktop);
    c->floated = win_type_is(wm->dpy, &wm->atoms, xid, wm->atoms.wm_window_type_dialog) ||
                 win_type_is(wm->dpy, &wm->atoms, xid, wm->atoms.wm_window_type_utility) ||
                 win_type_is(wm->dpy, &wm->atoms, xid, wm->atoms.wm_window_type_splash);
    {
        Window trans = None;
        if (XGetTransientForHint(wm->dpy, xid, &trans) && trans)
            c->floated = 1;
    }

    if (c->x == 0 && c->y == 0) {
        int mx, my, mw, mh, k;
        mon_rect(wm, mon_of(wm, c), &mx, &my, &mw, &mh);
        k = wm->cascade_n++ % 12;
        c->x = mx + wm->gap + 40 + k * WM_CASCADE_STEP;
        c->y = my + wm->gap + 40 + k * WM_CASCADE_STEP;
    }
    if (c->w <= 0) c->w = 800;
    if (c->h <= 0) c->h = 600;
    constrain_mon(wm, mon_of(wm, c), &c->x, &c->y, c->w, c->h);
    apply_initial_state(wm, c);

    XSelectInput(wm->dpy, xid,
                 StructureNotifyMask | PropertyChangeMask |
                 FocusChangeMask | EnterWindowMask);

    c->next = wm->clients;
    wm->clients = c;
    if (!frame_create(wm, c)) {
        wm->clients = c->next;
        free(c->title);
        free(c);
        return;
    }
    stack_add(wm, xid);
    if (!c->fullscreen && !c->above &&
        client_should_takeover(wm, c, c->w, c->h))
        client_set_full(wm, c, 1);
    else if (!c->floated && !c->fullscreen && !c->above)
        tile_insert(wm, c);
    {
        char *cls = ewmh_class(wm->dpy, xid);
        wmlog("manage %dx%d class=%s %s%s", c->w, c->h, cls ? cls : "?",
              c->title ? c->title : "",
              c->fullscreen ? " fullscreen" : c->floated ? " float" : " tile");
        free(cls);
    }
    client_focus(wm, c);
    dock_refresh(wm);
    ewmh_sync(wm);
}

void client_unmanage(wm_t *wm, Window xid)
{
    client_t **pp = &wm->clients;
    while (*pp && (*pp)->xid != xid) pp = &(*pp)->next;
    if (!*pp) return;
    client_t *c = *pp;
    *pp = c->next;
    stack_del(wm, xid);
    tile_remove(wm, c);
    frame_destroy(wm, c);
    int was_focus = (wm->focus == c);
    int was_min = c->minimized;
    free(c->title);
    free(c);
    if (was_focus) {
        wm->focus = NULL;
        for (client_t *o = wm->clients; o; o = o->next)
            if (o->desk == wm->cur_desk && !o->minimized) {
                client_focus(wm, o);
                break;
            }
        if (!wm->focus) ewmh_sync(wm);
    } else {
        ewmh_sync(wm);
    }
    if (was_min) dock_refresh(wm);
}

client_t *client_find(wm_t *wm, Window xid)
{
    for (client_t *c = wm->clients; c; c = c->next)
        if (c->xid == xid) return c;
    return NULL;
}

client_t *client_resolve(wm_t *wm, Window xid)
{
    if (xid == None || xid == wm->root) return NULL;
    Window w = xid;
    for (int i = 0; i < 16; i++) {
        client_t *c = client_find(wm, w);
        if (c) return c;
        for (client_t *f = wm->clients; f; f = f->next)
            if (f->frame == w) return f;
        Window rret, pret, *kids = NULL;
        unsigned nkids = 0;
        if (!XQueryTree(wm->dpy, w, &rret, &pret, &kids, &nkids)) return NULL;
        if (kids) XFree(kids);
        if (pret == None || pret == wm->root) {
            /* w is (or was) a direct child: one last match attempt. */
            client_t *c2 = client_find(wm, w);
            if (c2) return c2;
            for (client_t *f = wm->clients; f; f = f->next)
                if (f->frame == w) return f;
            return NULL;
        }
        w = pret;
    }
    return NULL;
}

void client_focus(wm_t *wm, client_t *c)
{
    if (!c) {
        wm->focus = NULL;
        XSetInputFocus(wm->dpy, PointerRoot, RevertToPointerRoot, CurrentTime);
        ewmh_sync(wm);
        return;
    }
    if (c->minimized) client_unminimize(wm, c);
    front(wm, c);
    wm->focus = c;
    if (c->desk != wm->cur_desk) client_show_desk(wm, c->desk);
    stack_raise(wm, c);
    paint_borders(wm);
    XSetInputFocus(wm->dpy, c->xid, RevertToPointerRoot, CurrentTime);
    ewmh_sync(wm);
}

void client_hover(wm_t *wm, client_t *c)
{
    if (!c || c == wm->focus || c->minimized) return;
    wm->focus = c;
    paint_borders(wm);
    XSetInputFocus(wm->dpy, c->xid, RevertToPointerRoot, CurrentTime);
    ewmh_sync(wm);
}

void client_show_desk(wm_t *wm, int desk)
{
    if (desk < 0) desk = 0;
    if (desk >= WM_NDESKS) desk = WM_NDESKS - 1;
    wm->cur_desk = desk;
    for (client_t *c = wm->clients; c; c = c->next) {
        Window w = c->frame ? c->frame : c->xid;
        if (c->desk == desk && !c->minimized) XMapWindow(wm->dpy, w);
        else {
            c->ignore_unmap = 1;
            XUnmapWindow(wm->dpy, w);
        }
    }
    XSync(wm->dpy, False);
    wm->focus = NULL;
    for (client_t *c = wm->clients; c; c = c->next)
        if (c->desk == desk && !c->minimized) { client_focus(wm, c); break; }
    if (!wm->focus) {
        XSetInputFocus(wm->dpy, PointerRoot, RevertToPointerRoot, CurrentTime);
        ewmh_sync(wm);
    }
    ewmh_update_desktop(wm->dpy, wm->root, &wm->atoms, desk);
    tile_retile(wm);
}

void client_to_desk(wm_t *wm, client_t *c, int desk)
{
    if (!c) return;
    if (desk < 0) desk = 0;
    if (desk >= WM_NDESKS) desk = WM_NDESKS - 1;
    tile_remove(wm, c);
    c->desk = desk;
    unsigned long d = (unsigned long)desk;
    XChangeProperty(wm->dpy, c->xid, wm->atoms.wm_desktop, XA_CARDINAL, 32,
                    PropModeReplace, (unsigned char *)&d, 1);
    Window w = c->frame ? c->frame : c->xid;
    if (desk == wm->cur_desk && !c->minimized) {
        XMapWindow(wm->dpy, w);
        client_focus(wm, c);
    } else {
        c->ignore_unmap = 1;
        XUnmapWindow(wm->dpy, w);
        if (wm->focus == c) {
            wm->focus = NULL;
            for (client_t *o = wm->clients; o; o = o->next)
                if (o->desk == wm->cur_desk && !o->minimized) {
                    client_focus(wm, o);
                    break;
                }
            if (!wm->focus) ewmh_sync(wm);
        }
    }
    if (!c->floated && !c->fullscreen && !c->above)
        tile_insert(wm, c);
    tile_retile(wm);
}

int client_should_takeover(wm_t *wm, client_t *c, int w, int h)
{
    XClassHint ch;
    int game = 0, host = 0, desk_full, take;
    if (!wm || !c || c->above) return 0;
    memset(&ch, 0, sizeof ch);
    if (XGetClassHint(wm->dpy, c->xid, &ch)) {
        game = class_is_game(ch.res_name) || class_is_game(ch.res_class);
        host = class_is_takeover(ch.res_name) || class_is_takeover(ch.res_class);
        if (ch.res_name) XFree(ch.res_name);
        if (ch.res_class) XFree(ch.res_class);
    }
    {
        int mx, my, mw, mh;
        mon_rect(wm, mon_of(wm, c), &mx, &my, &mw, &mh);
        desk_full = tile_mon_fullscreen(wm, mon_of(wm, c));
        /* Steam Big Picture is 1280×800 (host + large), not monitor-sized, and
         * the desk is empty of fullscreen when it maps beside kitty. */
        take = size_is_takeover(mw, mh, w, h) || game ||
               (host && size_is_large(mw, mh, w, h)) ||
               (desk_full && size_is_large(mw, mh, w, h));
        if (c->floated && !size_is_takeover(mw, mh, w, h) && !game &&
            !(host && size_is_large(mw, mh, w, h)))
            return 0;
    }
    return take;
}

void client_set_full(wm_t *wm, client_t *c, int on)
{
    if (!c) return;
    if (on && c->fullscreen) return;
    if (!on && !c->fullscreen) return;
    if (on) {
        if (c->maximized) {
            c->maximized = 0;
            c->x = c->sx; c->y = c->sy; c->w = c->sw; c->h = c->sh;
        }
        c->sx = c->x; c->sy = c->y; c->sw = c->w; c->sh = c->h;
        tile_remove(wm, c);
        c->fullscreen = 1;
        {
            int mx, my, mw, mh;
            mon_rect(wm, mon_of(wm, c), &mx, &my, &mw, &mh);
            c->x = mx; c->y = my; c->w = mw; c->h = mh;
        }
        {
            Atom state[1] = { wm->atoms.wm_state_fullscreen };
            XChangeProperty(wm->dpy, c->xid, wm->atoms.wm_state, XA_ATOM, 32,
                            PropModeReplace, (unsigned char *)state, 1);
        }
    } else {
        c->fullscreen = 0;
        XDeleteProperty(wm->dpy, c->xid, wm->atoms.wm_state);
        c->x = c->sx; c->y = c->sy; c->w = c->sw; c->h = c->sh;
        constrain(wm, &c->x, &c->y, c->w, c->h);
        if (!c->floated && !c->above)
            tile_insert(wm, c);
    }
    frame_layout(wm, c);
    if (c->fullscreen)
        XSetWindowBorderWidth(wm->dpy, c->frame ? c->frame : c->xid, 0);
    stack_raise(wm, c);
    tile_retile(wm);
    dock_refresh(wm);
    ewmh_sync(wm);
}

void client_toggle_full(wm_t *wm, client_t *c)
{
    if (!c) return;
    client_set_full(wm, c, !c->fullscreen);
}

void client_sync_state(wm_t *wm, client_t *c)
{
    Atom actual_type;
    int actual_format;
    unsigned long nitems, bytes_after;
    unsigned char *data = NULL;
    int full = 0;
    if (!c) return;
    if (XGetWindowProperty(wm->dpy, c->xid, wm->atoms.wm_state, 0, 16, False,
                           XA_ATOM, &actual_type, &actual_format, &nitems,
                           &bytes_after, &data) != Success)
        return;
    if (data && actual_format == 32) {
        unsigned long i;
        for (i = 0; i < nitems; i++)
            if (((Atom *)data)[i] == wm->atoms.wm_state_fullscreen)
                full = 1;
    }
    if (data) XFree(data);
    if (full != c->fullscreen)
        client_set_full(wm, c, full);
}

void client_toggle_max(wm_t *wm, client_t *c)
{
    if (!c) return;
    if (c->fullscreen) client_toggle_full(wm, c);  /* un-fullscreen first */
    if (!c->maximized) {
        c->sx = c->x; c->sy = c->y; c->sw = c->w; c->sh = c->h;
        c->maximized = 1;
        int x, y, w, h, m = mon_of(wm, c);
        mon_work(wm, m, &x, &y, &w, &h);
        if (m == mon_primary(wm))
            h -= dock_reserve(wm);
        tile_title_inset(&y, &h);
        if (h < 64) h = 64;
        c->x = x; c->y = y; c->w = w; c->h = h;
        Atom state[2] = { wm->atoms.wm_state_maxv, wm->atoms.wm_state_maxh };
        XChangeProperty(wm->dpy, c->xid, wm->atoms.wm_state, XA_ATOM, 32,
                        PropModeReplace, (unsigned char *)state, 2);
    } else {
        c->maximized = 0;
        XDeleteProperty(wm->dpy, c->xid, wm->atoms.wm_state);
        c->x = c->sx; c->y = c->sy; c->w = c->sw; c->h = c->sh;
        constrain(wm, &c->x, &c->y, c->w, c->h);
    }
    frame_layout(wm, c);
    stack_raise(wm, c);
}

void client_minimize(wm_t *wm, client_t *c)
{
    if (!c || c->minimized) return;
    wmlog("minimize %s", c->title);
    c->minimized = 1;
    if (c->frame) {
        c->ignore_unmap = 1;
        XUnmapWindow(wm->dpy, c->frame);
    }
    Atom state[1] = { XInternAtom(wm->dpy, "_NET_WM_STATE_HIDDEN", False) };
    XChangeProperty(wm->dpy, c->xid, wm->atoms.wm_state, XA_ATOM, 32,
                    PropModeReplace, (unsigned char *)state, 1);
    long wmstate[2] = { 3 /* IconicState */, None };
    XChangeProperty(wm->dpy, c->xid,
                    XInternAtom(wm->dpy, "WM_STATE", False),
                    XInternAtom(wm->dpy, "WM_STATE", False),
                    32, PropModeReplace, (unsigned char *)wmstate, 2);
    if (wm->focus == c) {
        wm->focus = NULL;
        for (client_t *o = wm->clients; o; o = o->next)
            if (o->desk == c->desk && !o->minimized) {
                client_focus(wm, o);
                break;
            }
        if (!wm->focus) {
            XSetInputFocus(wm->dpy, PointerRoot, RevertToPointerRoot,
                           CurrentTime);
            ewmh_sync(wm);
        }
    }
    dock_flash(wm);
}

void client_unminimize(wm_t *wm, client_t *c)
{
    if (!c || !c->minimized) return;
    wmlog("unminimize %s", c->title);
    c->minimized = 0;
    XDeleteProperty(wm->dpy, c->xid, wm->atoms.wm_state);
    long wmstate[2] = { 1 /* NormalState */, None };
    XChangeProperty(wm->dpy, c->xid,
                    XInternAtom(wm->dpy, "WM_STATE", False),
                    XInternAtom(wm->dpy, "WM_STATE", False),
                    32, PropModeReplace, (unsigned char *)wmstate, 2);
    if (c->desk != wm->cur_desk) client_show_desk(wm, c->desk);
    else if (c->frame) XMapWindow(wm->dpy, c->frame);
    client_focus(wm, c);
    dock_refresh(wm);
}

/* ms since boot, monotonic */
static long now_ms(void)
{
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return ts.tv_sec * 1000L + ts.tv_nsec / 1000000L;
}

#define WM_CLOSE_KILL_MS 10000

void client_close(wm_t *wm, client_t *c)
{
    if (!c) return;
    Atom *protos = NULL;
    int n = 0;
    int can_delete = 0;
    if (XGetWMProtocols(wm->dpy, c->xid, &protos, &n)) {
        for (int i = 0; i < n; i++)
            if (protos[i] == wm->atoms.wm_delete_window) can_delete = 1;
        XFree(protos);
    }
    if (can_delete) {
        XEvent e;
        memset(&e, 0, sizeof e);
        e.xclient.type = ClientMessage;
        e.xclient.window = c->xid;
        e.xclient.message_type = wm->atoms.wm_protocols;
        e.xclient.format = 32;
        e.xclient.data.l[0] = (long)wm->atoms.wm_delete_window;
        e.xclient.data.l[1] = CurrentTime;
        XSendEvent(wm->dpy, c->xid, False, NoEventMask, &e);
        XFlush(wm->dpy);
        /* Politely asked; if the app ignores the request the window and
         * its process stay forever. Escalate: force-kill after CLOSE_KILL_MS
         * if the window is still managed. Apps mid-save-dialog get a
         * 10-second grace to answer; the explicit kill bind exists for
         * impatient users who do not want to wait. */
        c->kill_at = now_ms() + WM_CLOSE_KILL_MS;
    } else {
        XKillClient(wm->dpy, c->xid);
    }
}

void client_kill(wm_t *wm, client_t *c)
{
    if (!c) return;
    wmlog("kill %s", c->title ? c->title : "?");
    c->kill_at = 0;
    XKillClient(wm->dpy, c->xid);
    XFlush(wm->dpy);
}

/* Fire close escalations: a window that ignored WM_DELETE for
 * WM_CLOSE_KILL_MS gets its X connection killed, which takes the app
 * down with it. */
void client_tick(wm_t *wm)
{
    long now = now_ms();
    for (client_t *c = wm->clients; c; c = c->next) {
        if (c->kill_at && now >= c->kill_at) {
            wmlog("close escalation %s", c->title ? c->title : "?");
            c->kill_at = 0;
            XKillClient(wm->dpy, c->xid);
        }
    }
    XFlush(wm->dpy);
}

void client_nudge(wm_t *wm, client_t *c, int dx, int dy)
{
    if (!c || c->fullscreen || c->maximized) return;
    c->x += dx; c->y += dy;
    constrain(wm, &c->x, &c->y, c->w, c->h);
    c->mon = mon_at(wm, c->x + c->w / 2, c->y + c->h / 2);
    frame_layout(wm, c);
}

void client_focus_dir(wm_t *wm, int dx, int dy)
{
    tile_note_focus_dir(dx, dy);
    client_t *from = wm->focus;
    if (!from) {
        for (client_t *c = wm->clients; c; c = c->next)
            if (c->desk == wm->cur_desk && !c->minimized) {
                client_focus(wm, c);
                return;
            }
        return;
    }
    int fx = from->x + from->w / 2;
    int fy = from->y + from->h / 2;
    client_t *best = NULL;
    long best_score = 0;
    for (client_t *c = wm->clients; c; c = c->next) {
        if (c == from || c->desk != wm->cur_desk || c->minimized) continue;
        int cx = c->x + c->w / 2 - fx;
        int cy = c->y + c->h / 2 - fy;
        long primary = (long)cx * dx + (long)cy * dy;
        if (primary <= 0) continue;
        long perp = labs((long)cx * dy - (long)cy * dx);
        long score = primary + perp * 3;
        if (!best || score < best_score) { best = c; best_score = score; }
    }
    if (best) {
        client_focus(wm, best);
        return;
    }
    {
        int nb = mon_neighbor(wm, mon_of(wm, from), dx, dy);
        if (nb < 0) return;
        for (client_t *c = wm->clients; c; c = c->next) {
            if (c == from || c->desk != wm->cur_desk || c->minimized) continue;
            if (mon_of(wm, c) != nb) continue;
            int cx = c->x + c->w / 2 - fx;
            int cy = c->y + c->h / 2 - fy;
            long primary = (long)cx * dx + (long)cy * dy;
            long perp = labs((long)cx * dy - (long)cy * dx);
            long score = (primary > 0 ? primary : 0) + perp * 3;
            if (!best || score < best_score) { best = c; best_score = score; }
        }
        if (best) client_focus(wm, best);
    }
}

void client_preset(wm_t *wm, client_t *c, const char *which)
{
    if (!c || c->fullscreen || c->maximized) return;
    int g = wm->gap;
    int m = mon_of(wm, c);
    int mx, my, mw, mh, H;
    mon_rect(wm, m, &mx, &my, &mw, &mh);
    H = mh;
    if (m == mon_primary(wm))
        H = mh - dock_reserve(wm);
    if (!strcmp(which, "left")) {
        c->x = mx + g; c->y = my + g; c->w = mw / 2 - g * 2; c->h = H - g * 2;
    } else if (!strcmp(which, "right")) {
        c->w = mw / 2 - g * 2; c->h = H - g * 2;
        c->x = mx + mw / 2 + g; c->y = my + g;
    } else if (!strcmp(which, "top")) {
        c->x = mx + g; c->y = my + g; c->w = mw - g * 2; c->h = H / 2 - g * 2;
    } else {
        c->w = 1200; c->h = 700;
        if (c->w > mw - g * 2) c->w = mw - g * 2;
        if (c->h > H - g * 2) c->h = H - g * 2;
        c->x = mx + (mw - c->w) / 2; c->y = my + (H - c->h) / 2;
    }
    tile_title_inset(&c->y, &c->h);
    constrain_mon(wm, m, &c->x, &c->y, c->w, c->h);
    frame_layout(wm, c);
    stack_raise(wm, c);
}

client_t *client_at(wm_t *wm, int desk, int idx)
{
    int i = 0;
    for (client_t *c = wm->clients; c; c = c->next) {
        if (c->desk != desk || c->minimized) continue;
        if (i++ == idx) return c;
    }
    return NULL;
}

int client_stack(wm_t *wm, Window *out, int max)
{
    int n = wm->nstack < max ? wm->nstack : max;
    for (int i = 0; i < n; i++) out[i] = wm->stack[i];
    return n;
}
