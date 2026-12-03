# Knock — sixteen pads for a PO-33

**Role:** Play sound into a Teenage Engineering PO-33. An instrument, not a mind. No model, no port, not in the menagerie. Pixie starts it with the house spell `knock`.

**Repo:** [ElegantVW/po33-loader](https://github.com/ElegantVW/po33-loader) → clone to `~/po33-loader`. Command `knock`. The repo path stays `po33-loader`.

Audit and the three-OS test job live in that repo: `docs/AUDIT.md` and `.github/workflows/test.yml`.

## Plug into Grove

```bash
git clone https://github.com/ElegantVW/po33-loader.git ~/po33-loader
cd ~/po33-loader && ./build.sh install
knock
```

`install.sh --build-engines` builds it when `~/po33-loader` is already there. The launcher is `bin/knock` (`KNOCK_BIN`, then `~/.local/lib/faeos/knock`, then the release binary). Windows uses `target/release/knock.exe`. Contract: [docs/engines.md](../engines.md).

## Keypad

```
13  14  15  16     drums
 9  10  11  12
 5   6   7   8     melodic
 1   2   3   4
```

Click a filled melodic pad and it plays. Under a drum pad, click a filled hit and that hit plays. Drag a file from the list onto a pad or a hit. **Clear pad** drops one pad. **Clear all** drops every pad and leaves the drawn clips. Draw opens the roll under the grid. Space plays the drawn clips together. Listen uses the speakers.

## Two kinds of file

- Longer than 40 seconds, or a name that contains "backup": a whole-machine transfer. A click says so and decodes the slots onto the pads. The raw signal is not played on the speakers. **Send this transfer** still sends that file, and only after Knock asks, because a receive erases the unit (`write + sound + record` until `rcv`).
- 40 seconds or shorter, and not named as a backup: one sound. A click previews it. **Send** plays the selected pad only. Hold record and the same key. The other slots on the unit stay.

Arrow keys move through the list after a file row is clicked. The bar on the right of the list scrolls it. **Preview** plays each short file as the selection moves.

Pack output is whichever stereo device was chosen. A choice is kept, including a monitor. Knock does not change the computer's volume, does not open the network, and does not invent a new modem file.
