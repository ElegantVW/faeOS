# jana-shot — the house screenshot tool (Xlib + cairo PNG writer).
CC     ?= cc
CFLAGS += -O2 -Wall -Wextra -Wno-unused-parameter \
          $(shell pkg-config --cflags x11 cairo)
LDLIBS += $(shell pkg-config --libs x11 cairo)

jana-shot: jana-shot.c
	$(CC) $(CFLAGS) -o $@ jana-shot.c $(LDLIBS)

install: jana-shot
	cp -f jana-shot $(HOME)/bin/

clean:
	rm -f jana-shot

.PHONY: install clean
