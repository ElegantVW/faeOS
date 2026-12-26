# jana-notifyd — house notification daemon (shares the starship chrome painter
# with fae-wm; chrome.c lives one directory up).
CC      ?= cc
WM_DIR  := ../fae-wm
CFLAGS  += -O2 -Wall -Wextra -Wno-unused-parameter -I$(WM_DIR) \
           $(shell pkg-config --cflags x11 cairo pangocairo libsystemd)
LDLIBS  += $(shell pkg-config --libs x11 cairo pangocairo libsystemd)

jana-notifyd: main.c $(WM_DIR)/chrome.c $(WM_DIR)/chrome.h $(WM_DIR)/chrome_geom.h $(WM_DIR)/theme.h
	$(CC) $(CFLAGS) -o $@ main.c $(WM_DIR)/chrome.c $(LDLIBS)

install: jana-notifyd
	cp -f jana-notifyd $(HOME)/bin/

clean:
	rm -f jana-notifyd

.PHONY: install clean
