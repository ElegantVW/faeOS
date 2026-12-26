/* chrome_geom.h — starship box character geometry. No X or graphics APIs. */
#ifndef FAE_WM_CHROME_GEOM_H
#define FAE_WM_CHROME_GEOM_H

#include <stddef.h>
#include <stdio.h>
#include <string.h>

static inline int chrome_text_cells(const char *text)
{
    int cells = 0;
    const unsigned char *p = (const unsigned char *)(text ? text : "");
    while (*p) {
        if ((*p & 0xc0) != 0x80) cells++;
        p++;
    }
    return cells;
}

static inline int chrome_title_segment(char *dst, size_t cap, const char *title)
{
    int n;
    if (!dst || cap == 0) return -1;
    n = snprintf(dst, cap, " \xe2\x9c\xa6 %s \xe2\x9c\xa6 ",
                 title ? title : "");
    if (n < 0 || (size_t)n >= cap) {
        dst[cap - 1] = 0;
        return -1;
    }
    return chrome_text_cells(dst);
}

static inline int chrome_dash_len(int span, int title_seg_len)
{
    int n = span - title_seg_len - 1;
    return n > 0 ? n : 0;
}

static inline int chrome_span(int inner)
{
    return inner + 2;
}

static inline int chrome_outer(int span)
{
    return span + 2;
}

static inline size_t chrome_utf8_bytes(const unsigned char *p)
{
    if ((*p & 0x80) == 0) return 1;
    if ((*p & 0xe0) == 0xc0) return 2;
    if ((*p & 0xf0) == 0xe0) return 3;
    if ((*p & 0xf8) == 0xf0) return 4;
    return 1;
}

static inline int chrome_ellipsize_title(char *dst, size_t cap,
                                         const char *title, int inner)
{
    const unsigned char *p = (const unsigned char *)(title ? title : "");
    int max_cells = inner - 5;
    int cells = chrome_text_cells(title);
    size_t out = 0;
    int keep;

    if (!dst || cap == 0) return -1;
    dst[0] = 0;
    if (max_cells <= 0) return 0;
    if (cells <= max_cells) {
        size_t n = strlen(title ? title : "");
        if (n >= cap) n = cap - 1;
        memcpy(dst, title ? title : "", n);
        dst[n] = 0;
        return chrome_text_cells(dst);
    }

    keep = max_cells > 3 ? max_cells - 3 : max_cells;
    for (int i = 0; i < keep && *p; i++) {
        size_t n = chrome_utf8_bytes(p);
        if (out + n >= cap) break;
        memcpy(dst + out, p, n);
        out += n;
        p += n;
    }
    if (max_cells > 3 && out + 3 < cap) {
        memcpy(dst + out, "...", 3);
        out += 3;
    }
    dst[out] = 0;
    return chrome_text_cells(dst);
}

#endif /* FAE_WM_CHROME_GEOM_H */
