# Seamless co-op requirements

Windows preview 1.3.6-wolf-preview.9 · 5 December 2026 · 84 functional requirements. 2 verified, 60 partial and 22 open.

Only verified requirements are crossed out. Partial means there is an implementation or a relevant test, with the remaining work named in the same row. Open means the requested behavior still needs implementation or direct evidence. A solo Wolf Pack run tests actors on one game instance. A UDP test can prove message delivery. Campaign acceptance requires independently controlled game instances.

The second list changes the player limit to a configurable capacity. Six is the current implementation ceiling. Four remains a required campaign test size. The recommended default and supported ceiling will come from the stress runs.

## 1. Session and networking

| ID | Requirement | Status and evidence |
| --- | --- | --- |
| FR-1.1 | The host sets a maximum player count in session settings. The code has no fixed limit, and the recommended default and ceiling come from stress testing. Guests can join by Steam invite or shared password. | **Partial**. Host size, Steam invites and password sessions exist. Peer slots, wire masks, lobby capacity and actors still stop at six. No measured default or ceiling. [peers.rs](../crates/coop-dll/src/peers.rs) |
| FR-1.2 | Connections use P2P or relay with NAT traversal, so nobody needs port forwarding. | **Partial**. Steam transport has relay support. Direct UDP may need a forwarded port or a virtual LAN. Qualify relay across two restrictive home networks. [steam.rs](../crates/coop-dll/src/steam.rs) |
| FR-1.3 | A handshake checks game version, mod version and config checksum. Mismatched clients are rejected with a clear message. | **Partial**. The launcher checks the local executable and the protocol rejects incompatible wire versions. The session doctor reports build and settings differences. Enforce a shared game, mod and gameplay-config fingerprint before admission. [doctor.rs](../crates/coop-dll/src/doctor.rs) |
| FR-1.4 | Players can join and leave at any time, except during forced cutscenes and boss intros, where the join is queued. | **Partial**. Joins, quits and cutscene-aware warps exist. Implement and test queued admission during forced scenes and boss intros. [cutscene.rs](../crates/coop-dll/src/cutscene.rs) |
| FR-1.5 | A dropped player can reconnect within a grace period and keep their state. | **Partial**. Identity, link epochs and a reconnect grace path exist. Verify character, position, reward and spectator state across an actual disconnect. [join.rs](../crates/coop-dll/src/join.rs) |
| FR-1.6 | If the host drops, the session ends cleanly and guests return to their own save without corruption. Host migration is a stretch goal. | **Partial**. Host closure ends the session. Own-world restore, backup and merge paths exist. Exercise host crash during writes and verify both saves on restart. [ownworld.rs](../crates/coop-dll/src/ownworld.rs) |
| FR-1.7 | The host is authoritative for AI and world state. Clients send inputs and actions, with interpolation and prediction to stay playable at roughly 150 ms or more. | **Partial**. The host sequences world flags. Transforms interpolate, and native enemies can delegate ownership to a guest. Agree on combat authority and measure prediction, correction and deflects at 150 ms RTT. [netai.rs](../crates/coop-dll/src/netai.rs) |
| FR-1.8 | The host can kick players, lock the session and see each player's ping. | **Partial**. Per-peer RTT is tracked. A host-facing kick, lock and per-player ping workflow still needs implementation or demonstration. [net.rs](../crates/coop-dll/src/net.rs) |
| FR-1.9 | ~~The topology is a star through the host or a relay, not a full mesh, because mesh connections grow with the square of the player count.~~ | **Verified**. Host and two independent UDP guests exchange routed state through the host. Tests cover relayed events, source identity and loss on both hops. [session.rs](../crates/coop-net/src/session.rs) |
| FR-1.10 | Interest management: each client only receives updates for entities within a relevance radius, with delta compression and a lower update rate for distant players. | **Partial**. Snapshot relay throttling and enemy distance filtering exist. Add per-recipient relevance, entity deltas and a far-player rate, then measure bytes per peer. [enemies.rs](../crates/coop-dll/src/enemies.rs) |
| FR-1.11 | Join throttling and a join queue handle many players arriving at once. | **Open**. A full session refuses a join. Implement a bounded queue with fair admission, retry spacing, cancellation and burst tests. [session.rs](../crates/coop-net/src/session.rs) |

