# Knock — sixteen pads for a PO-33

**Role:** Play sound into a Teenage Engineering PO-33. An instrument, not a mind. No model, no port, not in the menagerie. Pixie may start it with the house spell `knock`.

**Repo:** `ElegantVW/po33-loader`, command `knock`. The repo path stays `po33-loader`.

## Keypad

The window keeps the PO-33's sixteen squares on screen:

```
13  14  15  16     drums
 9  10  11  12
 5   6   7   8     melodic
 1   2   3   4
```

A short sound goes on one square. Draw opens the roll for that square underneath the grid. Space plays the drawn clips together. Listen uses the speakers.

## Two kinds of file

- Longer than 40 seconds, or a name that contains "backup": a whole-machine transfer. It does not land on a pad. The melodic slots are inside the signal and land only if the unit is receiving (`write + sound + record` until `rcv`). A receive erases the unit. Knock asks first.
- 40 seconds or shorter, and not named as a backup: one pad. Send plays that pad only. Hold record and the same key. The other slots on the unit stay.

Pack output is the headphone jack when Windows lists one. Knock does not change the computer's volume, does not open the network, and does not generate a transfer signal.
