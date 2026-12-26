# fae-wm

**Jana** — the house window manager. Tiling by default, EWMH-serving, X11,
written in C. Jana spins the rooms: new windows split the focused cell,
games and Big Picture take the glass, Super+d is the in-house launcher.

The Alt+Tab switcher is built in and reads the WM's own focus stack: exact
recency, mouse clicks included, no ring file, no grab races.

## Build

    make
    make install      # -> ~/bin/fae-wm
    make clean

Needs: Xlib, cairo, pangocairo (same as the old switcher had).

## Trying it

fae-wm is the session window manager (`.xinitrc` hands the session to it
after the seal greeter). Log out and back in to pick up a fresh build.

## Use

Alt+Tab opens the panel (pre-stepped one), Tab walks forward (hold to
skim), Shift+Tab walks back with either Shift, Esc cancels silently,
releasing Alt commits. A tap steps once.

Keys (rebindable, see Config):

- `Super+h` help overlay
- `Super+d` launch (pins + `.desktop`)
- `Super+Shift+q` close · `Super+Shift+x` kill (force) · `Super+m` minimize · `Super+Shift+f` maximize · `Super+f` fullscreen
- `Super+v` / `Super+s` next split stacked / side-by-side
- `Super+e` even split · `Super+t` dwindle / master-stack
- `Super+r` then hjkl grow the split (tile) or resize (float)
- `Super+Shift+Space` float / tile
- `Super+j/k/l/;` focus · `Super+Shift+j/k/l/;` swap (tiled) or nudge (float)
- `Super+Return` terminal · `Super+1..0` workspaces
- `Super+=` / `Super+-` dock size (0.80 … 2.00, persisted as `dock_scale`)
- `Super+s` screenshot · `Super+Shift+s` drag-select screenshot (jana-shot)
- Click focuses+raises · `Super+drag` moves · `Super+right-drag` resizes (float)
- Close asks the app politely (WM_DELETE); if the window ignores it for 10s
  Jana force-kills the client. `Super+Shift+x` kills immediately.

## Config

`$FAE_WM_CONFIG` or `~/.config/fae-wm/config`. Missing file is fine:
built-in defaults stand in. Lines:

    gap 4
    border 2
    color_focus #e879a0
    color_unfocus #9d5c75
    bind Mod4+Return exec kitty
    bind Mod4+Shift+q close
    bind Mod4+j focus left
    bind Mod4+1 workspace 1
    bind Mod4+Shift+1 toworkspace 1
    exec picom --config ~/.config/picom/picom.conf
    exec jana-notifyd
    wallpaper ~/Pictures/wall.png
    dock_dwell 280
    dock_hotspot center
    dock_scale 1.00

Actions: `exec`, `close`, `kill`, `fullscreen`, `focus <dir>`, `move <dir>`,
`workspace <n>`, `toworkspace <n>`, `resize-mode`, `preset
<left|right|top|center>`, `reload`, `quit`, `help`, `launch`,
`dock-scale <up|down>`.
Modifiers: `Mod1/Alt`, `Mod4/Super`, `Shift`, `Ctrl`. `fae-wm --check`
validates and prints what it loaded.

## Design rules

- **Tiling by default.** New windows split the focused cell by shape (wide → columns, tall → rows), land on the side you last walked, and leave focus ~62%. `Super+v`/`s` override the next split only. Dialogs float. Super+Shift+Space toggles.
- **Border-only frames.** No titlebar. Focus is a 2 px pink border. Fullscreen has none.
- **EWMH served, never depended on.** Client list, stacking, active window,
  desktops, fullscreen state, close semantics — published for bars, pagers
  and scripts. Our own focus stack is internal and exact.
- **Viewer/mutator split kept where it matters:** the panel only draws;
  the gesture commits one focus change.
- **Remembered bugs, encoded:** rotate-don't-resort, append-don't-prepend,
  Esc-never-commits, stacking-is-not-recency (moot inside, kept as comments).

## Dual head

`fae-display` (from `.xinitrc` and autostart) makes HDMI-1 primary and
places every other connected output `--right-of` it. Super+1…0 switches
**both** screens. Each desk has one tile tree per monitor. The dock lives
on the primary (HP 24f). Fullscreen and games take the panel they are on.
Super+hjkl can cross the bezel; Super+Shift+hjkl sends a window across.
Super+h names the keys. Independent workspaces per output are a later cut.

## Known gaps (v1)

- No titlebars (borders only). No tabbed/stacked/scratchpad/marks.
- Withdrawn (minimized) windows are forgotten until remapped.
- No independent workspaces per output.

## House desktop services

The desktop is Jana's, top to bottom — no i3, no feh, no dunst:

- **Wallpaper** — `wall.c` paints the config's `wallpaper` PNG onto the root
  pixmap itself (cover-fit). feh is gone from autostart.
- **jana-notifyd** — the notification daemon (default autostart). Owns
  org.freedesktop.Notifications on the session bus via sd-bus and paints
  popups in the starship chrome, stacked top-right. Urgency 2 and
  `timeout=0` stick until clicked; clicking invokes a `default` action.
  Supersedes dunst.
- **jana-shot** — screenshots in Xlib + cairo, no ImageMagick. Full screen
  by default into `~/Pictures/shots/`; `-s` drag-selects a region with a
  pink rubber band (right-click or Esc cancels).
- **fae-cycle / fae-panel / fae-win** — pure EWMH now: `_NET_CLIENT_LIST`,
  `_NET_ACTIVE_WINDOW`, xdotool activation. No i3-msg tree scraping, no
  scratchpad cases (Jana has no scratchpad). `fae-bar.sh` (an i3bar stream)
  and `i3-cycle-win.py` are retired — the dock and the built-in switcher
  own those jobs.

## Dock

The overlays and dock share the house starship box: rose Unicode frame,
pink title, plum fill, and pale body text. The bottom-center shelf keeps
round wells inside the frame, with status above and music/mail/focus below.
Hover lifts a well; width follows the icons while the title rule keeps a
minimum width. `Super+=` / `Super+-` size. `make test` covers hotspot/dwell,
scale, fit, and box geometry. Log out after `make install`.