## 2. Player representation

| ID | Requirement | Status and evidence |
| --- | --- | --- |
| FR-2.1 | Remote players are full player entities with synced position, animation, hit reactions, death and resurrection animations. | **Partial**. Native Wolves animate, target and trade hits in Wolf Pack. Verify remote reaction, resurrection and death animations between independently controlled PCs. [native.rs](../crates/coop-dll/src/native.rs) |
| FR-2.2 | Equipped weapon and prosthetic tool, plus visible effects such as firecrackers and the loaded axe, are synced. | **Partial**. Raw player updates and prosthetic effect replication exist. Check each equipped tool and effect from a second viewpoint. [artfx.rs](../crates/coop-dll/src/artfx.rs) |
| FR-2.3 | Player colors are generated automatically beyond a fixed palette, so no two nearby players look identical. Each Wolf also has a distinct tint or outline and a name tag. | **Partial**. Slot colors match the outline and HUD for the supported slots. Generate colors beyond the palette and keep identity across reassigned slots. [wolf_appearance.rs](../crates/coop-dll/src/wolf_appearance.rs) |
| FR-2.4 | If the engine's player-entity slots run out, extra players fall back to lower-fidelity representations. They are never silently dropped. | **Open**. Handle actor exhaustion explicitly, with a lower-detail Wolf or a visible fallback. Verify that every admitted player remains represented. [native.rs](../crates/coop-dll/src/native.rs) |

## 3. World and progression sync

| ID | Requirement | Status and evidence |
| --- | --- | --- |
| FR-3.1 | Event flags are synced host-authoritatively. These cover boss defeats, NPC states, gates, shortcuts, Sculptor's Idol activation and scripted triggers. | **Partial**. The host orders shared flag changes. Gates, idols, boss and quest flags have dedicated logic. Compare both saves through competing NPC choices, boss kills and scripted warps. [world.rs](../crates/coop-dll/src/world.rs) |
| FR-3.2 | A late joiner receives a full snapshot of world flags on entry. | **Partial**. Preview 9 gates the guest on host flag records, story phase, matching layout and a saved backup. A host sequence number filters delayed flag updates already covered by the snapshot. A three-session UDP test delivers the checkpoint only to the new guest. Test saves at different stages on separate PCs, including a flag changing during transfer. [world.rs](../crates/coop-dll/src/world.rs) |
| FR-3.3 | Character progression stays per player: skills, Combat Arts, Prayer Beads, Gourd Seeds, Memories, Sen, XP and inventory. | **Partial**. Per-player flag exclusions protect many skills and pickups. Some scripted item rewards are shared. Compare all listed progression fields before joining, after a reward and on leaving. [keyitems.rs](../crates/coop-dll/src/keyitems.rs) |
| FR-3.4 | Boss and mini-boss rewards go to every player present, no matter who landed the final blow. | **Partial**. Reward forwarding, deduplication and reconnect reconciliation exist. Verify every boss and miniboss with a guest final blow and a spectating recipient. [bossrules.rs](../crates/coop-dll/src/bossrules.rs) |
| FR-3.5 | Guests keep a separate co-op save for each host world, so their own single-player saves can't be damaged. Decide early whether guests can optionally carry the host's progress back to their own campaign. | **Partial**. Co-op uses a separate save extension. The current guest journal follows the local save slot and existing logic can merge or mirror shared progress. Persistent worlds keyed by host and an explicit carry-back policy remain open. [ownworld.rs](../crates/coop-dll/src/ownworld.rs) |

## 4. Enemies and AI

