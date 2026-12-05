# CooP Sekiro — internet & LAN build (`1.3.6-wolf-preview.9-net.2`)

Online co-op for **Sekiro: Shadows Die Twice v1.06** without any Steam service: players
connect to each other directly, over the internet or on the same network. Built on
[CooP Sekiro](https://github.com/rakshit1862005/sekiro-seamless-coop) by xCløuD, forked
from *Sekiro Together* by Tihvert (MIT).

Download: [`coop-sekiro-v1.3.6-wolf-preview.9-net.2.zip`](coop-sekiro-v1.3.6-wolf-preview.9-net.2.zip)
(SHA-256 `683f8c201aad2c3912f06ffcde71cca395ab7c3977d1c706f8db1883edb52b66`)

> Beta. Back up your saves first. Only play with people you trust: the password is the only
> thing that keeps strangers out.

## What this build changes

- **No Steam service at all.** No Steam lobbies, invites, relay or names. (The Steam client
  must still be running in the background, only because Sekiro itself will not start
  without it.)
- **Two connection modes** (`transport` in the settings file):
  - `udp` (default): over the internet, or over a VPN.
  - `lan`: same network. The joiner's Kindred Charm finds the host by itself, there is
    nothing to type, and nothing is sent to the internet.
- **Internet without port forwarding:** the host's join code comes from STUN, routers
  without UPnP or behind carrier-grade NAT are detected, and hole punching is available
  (`udp_punch_peers`).
- **Lower latency on a LAN:** the network adds about 1 ms. The other player's character is
  driven by their own game packets with no buffer, and in LAN mode the mod shortens its
  fallback smoothing (33 / 50 ms) and raises the snapshot rates for 3+ players. 1 MiB socket
  buffers in every mode.
- **Sekiro Online kept out automatically:** if the game folder has the *Sekiro Online*
  `dinput8.dll`, the launcher sets it aside for a few seconds while co-op starts and puts it
  back, so normal launches keep it.

## Loot: everyone gets their own copy

Nothing is split between players and nothing is taken from anyone:

| What | Who gets it |
|---|---|
| Enemy drops, experience, sen | every player, their own copy (`share_loot`, `share_exp`) |
| Boss rewards (Memories, Prayer Beads...) | every player, their own copy (`boss_reward`) |
| Key items from NPCs / events (Healing Gourd, Mortal Blade, esoteric texts, prosthetic tools, Gourd Seeds...) | every player, their own copy (`share_key_items`) |
| Map treasure / pickups | per player: everyone picks up their own in their world |
| An item a player drops for another (player-to-player drop) | whoever picks it up (a gift) |

All of these are on by default.

## Requirements

- Sekiro **v1.06** (the same `sekiro.exe` build on every PC) and **this exact mod build** on
  every PC (the mod warns about a version mismatch).
- Windows (Linux / Steam Deck with Proton: see `HOW-TO-PLAY.txt` in the zip).
- The Steam client running (for the game itself).

## Install

1. Extract the zip into the Sekiro game folder, so that `coop_sekiro_launcher.exe` and the
   `CoopSekiro` folder sit **next to `sekiro.exe`**.
2. Do **not** delete `dinput8.dll`, `steam_api64.dll`, `steam_api64_o.dll` or
   `cream_api.ini`. (Another `dinput8.dll` mod than Sekiro Online is left in place and may
   conflict; remove it yourself if co-op crashes.)
3. Open `CoopSekiro\sekiro_coop_settings.ini` and set, on every PC:
   ```ini
   password = <the same long random password for everyone>
   player_name = YourName
   ```
   and, under `[ADVANCED]`, the same `transport` for everyone (`udp` or `lan`).
4. Start co-op with **`coop_sekiro_launcher.exe`** (starting Sekiro normally gives the
   unmodded game). Co-op uses its own save (`S0000.co2`); your normal save is not touched.
5. When Windows Firewall asks about Sekiro, click **Allow**. For LAN play the network should
   be set to **Private** in Windows (Settings > Network & internet > your network).

## Play

After the intro, rest at the Dilapidated Temple idol to receive the co-op items:

- **Kindred Bell**: open your world (host)
- **Kindred Charm**: join a world
- **Severed Thread**: leave co-op (joiners first, host last)

The top-left status line shows what is happening (join codes, searches, warnings).

### Same network (`transport = lan`)

1. Host rings the Kindred Bell: `LAN host on 192.168.x.x port 28100 - waiting; ...`
2. Joiner uses the Kindred Charm: it finds the host by itself, nothing to type.

Not found? Same password and `transport = lan` on both; the Windows network set to Private
and Sekiro allowed in the firewall; no guest Wi-Fi / "AP isolation". Fallback: type the
host's LAN address (from its status line) into `udp_host_address`.

### Internet (`transport = udp`, default)

Try in this order:

1. **Virtual LAN** (most reliable): everyone installs the same free VPN (Tailscale, ZeroTier
   or Radmin VPN); joiners put the host's VPN IP in `udp_host_address`.
2. **Open port on the host**: the host rings the Bell; with UPnP the status line shows
   `UDP host, join code A.B.C.D:28100` (also in `CoopSekiro\udp_join_code.txt`). Joiners put
   it in `udp_host_address` and use the Charm. Without UPnP, forward UDP 28100 to the host PC.
3. **Hole punching** (no VPN, no port forwarding): the joiner uses the Charm with the host's
   code and reads its own code from the status line (`Your code ...`, also in
   `CoopSekiro\my_udp_code.txt`); the host adds it to `udp_punch_peers` (applies within 2 s).
   Does not work when a status line says **strict NAT**: use 1, or 2 with the strict-NAT player
   joining.

Full details: `UDP-GUIDE.txt` and `HOW-TO-PLAY.txt` in the zip.

## Troubleshooting

- Log: `%LOCALAPPDATA%\sekiro-coop\log.txt`. Press **F11** right when something goes wrong
  to mark the log.
- "Set a password ... first": `password` is empty or differs between PCs.
- The game closes right away: the Steam client is not running.
- The launcher says both `dinput8.dll` and `dinput8.dll.coop-disabled` exist: keep only one.

## Building from source

Windows, Rust stable, Visual Studio 2022 Build Tools (C++ and the Windows SDK). The source is
on this branch: `build-local.cmd` builds the public DLL (no test HTTP port) and the launcher,
`test-local.cmd` runs the unit tests, `test-live-lan.cmd` / `test-live-stun.cmd` are live
checks on your own PC.

## Status

Verified: all unit tests (network, launcher, mod), a host/joiner session through the NAT and
LAN layers on one PC, a live LAN broadcast and a live STUN query, and the game starting with
every hook installed in both modes. Not yet verified: play between two PCs.

Licenses: MIT (see `LICENSE`); `vendor/sekiro` keeps its own license (MIT NON-AI OR Apache
NON-AI, copies in the zip's `CoopSekiro\licenses`).
