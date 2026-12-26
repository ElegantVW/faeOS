/* mon_geom.h — monitor hit tests. No X.
 * nmon==1 at 0,0,sw,sh matches the old single-screen path. */
#ifndef FAE_WM_MON_GEOM_H
#define FAE_WM_MON_GEOM_H

#include <stdlib.h>

#ifndef WM_NMONS
#define WM_NMONS 4
#endif

typedef struct {
    char name[32];
    int  x, y, w, h;
    int  primary;
} mon_geom_t;

static int mon_geom_primary(const mon_geom_t *mons, int n)
{
    int i;
    if (n <= 0) return 0;
    for (i = 0; i < n; i++)
        if (mons[i].primary) return i;
    return 0;
}

static int mon_geom_at(const mon_geom_t *mons, int n, int x, int y)
{
    int i, bi = 0;
    long best = 0;
    if (n <= 0) return 0;
    for (i = 0; i < n; i++) {
        if (x >= mons[i].x && x < mons[i].x + mons[i].w &&
            y >= mons[i].y && y < mons[i].y + mons[i].h)
            return i;
    }
    for (i = 0; i < n; i++) {
        long dx = (long)x - (mons[i].x + mons[i].w / 2);
        long dy = (long)y - (mons[i].y + mons[i].h / 2);
        long d = dx * dx + dy * dy;
        if (i == 0 || d < best) { best = d; bi = i; }
    }
    return bi;
}

static int mon_geom_neighbor(const mon_geom_t *mons, int n, int m, int dx, int dy)
{
    int i, best = -1;
    long best_s = 0;
    int fx, fy;
    if (n <= 0 || m < 0 || m >= n) return -1;
    if (!dx && !dy) return -1;
    fx = mons[m].x + mons[m].w / 2;
    fy = mons[m].y + mons[m].h / 2;
    for (i = 0; i < n; i++) {
        int cx, cy;
        long prim, perp, s;
        if (i == m) continue;
        cx = mons[i].x + mons[i].w / 2 - fx;
        cy = mons[i].y + mons[i].h / 2 - fy;
        prim = (long)cx * dx + (long)cy * dy;
        if (prim <= 0) continue;
        perp = labs((long)cx * dy - (long)cy * dx);
        s = prim + perp * 3;
        if (best < 0 || s < best_s) { best = i; best_s = s; }
    }
    return best;
}

#endif