| ID | Requirement | Status and evidence |
| --- | --- | --- |
| FR-4.1 | The host runs all AI, with multi-target aggro and target switching. | **Partial**. A guard targeted a local echo. Native AI ownership can pass to a guest, including while the host spectates. Qualify host authority and target switching on two PCs. [nsession.rs](../crates/coop-dll/src/nsession.rs) |
| FR-4.2 | AI target selection is O(N) and evaluates only the nearest K candidates. Stealth detection considers the whole party and any player can perform a stealth deathblow. | **Partial**. Nearby-peer activation and stealth ownership exist. Prove nearest-K selection with linear candidate scanning and test simultaneous stealth approaches and deathblows. [activation.rs](../crates/coop-dll/src/activation.rs) |
| FR-4.3 | Vitality, Posture and deathblow-marker state are shared. Any player can break Posture or land the deathblow. | **Partial**. HP, posture and remaining lives have sync paths. Verify that a simultaneous break or finishing blow consumes exactly one marker on all PCs. [livesync.rs](../crates/coop-dll/src/livesync.rs) |
| FR-4.4 | Status effects such as poison, burn, terror and shock are synced. | **Open**. Qualify poison, burn, terror and shock per target. Existing visual effects and HP updates do not establish shared buildup, application or expiry. [artfx.rs](../crates/coop-dll/src/artfx.rs) |
| FR-4.5 | Perilous attack warnings and the resulting Mikiri, deflect and jump-counter windows are synced per target and visible to everyone. | **Open**. Implement or demonstrate target-aware perilous warnings and Mikiri, deflect and jump-counter timing for both the target and observers. [posture.rs](../crates/coop-dll/src/posture.rs) |
| FR-4.6 | Scaling uses a configurable curve over any player count, with a maximum multiplier so a boss doesn't become unkillable at high counts. Apply the curve to enemy HP, Posture and damage, with configurable presets. | **Partial**. Host HP and posture settings and a count curve exist. Scaling reads the six-player ceiling. Add damage presets and a configurable maximum multiplier independent of population. [scaling.rs](../crates/coop-dll/src/scaling.rs) |
| FR-4.7 | Enemies near any player stay active, even when players are far apart. | **Partial**. Nearby players can keep loaded enemies active in the same block. Independently streamed regions and areas with the host absent need coverage. [activation.rs](../crates/coop-dll/src/activation.rs) |
| FR-4.8 | Enemy respawn rules match vanilla, triggered by a group rest. | **Partial**. Group rest and protections against stale enemy deaths exist. Verify ordinary enemies return once and defeated bosses stay dead on every PC. [restsync.rs](../crates/coop-dll/src/restsync.rs) |

## 5. Combat mechanics

| ID | Requirement | Status and evidence |
| --- | --- | --- |
| FR-5.1 | Hit detection has a defined authority model, such as client-reported hits validated by the host. | **Partial**. Guest damage reports and host-side application exist. Document native ownership exceptions, validate hit plausibility and check duplicate hits across ownership transfers. [enemies.rs](../crates/coop-dll/src/enemies.rs) |
| FR-5.2 | Parry and deflect timing must remain playable under latency, using lag compensation or tuned windows. This is the biggest feel risk in Sekiro. | **Open**. Measure actual deflect success and feedback at local latency and 150 ms RTT with jitter. Tune only after collecting per-side timings. [posture.rs](../crates/coop-dll/src/posture.rs) |
| FR-5.3 | Prosthetic tools, projectiles, Spirit Emblems, Divine Confetti and consumable effects are synced. | **Partial**. Tool bullet effects can replicate. Verify projectiles, Spirit Emblem spending, Divine Confetti duration and consumables independently for users and observers. [artfx.rs](../crates/coop-dll/src/artfx.rs) |
| FR-5.4 | Grappling hook, climbing, shinobi traversal and ledge mechanics work for all players. | **Partial**. Remote transforms and animations follow traversal. Test grappling, climbing, hangs, drops and a load boundary from both viewpoints. [motion.rs](../crates/coop-dll/src/motion.rs) |
| FR-5.5 | Enemy grabs on a player must not desync or soft-lock the others. | **Open**. Test a grab on a guest, disconnect or die mid-grab, and verify that control and boss targeting recover for everyone. [nsession.rs](../crates/coop-dll/src/nsession.rs) |
| FR-5.6 | Friendly fire is off by default. | **Open**. Verify friendly fire is off on a fresh installation for swords, projectiles and area effects. A Wolf striking an enemy does not exercise this rule. |

## 6. Death, resurrection and failure

