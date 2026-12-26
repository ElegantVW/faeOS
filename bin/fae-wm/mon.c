/* mon.c — XRandR monitor list.
 * nmon==1 at 0,0,sw,sh is the old single-screen path. */
#include "mon.h"
#include "mon_geom.h"

#include <stdio.h>
#include <string.h>

#include <X11/Xlib.h>
#include <X11/Xatom.h>
#include <X11/extensions/Xrandr.h>

_Static_assert(sizeof(mon_t) == sizeof(mon_geom_t), "mon_t matches mon_geom_t");

static void one_screen(wm_t *wm)
{
    memset(wm->mons, 0, sizeof wm->mons);
    wm->nmon = 1;
    snprintf(wm->mons[0].name, sizeof wm->mons[0].name, "screen");
    wm->mons[0].x = 0;
    wm->mons[0].y = 0;
    wm->mons[0].w = wm->sw > 0 ? wm->sw : 1920;
    wm->mons[0].h = wm->sh > 0 ? wm->sh : 1080;
    wm->mons[0].primary = 1;
}

int mons_select_randr(wm_t *wm)
{
    wm->rr_event = -1;
    wm->rr_error = 0;
    if (!wm->dpy) return 0;
    if (!XRRQueryExtension(wm->dpy, &wm->rr_event, &wm->rr_error)) {
        wm->rr_event = -1;
        return 0;
    }
    XRRSelectInput(wm->dpy, wm->root, RRScreenChangeNotifyMask);
    return 1;
}

void mons_refresh(wm_t *wm)
{
    int n = 0, i, pri = -1;
    XRRMonitorInfo *info;
    if (!wm || !wm->dpy) { one_screen(wm); return; }
    info = XRRGetMonitors(wm->dpy, wm->root, True, &n);
    if (!info || n <= 0) {
        if (info) XRRFreeMonitors(info);
        one_screen(wm);
        return;
    }
    memset(wm->mons, 0, sizeof wm->mons);
    if (n > WM_NMONS) n = WM_NMONS;
    wm->nmon = n;
    for (i = 0; i < n; i++) {
        char *nm = XGetAtomName(wm->dpy, info[i].name);
        snprintf(wm->mons[i].name, sizeof wm->mons[i].name, "%s",
                 nm && *nm ? nm : "mon");
        if (nm) XFree(nm);
        wm->mons[i].x = info[i].x;
        wm->mons[i].y = info[i].y;
        wm->mons[i].w = info[i].width;
        wm->mons[i].h = info[i].height;
        wm->mons[i].primary = info[i].primary ? 1 : 0;
        if (wm->mons[i].primary) pri = i;
        if (wm->mons[i].w < 1) wm->mons[i].w = 1;
        if (wm->mons[i].h < 1) wm->mons[i].h = 1;
    }
    XRRFreeMonitors(info);
    if (pri < 0) {
        for (i = 0; i < n; i++) {
            if (!strcmp(wm->mons[i].name, "HDMI-1") ||
                !strcmp(wm->mons[i].name, "HDMI-A-1")) {
                pri = i;
                break;
            }
        }
        if (pri < 0) pri = 0;
        wm->mons[pri].primary = 1;
    }
}

int mon_primary(const wm_t *wm)
{
    if (!wm || wm->nmon <= 0) return 0;
    return mon_geom_primary((const mon_geom_t *)wm->mons, wm->nmon);
}

int mon_at(const wm_t *wm, int x, int y)
{
    if (!wm || wm->nmon <= 0) return 0;
    return mon_geom_at((const mon_geom_t *)wm->mons, wm->nmon, x, y);
}

int mon_of(const wm_t *wm, const client_t *c)
{
    int m;
    if (!wm || wm->nmon <= 0) return 0;
    if (!c) return mon_primary(wm);
    m = c->mon;
    if (m < 0 || m >= wm->nmon) return mon_primary(wm);
    return m;
}

int mon_neighbor(const wm_t *wm, int m, int dx, int dy)
{
    if (!wm || wm->nmon <= 0) return -1;
    return mon_geom_neighbor((const mon_geom_t *)wm->mons, wm->nmon, m, dx, dy);
}

void mon_rect(const wm_t *wm, int m, int *x, int *y, int *w, int *h)
{
    if (!wm || wm->nmon <= 0 || m < 0 || m >= wm->nmon) {
        if (x) *x = 0;
        if (y) *y = 0;
        if (w) *w = wm ? wm->sw : 1920;
        if (h) *h = wm ? wm->sh : 1080;
        return;
    }
    if (x) *x = wm->mons[m].x;
    if (y) *y = wm->mons[m].y;
    if (w) *w = wm->mons[m].w;
    if (h) *h = wm->mons[m].h;
}

void mon_work(const wm_t *wm, int m, int *x, int *y, int *w, int *h)
{
    int g = wm ? wm->gap : 0;
    int rx, ry, rw, rh;
    mon_rect(wm, m, &rx, &ry, &rw, &rh);
    rx += g; ry += g;
    rw -= 2 * g; rh -= 2 * g;
    if (rw < 64) rw = 64;
    if (rh < 64) rh = 64;
    if (x) *x = rx;
    if (y) *y = ry;
    if (w) *w = rw;
    if (h) *h = rh;
}

void mons_clamp_clients(wm_t *wm)
{
    client_t *c;
    if (!wm) return;
    for (c = wm->clients; c; c = c->next)
        c->mon = mon_at(wm, c->x + c->w / 2, c->y + c->h / 2);
}
