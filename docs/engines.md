# Engines — plug-and-play build contract

Grove's kit (GitHub: **faeOS**) is **source-only**: scripts, configs, and thin launchers in git.
A later `grove-kit` rename is a separate cut. Paths below stay `faeos` so today's installs keep working.
Heavy Rust binaries are **built on the machine**, never committed.

This page is the canonical integration contract for:

| Engine | Repo / tree | Public command |
|--------|-------------|----------------|
| **Bulwark** (house) | `ElegantVW/bulwark` → `~/bulwark` (`house/`) | `bulwark` |
| **Seal** (glass) | `ElegantVW/bulwark` → `~/bulwark` (`glass/`) | `seal` / `seal-login` / `seald` |
| **Fairy Lantern** | `ElegantVW/fairy-lantern` → `~/fairy-lantern` | `fairy` / `fairy-lantern` |
| **Hearth** | in-tree `faeos/hearth` (incomplete) | `hearth` |
| **Rift** | in-tree `faeos/rift` (incomplete) | `rift` |
| **Ether** | `~/ether` (ElegantVW/ether when published) | `ether` / `whisper` / `listen` / `status` |
| **Pixie** | `ElegantVW/pixie` → `~/pixie` | `pixie` |
| **Spellbook** | `ElegantVW/spellbook` → `~/spellbook` | `spellbook` |
| **Knock** | `ElegantVW/po33-loader` → `~/po33-loader` | `knock` |

## Paths

| Role | Path |
|------|------|
| Public CLI | `$HOME/bin/<name>` — **always a shell launcher** |
| Installed binary | `$HOME/.local/lib/faeos/<name>` — written only by `./build.sh install` |
| Dev tree binary | `$HOME/<repo>/target/release/<name>` (or `~/faeos/<crate>/target/release/<name>`) |

## Discovery order (every launcher)

1. Env override: `BULWARK_BIN`, `FAIRY_BIN`, `SEAL_BIN`, `HEARTH_BIN`, `RIFT_BIN`, `ETHER_BIN`, `PIXIE_BIN`, `SPELLBOOK_BIN`, `KNOCK_BIN`
2. `~/.local/lib/faeos/<name>`
3. Sibling / known release tree (e.g. `~/bulwark/target/release/bulwark`)
4. Clear error with a one-line build hint (exit 127)

Fairy also auto-rebuilds when the source tree is newer than `target/release/fairy`.

## Second machine (recommended)

```bash
# 1. Kit (no cargo required)
git clone git@github.com:ElegantVW/faeOS.git ~/faeos
cd ~/faeos && ./install.sh

# 2. Optional engines — each is seamless after install
git clone git@github.com:ElegantVW/bulwark.git ~/bulwark
cd ~/bulwark && ./build.sh install   # installs house (bulwark) + glass (seal)

git clone git@github.com:ElegantVW/fairy-lantern.git ~/fairy-lantern
cd ~/fairy-lantern && ./build.sh install

git clone https://github.com/ElegantVW/po33-loader.git ~/po33-loader
cd ~/po33-loader && ./build.sh install   # knock, the PO-33 instrument

# 3. In-tree guest / terminal (optional, incomplete)
cd ~/faeos && ./install.sh --build
# or individually:
#   cd ~/faeos/hearth && ./build.sh install
#   cd ~/faeos/rift && ./build.sh install
#   cd ~/ether && ./build.sh install --house
```

Or, if sibling engine trees already exist:

```bash
cd ~/faeos && ./install.sh --build --build-engines
```

## Installer rules

- `build.sh install` copies the **ELF into** `~/.local/lib/faeos/`, never into git.
- It may place/update a **launcher script** in `~/bin` if missing, or if `~/bin/<name>` is still a leftover ELF.
- It **never** replaces a good launcher with a raw binary.
- `faeos/install.sh` copies launchers + scripts only; use `--build` / `--build-engines` to compile.

## Engine dependencies (standalone installs)

| Engine | Needs | If missing |
|--------|-------|------------|
| Bulwark | Linux + sudo (password prompt at raise time) | wall never raises; status says so |
| Seal | X11 + PAM stack | lock face cannot grab/auth |
| Pixie stack | `*.gguf` models on disk | every app refuses; installer warns |
| Kur | menagerie (mind :8081) + kur-server (pen :8083) | quiet pen; `./install.sh --with-menagerie` fetches the mind |
| Siren | mpv (local); follow needs speaker LAN + `:8899`; HEOS via `siren heos` | installer warns; cast needs LAN HEOS + minidlna |
| Goblin | TLS network; OS keyring or `0600` secrets file | summon guides; never in JSON/logs |
| Fairy Lantern | `pw-cat` or `aplay`; user-supplied ROMs | sine fallback; no ROMs in git |
| Knock | a stereo output (WASAPI, Core Audio, or ALSA); packs stay on disk | the window says which output is missing |
| Mourama | LAN/Tailscale; `:4747` stays off the internet | single-player against yourself |
| kindling | nasm, qemu, edk2-ovmf, nightly Rust | build fails loud at `make` |

Standalone repo installs must fail loud with `next:` — never silently half-work.

## Bulwark trust / attack (agents)

Long-term path **D** (cold review). Near work: repo docs  
`TRUST.md` (shield is not the attacker) → `ADVERSARIAL.md` (sandbox cards).  
Do not claim “best/pro” until those cards pass with SHAs.

## Raise the wall (Bulwark)

Building Bulwark installs the engine only. The front-door lock stays **down** until you raise Aegis:

```bash
sudo bulwark aegis apply desktop
bulwark aegis confirm
sudo bulwark install --system   # keep wall after reboot
bulwark          # look — must not say SAFE if the wall is missing
```

- **desktop** profile: no SSH; fae AI ports only on `127.0.0.1`
- **server-ssh** if you intentionally want port 22
- Boot: `bulwark-aegis.service` runs `aegis restore` from `/var/lib/bulwark/`
- Seal (screen lock, `glass/`) ships in the bulwark repo — glass vs house, separate privilege/state/units

## Troubleshooting

| Symptom | Fix |
|---------|-----|
| `engine not built yet` | `cd ~/… && ./build.sh install` |
| Wrong binary | `export NAME_BIN=/path/to/binary` or reinstall |
| Command missing | Ensure `~/bin` is on `PATH`; re-run `~/faeos/install.sh` |
| Arch mismatch | Expected — rebuild on the target machine (no prebuilt ELFs) |
| Bulwark CARE / door open | Raise Aegis (above); install alone is not enough |

## What never goes in git

- `target/`
- Prebuilt ELF under `bin/`
- `*.gba`, `*.sav`, GGUF models, secrets (`netherweave.env`, `auth.json`, …)
