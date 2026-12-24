# AfxHookSource2.dll with mirv_pov

The CS2 hook of HLAE (https://github.com/advancedfx/advancedfx, MIT license, see LICENSE-HLAE.txt),
built from tag v2.193.2 with the `mirv_pov` commits of advancedfx/advancedfx#1174 applied on top.
Used only by the "As in game" HUD mode (core/src/rec/pov.rs); the user's own HLAE install is left as is.
Pinned in `assets/PINS.json` (SHA-256 `3f4bbbefcfb429608bf4fcaebd1e890a0ceb3833c202faf425078567db0f9a10`); the
sidecar packages this file as `pov/AfxHookSource2.dll` next to the executable and never downloads it.
At runtime `core/src/rec/pov.rs` verifies the file's SHA-256 against that embedded pin in
`available()`/`status()`/`prepare()`: a missing or mismatched hook is reported unavailable (with a
warning in status) and `hud: "game"` falls back to `full` HUD with a `record.warning` instead of
loading an unverified DLL.

clipforge-parts.patch:
- adds `mirv_pov_parts <mask>` (which parts `mirv_pov true` turns on; the TeamHealth hooks are split
  into bits 1024/2048/4096/8192), all on by default;
- bit 16384 of `mirv_pov_parts`: every frame mirv_pov sets `tv_listen_voice_indices` to the watched
  player's team. FragLight turns this bit off, so the voice chat chosen in the app (enemies, all, none)
  is what you hear;
- fixes the enemy-health filter of the top team bar on CS2 1.42: the TeamCounter builder asks the
  visibility flag five times, and forcing the 5th one false sends it down the "does the local player
  see this one" path, which in a demo crashes the game with "OnPreDataUpdate: missing ent 1". Only the
  first four are forced now; they alone hide enemy health, money and equipment.

Sound circles, flash HUD, radar bomb icon, voice HUD and scoreboard sync find no patterns on CS2 1.42
and stay inactive. Player HUD, radar, team bar, TeamID and hit sounds work, including demo_gototick
back and forth and demo_timescale 4.

Rebuild:

```
git clone -b v2.193.2 --recurse-submodules https://github.com/advancedfx/advancedfx.git hlae
cd hlae
git fetch origin pull/1174/head:pov
git cherry-pick $(git merge-base pov HEAD)..pov   # AfxHookSource2/CMakeLists.txt: keep both file lists
git apply --ignore-whitespace path/to/clipforge-parts.patch
cmake --preset x64-release
cmake --build --preset x64-release --target AfxHookSource2
```