| ID | Requirement | Status and evidence |
| --- | --- | --- |
| FR-6.1 | Resurrective Power and Unseen Aid work per player. | **Partial**. Resurrection nodes stay personal. Shared deathblows can optionally clear the resurrection lock. Verify independent nodes and Unseen Aid with different player states. [resurrect.rs](../crates/coop-dll/src/resurrect.rs) |
| FR-6.2 | The death penalty (Sen and XP loss) applies per player and can be toggled. | **Partial**. Optional personal death debuffs exist. Verify native Sen and XP loss and expose the requested switch for those two losses. [debuff.rs](../crates/coop-dll/src/debuff.rs) |
| FR-6.3 | A player who is out of resurrections becomes a spectator. They can be revived by a teammate or at the next rest. | **Partial**. Boss death can enter spectate until victory or a party wipe. Teammate revival and a rest-based release outside boss combat remain open. [bossrules.rs](../crates/coop-dll/src/bossrules.rs) |
| FR-6.4 | If everyone is dead, the whole group respawns at the last Sculptor's Idol with vanilla reset rules. | **Partial**. Wipe handling and personal return paths exist. Verify all-down timing, idol selection and exactly one enemy reset with different last idols. [bossrules.rs](../crates/coop-dll/src/bossrules.rs) |
| FR-6.5 | Dragonrot progression and its effects on NPCs follow a single, documented model, either per player or host world. | **Partial**. The documented policy makes Dragonrot personal and excludes cure flags from sync. Verify divergent NPC illness and cure on two saves. [world.rs](../crates/coop-dll/src/world.rs) |
| FR-6.6 | If the host dies, the world continues without a soft-lock. | **Partial**. A living guest can continue a fight while the host spectates. UDP exercises state exchange. Complete a live host-first death, boss win and independent return. [spectate_cam.rs](../crates/coop-dll/src/spectate_cam.rs) |

## 7. Bosses and scripted sequences

