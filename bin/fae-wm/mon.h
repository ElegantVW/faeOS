/* mon.h — RandR monitor list. */
#ifndef FAE_WM_MON_H
#define FAE_WM_MON_H

#include "client.h"

void mons_refresh(wm_t *wm);
int  mons_select_randr(wm_t *wm); /* 1 if RandR is live */
int  mon_primary(const wm_t *wm);
int  mon_at(const wm_t *wm, int x, int y);
int  mon_of(const wm_t *wm, const client_t *c);
int  mon_neighbor(const wm_t *wm, int m, int dx, int dy);
void mon_rect(const wm_t *wm, int m, int *x, int *y, int *w, int *h);
void mon_work(const wm_t *wm, int m, int *x, int *y, int *w, int *h);
void mons_clamp_clients(wm_t *wm);

#endif