| ID | Requirement | Status and evidence |
| --- | --- | --- |
| FR-7.1 | Every mandatory boss and mini-boss works with 2 to 4 players, including Genichiro, Lady Butterfly, Guardian Ape, Great Shinobi Owl, Corrupted Monk, Divine Dragon and Isshin. The same goes for all optional bosses. | **Partial**. Boss-specific gates, life tracking and reward paths exist. Record every mandatory and optional boss and miniboss by party size, starting with the tutorial and Genichiro. [bosses.rs](../crates/coop-dll/src/bosses.rs) |
| FR-7.2 | Boss arenas assign warp-in slots in a ring or grid, so N players never spawn inside each other or outside the walls. Any player can trigger the encounter. Teammates outside the radius warp in or receive a prompt. | **Partial**. Boss detection and join gating exist. Implement or demonstrate any-player initiation, distant-player admission and tested arena layouts with safe landing positions at each supported count. [bossgate.rs](../crates/coop-dll/src/bossgate.rs) |
| FR-7.3 | Phase transitions are driven by shared boss HP. Scripted transition events run once and apply to all players. | **Partial**. HP, remaining bars and boss state replicate. Validate one transition for concurrent finishers and any scripted phase with multiple actors. [persist.rs](../crates/coop-dll/src/persist.rs) |
| FR-7.4 | Cutscene skip, rest and fast-travel votes use majority or host-decides, with a timeout so one AFK player can't block everyone. Cutscenes start together and all players return to consistent positions afterwards. | **Partial**. Scene state, return-position recovery and preview Wolf staging exist. Synchronized starts, vote policy, timeout and settlement across real PCs remain open. [cutscene.rs](../crates/coop-dll/src/cutscene.rs) |
| FR-7.5 | Scripted warps, forced movement and arena lock-ins apply to all 4 players. | **Partial**. Tutorial transfer and personal-respawn rules have local evidence. Qualify each scripted movement and lock-in with independent clients, including a slow loader. [join.rs](../crates/coop-dll/src/join.rs) |
| FR-7.6 | Duel-style fights, such as the final Isshin fight, are adapted so co-op doesn't break the script. | **Open**. Qualify duel scripts with a second controller, beginning with Genichiro and final Isshin. Exercise host-first death and a spectator through each transition. [bossrules.rs](../crates/coop-dll/src/bossrules.rs) |
| FR-7.7 | All four endings (Shura, Purification, Immortal Severance, Dragon's Return) are reachable, with the ending determined by the host's world flags. Credits and the New Game+ transition are handled for all players. | **Partial**. Ending and NG+ request flags stay local and the default blocks NG+ in co-op. Implement party-wide credits and transition handling, then qualify all four endings. [ngblock.rs](../crates/coop-dll/src/ngblock.rs) |

## 8. NPCs, dialogue and shops

| ID | Requirement | Status and evidence |
| --- | --- | --- |
| FR-8.1 | NPC state advances through host flags. Dialogue triggered by one player doesn't lock or break others. | **Partial**. Host-reviewed flag changes, NPC introduction ordering and dialogue locks exist. Test simultaneous conversations, branching decisions and a player leaving mid-dialogue. [talklock.rs](../crates/coop-dll/src/talklock.rs) |
| FR-8.2 | Shop purchases and gifts are per player. | **Partial**. Shop stock is protected per player. Scripted gifts may be forwarded. Verify scarce stock, per-user purchases and one grant per eligible player. [keyitems.rs](../crates/coop-dll/src/keyitems.rs) |
| FR-8.3 | Idol menus (skills, prosthetic upgrades, shop) are per player. | **Partial**. Local menus and protected skill or upgrade flags exist. Verify two simultaneous idol menu operations leave the other player's balance and purchases intact. [world.rs](../crates/coop-dll/src/world.rs) |
| FR-8.4 | Resting at an idol respawns enemies, so it needs a host-or-vote rule. | **Partial**. A rest by either player can trigger shared reset. Implement the selected host or voting rule, including timeout and combat restrictions. [restsync.rs](../crates/coop-dll/src/restsync.rs) |
| FR-8.5 | Group teleports spread players around the destination. Idol travel supports a group teleport or a prompt to follow. | **Partial**. Host idol travel and optional follow exist. Add explicit group consent and collision-safe arrival positions. Personal death returns must keep survivors where they are. [join.rs](../crates/coop-dll/src/join.rs) |

## 9. Items and loot

| ID | Requirement | Status and evidence |
| --- | --- | --- |
| FR-9.1 | World pickups and corpse or container loot are instanced per player, so one player taking an item doesn't remove it for others. | **Partial**. Item and shop flags receive per-player handling. Verify one pickup per player for a world drop, corpse and container across rest and reconnect. [world.rs](../crates/coop-dll/src/world.rs) |
| FR-9.2 | Gourd healing, Prayer Beads and key items are tracked per player. | **Partial**. Healing and inventory are local, while selected key-item grants can be shared. Test independent gourd use and counts for beads and quest items. [keyitems.rs](../crates/coop-dll/src/keyitems.rs) |
| FR-9.3 | Any item whose pickup flips a world flag also updates the host flag exactly once. | **Partial**. Item flag filtering, host sequencing and reward ledgers exist. Prove one shared consequence for simultaneous collection and replay after disconnect. [keyitems.rs](../crates/coop-dll/src/keyitems.rs) |

## 10. Seamless traversal

| ID | Requirement | Status and evidence |
| --- | --- | --- |
| FR-10.1 | Moving between maps or areas never ends or restarts the session. This is the core "seamless" requirement. | **Partial**. Networking continues while a client loads. Wolf Pack survived the tutorial transfer. A continuous two-PC route through every major region is outstanding. [puppet.rs](../crates/coop-dll/src/puppet.rs) |
| FR-10.2 | Loading transitions are handled per client. A player loading slowly must not desync the others. | **Partial**. Preview 9 gates initial admission while network processing continues. Repeated mid-session loads, ordered catch-up under loss and independent regions still need two-PC evidence. [world.rs](../crates/coop-dll/src/world.rs) |
| FR-10.3 | A regroup option teleports a player to the nearest teammate. | **Open**. Existing join and follow logic targets the host. Add a user-invoked regroup to the nearest eligible teammate. [join.rs](../crates/coop-dll/src/join.rs) |
| FR-10.4 | Players can be in different map regions at once without breaking AI or event streaming. | **Partial**. Snapshots identify blocks and actors can be hidden across regions. Qualify AI, shared events and safe return across regions loaded on only one machine. [activation.rs](../crates/coop-dll/src/activation.rs) |

## 11. UI and UX

| ID | Requirement | Status and evidence |
| --- | --- | --- |
| FR-11.1 | ~~Each teammate shows a name and HP bar. Posture is optional, since it matters a lot in Sekiro.~~ | **Verified**. The party HUD draws a name and HP bar per teammate. Wolf Pack exercises multiple independent health bars and unit tests cover the HP fraction and text. Posture is optional. [ui.rs](../crates/coop-dll/src/ui.rs) |
| FR-11.1a | At high counts the list collapses to a compact mode showing the nearest or most relevant players, with a way to cycle or expand it. | **Open**. Add compact party rows, relevance ordering and a way to cycle or expand. [ui.rs](../crates/coop-dll/src/ui.rs) |
| FR-11.2 | A session menu covers invite, kick, lock, difficulty scaling and friendly-fire toggles. | **Partial**. Session items and host scaling settings exist. Complete invite, kick, lock and friendly-fire controls in a discoverable session menu. [menu.rs](../crates/coop-dll/src/menu.rs) |
| FR-11.3 | There is no pause in co-op. Menus open live, and a clear indicator shows when a player is in a menu. | **Partial**. No-pause support exists and remote presentation knows about hidden states. Verify that menus stay live and show a distinct menu indicator. [nopause.rs](../crates/coop-dll/src/nopause.rs) |
| FR-11.4 | Map pings and a few quick gestures or emotes are available. | **Open**. Build map ping replication and quick gestures, then verify a receiver sees the sender and the intended location. |
| FR-11.5 | Errors such as version mismatch, connection loss and desync are shown in the UI, not silently. | **Partial**. Some rejections, disconnects and checkpoint failures show in-game notices. Verify coverage of desync, mixed builds and loss during loading. [dialog.rs](../crates/coop-dll/src/dialog.rs) |
| FR-11.6 | A horizontal compass bar sits at the top of the screen, with heading ticks and cardinal directions that follow the camera yaw every frame. | **Open**. Implement the top compass bar, ticks and cardinals driven by camera yaw. [ui.rs](../crates/coop-dll/src/ui.rs) |
| FR-11.7 | Each teammate gets a marker at their bearing, using the same color as their name tag, with a short name or initials and distance in meters. | **Open**. Project teammate bearings onto the compass using their HUD colors. Add short names and distances. [ui.rs](../crates/coop-dll/src/ui.rs) |
| FR-11.8 | Players outside the visible arc clamp to the bar edges with an arrow, so you always know which way to turn. Players directly behind you show on the edge. | **Open**. Add edge-clamping, turn arrows and a stable directly-behind tie break on the compass. Existing screen-edge nameplates are separate. [ui.rs](../crates/coop-dll/src/ui.rs) |
| FR-11.9 | An up or down glyph appears when a teammate is well above or below you. Sekiro is very vertical, with the grappling hook, rooftops and Ashina Castle. | **Open**. Add a height threshold and up or down glyph for vertically separated players. [ui.rs](../crates/coop-dll/src/ui.rs) |
| FR-11.10 | If a teammate is in a different map region, or the positions can't be compared, the marker is greyed and shows the area name instead of a bogus bearing. | **Open**. Show a grey region name for an incomparable position. Validate at a map transition so no false bearing appears. [ui.rs](../crates/coop-dll/src/ui.rs) |
| FR-11.11 | Marker states: normal, in combat, downed or dead, in a cutscene, loading, and disconnected or reconnecting. | **Open**. Map combat, downed or dead, cutscene, load and reconnect states to compass markers. Reuse existing party states where available. [ui.rs](../crates/coop-dll/src/ui.rs) |
| FR-11.12 | Overlapping markers merge into a cluster with a count badge. At high counts the bar shows only the nearest K players, plus anyone pinged, in combat or downed. | **Open**. Cluster overlapping compass markers and select the nearest K plus pinged, fighting or downed peers. [ui.rs](../crates/coop-dll/src/ui.rs) |
| FR-11.13 | The same bar can show other markers: map pings from FR-11.4, the active boss arena entrance, and a rally point. | **Open**. Feed replicated pings, arena entrances and the rally point into the same compass marker list. |
| FR-11.14 | Settings: on/off, hotkey toggle, opacity, scale, position, distance units, and which marker types appear. The bar hides during cutscenes and menus, and respects the game's HUD-off option. | **Open**. Add the requested user settings, hotkey, HUD visibility and menu or cutscene hiding for the compass. [settings.rs](../crates/coop-dll/src/settings.rs) |
| FR-11.15 | The overlay draws through the game's render pipeline. As far as I know, Sekiro uses DirectX 11, so this means hooking the swapchain present call. It must handle different resolutions, ultrawide and 4K, and never capture input or interfere with the boss bar or damage indicators. | **Partial**. The existing overlay uses the render pipeline. Validate the compass itself at 1080p, ultrawide and 4K, with input pass-through and a visible boss bar. [ui.rs](../crates/coop-dll/src/ui.rs) |
| FR-11.16 | Player positions must be converted from per-map local coordinates into a common world frame. Where maps aren't geometrically adjacent, FR-11.10 applies. | **Open**. Define verified shared frames for comparable regions. For unverified region pairs display only the area. [join.rs](../crates/coop-dll/src/join.rs) |
| FR-11.17 | Marker positions are interpolated from the synced transforms, so they move smoothly despite network jitter. | **Partial**. Remote transforms already interpolate. Connect that path to the compass and measure marker jitter and discontinuities on area changes. [net.rs](../crates/coop-dll/src/net.rs) |

## 12. Save integrity and compatibility

| ID | Requirement | Status and evidence |
| --- | --- | --- |
| FR-12.1 | The mod never writes to the vanilla single-player save in a way that could corrupt it, and it keeps automatic backups. | **Partial**. Vanilla and co-op save names are separated and backups exist. Preview 9 requires a successful pre-join journal write. Verify mid-write crash recovery and byte-identical vanilla saves across two machines. [savefile.rs](../crates/coop-dll/src/savefile.rs) |
| FR-12.2 | It targets the latest Sekiro patch and fails safely on version mismatch. | **Partial**. The launcher targets Windows 1.06 and checks the executable. Record compatibility and safe refusal for each supported build variant. [main.rs](../crates/coop-launcher/src/main.rs) |
| FR-12.3 | The mod is distributed as code only, with no game assets, and loads through a standard DLL loader. | **Partial**. Preview packages comprise code binaries, configuration, guides and licenses. The included launcher loads the DLL. Qualify the requested standard-loader route and audit future packages. [shipfiles.rs](../crates/coop-dll/src/shipfiles.rs) |

## 13. Security and abuse resistance

| ID | Requirement | Status and evidence |
| --- | --- | --- |
| FR-13.1 | All network packets are validated with bounds checks and rate limits. Malformed data must not crash the game or allow code execution. | **Partial**. The packet decoder enforces bounds and tests malformed inputs. Broader per-peer traffic budgets, adversarial load tests and crash isolation remain open. [protocol.rs](../crates/coop-net/src/protocol.rs) |
| FR-13.2 | Sessions are password-protected by default, and unsolicited joins are blocked. | **Partial**. Steam invites restrict admission. The default invite mode requires no password. Implement default password admission and test an unsolicited join. [steam.rs](../crates/coop-dll/src/steam.rs) |
| FR-13.3 | The host validates client-reported state such as HP, items and flags, to limit trivial cheating. | **Partial**. Some damage and flag decisions are host-validated. Establish authority and plausibility checks across client HP, inventory and flags. [enemies.rs](../crates/coop-dll/src/enemies.rs) |
| FR-13.4 | Per-connection rate limits and a host kick or ban list protect against abuse as the session grows. | **Open**. Add per-connection admission and message budgets plus host kick and ban controls with persistent identity. [session.rs](../crates/coop-net/src/session.rs) |

## 14. Non-functional requirements

| Requirement | Status and acceptance evidence needed |
| --- | --- |
| Home connections and small frame-time impact | Partial. Capture host upload, per-client bandwidth and frame-time percentiles at each party size. Compare to solo in the same area and encounter. |
| Crash logs and debug overlay, including desync and flag inspection | Partial. Crash breadcrumbs, an auditor and flag logs exist. Verify player-readable overlay diagnostics for each failure. [Auditor](../crates/coop-dll/src/audit.rs) |
| Windows and preferably Proton | Partial. The preview builds for Windows x64. Proton needs an installation, save, join, combat and reconnect run. [Linux notes](LINUX.md) |

## 15. Release acceptance

| Run | Required evidence | Status |
| --- | --- | --- |
| Campaign completion | Four players complete Shura, Purification, Immortal Severance and Dragon’s Return. Complete a campaign at the measured target default as well. Record build, roles, saves, ending and any reload needed to recover. | Open |
| Boss coverage | Beat every boss at least once with 2, 3 and 4 independently controlled players. Track optional bosses and minibosses alongside the mandatory encounters. | Open |
| Join and leave | Each major area and each boss, including queued intros and forced scenes. Check player location, boss bars, flags and rewards after re-entry. | Open |
| Disconnect matrix | Host loss, guest loss and reconnect during a boss, cutscene and load. Compare spectator state and character position on each machine. | Open |
| Crash mid-session | Use disposable co-op saves. Compare vanilla save hashes, reload the co-op journal and verify world progress, character inventory and rewards on both machines. | Open |
| Capacity | Stress 2, 4, 6, 8, 16 and upward while recording actor count, frame times, traffic, queue delays and failure mode. Counts above six depend on removing the current protocol and actor limits. | Open |

## Campaign decisions

| Topic | Current rule or decision still needed |
| --- | --- |
| Save ownership | The host supplies the campaign world and each player owns their character. Guest per-host saves and explicit carry-back consent remain outstanding. Preserve existing guest saves during any migration. |
| Authority | The host orders shared world flags. Settle how native AI ownership may transfer while the host spectates and which combat actions the host validates. |
| Cutscenes and scripted travel | Decide majority versus host decision, timeout behavior and when a late join may enter. Personal respawns preserve the location of living teammates. |
| Death and Dragonrot | Dragonrot is personal. In an active boss fight final death enters spectate until victory or a party wipe. A teammate resting or changing zones cannot release the spectator. Teammate revival and rest-based revival outside an encounter are pending. |
| Rest and fast travel | Existing group rest and optional host-follow need an explicit host or majority decision with a timeout. |
| Party size | Set a recommended default only after stress and campaign evidence. Native actor exhaustion requires visible fallback before advertising larger parties. |

## Implementation order

1. **Guest saves and reconnects.** Give each host campaign a stable identity, isolate each guest save by that identity, and exercise crash recovery and host switching before asking anyone to invest a full playthrough.
2. **One boss across two real PCs.** Qualify guest-first and host-first deaths, a phase transition, victory, wipe, rewards and rejoin. Repeat the same checks with the third player loading slowly. This supplies a repeatable acceptance test for later bosses.
3. **Seamless story travel.** Cover area changes, cutscenes, group rest and fast travel. Apply the location-preserving personal respawn rule at each transition.
4. **Finding the party.** Build the compass for the current party first. Verify bearings, vertical separation and different-map labels in Ashina Castle before adding clusters, pings and higher-count display modes.
5. **Larger parties.** Remove fixed assumptions in the protocol, actor allocation, AI targeting and UI together. Measure capacity and test the four endings at the selected default before making a campaign beta claim.

## First two-PC test for preview 9

1. Use the same preview on two Windows PCs, with world-on-join enabled and disposable co-op save slots. Record each character’s inventory and pick one shared shortcut that is open only on the host.
2. Join while the host is loading. Let at least 20 seconds pass if the environment permits it. The guest should wait for the host world, then see the host’s shortcut state and retain their own items. Check both logs for a single applied snapshot on the guest.
3. Reconnect while a host flag changes in transit. Verify the final value on both PCs. If sync is disabled only on the host, the guest should receive a cancellation notice and stay in their own world. Re-enable sync and verify a clean retry.
4. Beat one boss with the host spectating. Verify both machines agree on the final phase, reward and defeated state. Confirm the living guest stays where they fought. Reload both co-op saves and check again.

The dedicated server is deferred. PvP, invasions and public matchmaking are out of scope. Host migration is a stretch goal.
