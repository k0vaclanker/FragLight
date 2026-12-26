# fraglight-engine (recording sidecar)

Headless sidecar for the FragLight recording engine (Slice 1 of the DemoLab handoff contract).
It reuses `clipforge-core`'s existing `rec::render` engine without the iced UI.

## Build

```sh
cargo build --release -p fraglight-engine
```

The binary is `fraglight-engine` (`sidecar/src/main.rs`) and the package is a workspace member
(`sidecar/Cargo.toml`); the binary links `clipforge-core` on Windows and depends on `serde` and
`serde_json`. `sidecar/src/lib.rs` exposes the pure, core-independent modules (`protocol`,
`preset`, `planner`, `camera`) which only need `serde`/`serde_json`.

**Windows-build-only binary/workspace:** `clipforge-core` + the inherited app have unconditional
Windows imports (`windows_sys`), so the recording binary compiles, tests and runs on Windows;
`clipforge-core` is a `cfg(windows)` sidecar dependency and Ubuntu CI runs
`cargo fmt -p fraglight-engine -- --check` plus `cargo test -p fraglight-engine --lib` for the
pure sidecar library tests. Clippy, full workspace tests, the release sidecar build and the
Windows stdio smoke test run on `windows-latest`. Linux remains the development/validation host
for the pure sidecar tests and DemoLab's JS/fake-sidecar tests.

## Exported DemoLab contract and release artifacts

- `contracts/demolab-contract.json` is the machine-readable contract exported for DemoLab and other
  consumers: sidecar protocol/engine/version, `hello.features`, method and event names, preset effect
  and camera whitelists/enums/bounds, patched POV hook hash/layout and `scripts/hud.cjs` hash.
- `node scripts/check-contracts.cjs` (plus `node --test scripts/contracts.test.cjs`) validates that
  contract against the actual source constants, dispatch, README and engine-owned asset hashes. It runs
  in FragLight CI and in DemoLab's cross-repo pinned-checkout job so contract drift fails in the owning
  repo first.
- Tagged `v*` releases build `fraglight-engine-windows-x64.zip` (binary, `LICENSE`, `pov/`,
  `contracts/demolab-contract.json`, `assets/PINS.json`, `manifest.json`) plus `SHA256SUMS`,
  `fraglight-release-pin.json` and a GitHub OIDC attestation bundle. `workflow_dispatch` is a
  build-only dry run; pull requests/branches never publish. DemoLab pins the release tag/commit/asset
  SHA-256 and still supports building from the pinned source commit.

## No hidden network / pinned assets

The recording path (`record.start`, `record.cancel`, `shutdown`) **never** downloads, updates or
calls network code. It does not call `ensure_hlae`, `ensure_ffmpeg`, `ensure_reshade`, core's
asset module or any download helper, and the sidecar has no HTTP client dependency of its own
(`clipforge-core` owns the explicit asset download/verification code). Record requests carry
explicit paths:

- `hlae.exe` and `hlae.dir` (the folder is validated, and `ffmpeg/ffmpeg.ini` is written there as
  `[Ffmpeg]\r\nPath=<ffmpeg.path>\r\n` so core/HLAE find the supplied ffmpeg);
- `ffmpeg.path`;
- `cs2.dir` (`<dir>/game/bin/win64/cs2.exe`) and `csgoDir` (`<dir>/game/csgo` by default);
- `node.path` / `node.parserDir` are optional helpers for fix-demo/HUD scripts; missing Node or
  scripts are non-fatal (fix-demo warnings only) and basic POV rendering does not require Node.

The sidecar uses only the supplied paths. Demo paths inside `csgoDir` are passed relative to
`playdemo` (forward slashes, no `.dem`); demos outside are hardlinked (or copied) into
`csgoDir/demolab_tmp/<sanitized-name>-<fnv1a64>.dem` for the run and removed on the terminal event
(only files/links the sidecar created are removed).

Only the explicit `assets.check` / `assets.update` methods described below may use the network
(and `assets.status` is local-only). This is enforced by a static source test in `main.rs`: the
sidecar non-asset modules and core record-reachable modules (`render`, `pov`, `music`, `ffmpeg`,
`hlae`, `reshade`, etc.) contain no `ureq`/`reqwest`/`http(s)://`/`ensure_*`/`fetch`/`download`
tokens or `asset_net` calls; network code lives only in `core/src/rec/asset_net.rs` + explicit
`assets.rs`/sidecar `assets.rs`. The record start/cancel/shutdown code never references the asset
module. The guard also checks child processes in the record path isolate stdout from protocol stdout
(`quiet_status()` / piped or null stdio), never letting a child write to the sidecar's JSON stdout.

Fork network posture: the inherited upstream `BeanDx` self-updater is disabled (no update check or
self-install), and automatic HLAE/FFmpeg/ReShade download/ensure paths in core are disabled or
local-only. The inherited GUI is out of scope for this sidecar/fork slice; explicit `assets.*` is
the only sidecar network path.

## Explicit asset management (`assets.*`, Slice 5)

FragLight owns the verified download/extract/install mechanics because it owns recording; **DemoLab
is the single vetting authority**. DemoLab publishes the vetted external pins in
`vendor/recording-assets/PIN.json` and sends the exact `target`/`targets` with each explicit
`assets.check`/`assets.update` request. The sidecar has no floating upstream pin and never queries
GitHub/upstream "latest": `assets.check` compares the installed copy against the supplied target
locally (no network), and `assets.update` downloads only the supplied exact target URL after
validating the official upstream allowlist, size and SHA-256. `assets/PINS.json` keeps only
engine-owned metadata (patched `pov.sha256`, required layout/file expectations) — no external
version/URL pins.

The sidecar exposes three protocol methods (feature flag `assets` in `hello.features`):

| Method | Network | Params | Result |
| --- | --- | --- | --- |
| `assets.status` | never (local-only) | `{ assetsDir?, hlaeDir?, ffmpegPath? }` | structured status |
| `assets.check` | never (local-only) | `{ asset?: "hlae"\|"ffmpeg"\|"all", target?, targets?, assetsDir?, hlaeDir?, ffmpegPath? }` | per-asset `current/latest/updateAvailable/url/sha256/size/verifiedBy/error` |
| `assets.update` | yes (explicit user action) | `{ asset?: "hlae"\|"ffmpeg"\|"all", target?, targets?, assetsDir?, hlaeDir?, ffmpegPath?, force? }` | final status + `updated`/`skipped`/`failed`/`managed` |

**Target contract (strict curated):** `target` is one asset's vetted target (required for
`asset: "hlae"` / `"ffmpeg"`); `targets` is `{ hlae?, ffmpeg? }` (required with both entries for
`asset: "all"`, and may also address a single asset by key). Missing/malformed targets or a target
for the wrong asset fail as `invalid_request` — there is no built-in/floating fallback. Each target
carries:

```json
{
  "version": "v2.193.2",
  "url": "https://github.com/advancedfx/advancedfx/releases/download/v2.193.2/hlae_2_193_2.zip",
  "size": 9137061,
  "sha256": "44eec643c4abbe2965b17a0b5e0a9afce5cb77f437b1907a5dd359c021e0dd86",
  "platform": "win32",
  "files": ["HLAE.exe", "x64/AfxHookSource2.dll"]
}
```

FFmpeg targets also carry the FFmpeg-Builds archive/layout metadata: `archive`, `root`, `executable`
(`bin/ffmpeg.exe` for win32, `bin/ffmpeg` for linux) and `files` (must include the executable,
`LICENSE.txt` and the full required file list). The sidecar rejects non-official origins, sizes <= 0,
placeholder/invalid SHA-256 (must be 64 non-zero lowercase/uppercase hex normalized), platform
mismatches, unsafe/absolute/`..` paths and missing required layout files. Official prefixes:
HLAE `https://github.com/advancedfx/advancedfx/releases/download/`; FFmpeg
`https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/`. `releases/latest` and arbitrary
URLs are rejected.

Managed directories: `assetsDir` (if given) is the managed root, else the default
`%LOCALAPPDATA%/clipforge` (or `std::env::temp_dir()/clipforge` when `LOCALAPPDATA` is unavailable).
Managed layout:

- `<root>/hlae` — `HLAE.exe`, `x64/AfxHookSource2.dll`, `changelog.xml`, `clipforge_version.txt`
  (version tag written on install/update); managed HLAE also keeps `ffmpeg/bin` and
  `ffmpeg/ffmpeg.ini` when present (preserved across HLAE updates).
- `<root>/ffmpeg` — upstream FFmpeg-Builds layout: `bin/ffmpeg.exe` + DLLs + `LICENSE.txt`
  (Linux manifest asset: `bin/ffmpeg`), plus `clipforge_version.txt` with the target version.
  Legacy flattened `<root>/ffmpeg/ffmpeg.exe` is still detected when inspecting status.

`hlaeDir` / `ffmpegPath` are **inspection overrides** for status/check (and carried into the
returned status of update); `assets.update` always installs into the managed root
(`<assetsDir>/hlae`, `<assetsDir>/ffmpeg`).

Status shape (`assets.status`):

```json
{
  "assetsDir": "C:\\Users\\me\\AppData\\Local\\clipforge",
  "hlae": {
    "dir": "C:\\Users\\me\\AppData\\Local\\clipforge\\hlae",
    "path": "C:\\Users\\me\\AppData\\Local\\clipforge\\hlae\\HLAE.exe",
    "installed": true,
    "version": "v2.193.2",
    "source": "managed",
    "usable": true
  },
  "ffmpeg": {
    "path": "C:\\Users\\me\\AppData\\Local\\clipforge\\ffmpeg\\bin\\ffmpeg.exe",
    "installed": true,
    "version": "N-130505-g065ec55e1d",
    "source": "managed",
    "usable": true
  },
  "pov": {
    "available": true,
    "path": "C:\\Users\\me\\AppData\\Local\\clipforge\\pov\\AfxHookSource2.dll"
    // "warning": "..." only when a present hook fails the pinned SHA-256 check
  }
}
```

- `installed` means the executable exists; `usable` means executable/required files are present
  (`HLAE.exe` + hook for HLAE, the ffmpeg executable for FFmpeg). `version` comes from
  `clipforge_version.txt` (HLAE falls back to `changelog.xml`); missing metadata is `null`.
  `source` is `managed` (inside the managed root), `custom` (override outside it) or `unknown`
  (not installed). `path` is `null` when the executable is missing (except an explicit
  `ffmpegPath` override, which is reported as supplied).
- `pov` reports the patched `mirv_pov` hook availability from `pov/` next to the sidecar executable
  or the dev `res/pov` folder; it never downloads. The hook is shipped with the sidecar/FragLight
  repo (`res/pov/AfxHookSource2.dll`, pinned SHA-256 in `assets/PINS.json` and `res/pov/README.md`),
  not fetched from a third party. At runtime `status`/`prepare`/availability verify the file's
  SHA-256 against that pin: a missing or mismatched hook is unavailable (`available:false`) with an
  optional `warning` string in status and a `record.warning` + fallback from `hud:"game"` to
  `"full"` HUD instead of loading an unverified DLL.

Check shape (`assets.check`): `{ "hlae": { ... }, "ffmpeg": { ... } }` for `all`, or only the
requested key for a single asset. Each entry has `{ current, latest, updateAvailable, url,
sha256?, size?, verifiedBy?, error? }`.

- **Local-only comparison:** `latest` is the supplied target `version`; `updateAvailable` is true
  when the managed/install copy is missing/unusable or its version metadata differs from the
  target version (normalized for a `v` prefix/case); `url`/`sha256`/`size` echo the target; and
  `verifiedBy` is `"vetted_target"`. No GitHub/upstream latest lookup, no network, no floating URL.
  Target validation failures return `invalid_request`; a comparison entry would surface a local
  error in `error` instead of failing the other asset.

Update behavior (`assets.update`):

- **Busy guards:** while a recording run is active `assets.update` (and `assets.check`) return
  `code:"busy"`; a concurrent `assets.update` also returns `busy`. `record.start` returns `busy`
  while an asset update is in progress. `assets.status` remains local and allowed.
- **Non-blocking worker:** an accepted `assets.update` runs on a background worker thread so the
  stdin protocol loop stays responsive (`hello`/`status`/`shutdown` can be answered while a
  download/extract runs). `shutdown` or closing stdin ends the process and aborts an in-flight
  update (partial `<dir>.download` temp folders are cleaned at the start of the next update). The
  update response is emitted by the worker when finished (logged/progress events may precede it).
  Downloads use bounded timeouts (15 s connect / 60 s body read stall / 900 s global).
- Downloads only from the validated official target URL into a temporary sibling folder, checks
  exact archive size and SHA-256 before unpacking (mismatch deletes the temp copy and fails),
  unpacks, validates required files/executable (`HLAE.exe` + `x64/AfxHookSource2.dll`, optional
  changelog tag match against `target.version`; FFmpeg required file list from the target and
  `ffmpeg -version` works), writes `clipforge_version.txt` with `target.version`, then atomically
  swaps directories (`<dir>.old` backup, old copy restored on failure).
- HLAE update preserves the old copy's `ffmpeg/bin` and `ffmpeg/ffmpeg.ini`; FFmpeg lives in its
  own managed directory, so updating HLAE never drops managed FFmpeg. If HLAE is busy/locked (CS2
  running), the old copy stays untouched and the error says to close CS2. Updating to a newer
  HLAE/FFmpeg build is done by DemoLab bumping `vendor/recording-assets/PIN.json` and shipping a
  new app release; the sidecar never pulls upstream latest on its own. A CS2 update breaking HLAE
  is fixed by the maintainer bumping the DemoLab manifest and the friend clicking Update in
  DemoLab.
- Up-to-date assets are skipped unless `force: true`; the result is the final status plus
  `updated: ["hlae"|"ffmpeg"]`, `skipped: [...]`, optional `failed: [{ asset, error }]` and a
  `managed` summary of the managed paths. A single-asset failure or an `"all"` update where nothing
  succeeded returns `{ ok: false, error: { code: "asset_update_failed", message } }`; a partial
  `"all"` failure (for example HLAE updated, FFmpeg failed) returns `ok:true` with the successful
  asset in `updated`/`skipped` and the failed entry in `failed` (never losing progress), plus
  `assets.log` error lines. Per-asset swaps remain atomic (never a half-installed asset).
- Progress events are emitted live on stdout (protocol-only) during the update:
  `{"event":"assets.progress","params":{"asset":"hlae","step":"download","done":123,"total":456,"progress":0.27}}`
  (`done`/`total` bytes, `progress` clamped 0..1; steps include `check`, `download`, `verify`,
  `extract`, `verify_executable`, `install`, `complete`, `error`), plus optional
  `{"event":"assets.log","params":{"asset":"hlae","message":"..."}}`. These never interfere with
  `record.*` events or terminal record gating.

## Protocol v1

Protocol version stays `1`. `hello.features` lists, in order,
`["record","autoStart","pov-target","assets","effects.v2","camera.v2","hud.none"]`;
`effects.v2` gates the Slice 5 per-clip effects contract (`potato`, `motionBlur`, `viewmodelFov`
in `preset.effects` mapped to `Clip.fx`), `camera.v2` gates per-insert camera `speed` playback and
bounded multi-phase `camera.phases`, and `hud.none` gates the `hud:"none"` clean-plate mode, so
clients can reject presets that need these fields against an older sidecar. Existing feature tags
and their order are unchanged; new tags are appended.

Transport: newline-delimited UTF-8 JSON objects. Requests come from stdin; responses and async
events go to stdout. **Stdout is protocol-only**; logs/diagnostics go to stderr. Unknown methods
return an error. Requests have an `id`; responses echo it.

Requests:

```json
{"id":1,"method":"hello","params":{}}
{"id":2,"method":"record.start","params":{ "...RecordingRequest..." }}
{"id":3,"method":"record.cancel","params":{"runId":"r1"}}
{"id":4,"method":"assets.status","params":{"assetsDir":"..."}}
{"id":5,"method":"assets.check","params":{"asset":"all","targets":{"hlae":{"version":"v2.193.2","url":"...","size":9137061,"sha256":"..."},"ffmpeg":{"version":"N-130505-g065ec55e1d","url":"...","size":92959975,"sha256":"..."}}}}
{"id":6,"method":"assets.update","params":{"asset":"hlae","target":{"version":"v2.193.2","url":"...","size":9137061,"sha256":"..."}}}
{"id":7,"method":"shutdown","params":{}}
```

Responses:

```json
{"id":1,"ok":true,"result":{"protocol":1,"engine":"fraglight-sidecar","version":"0.28.0","features":["record","autoStart","pov-target","assets","effects.v2","camera.v2","hud.none"]}}
{"id":2,"ok":true,"result":{"runId":"r1"}}
{"id":2,"ok":false,"error":{"code":"invalid_request","message":"..."}}
```

Error codes: `invalid_json`, `invalid_request`, `unknown_method`, `busy`, `start_failed`,
`asset_update_failed`, `assets_failed`. `assets.update`/`assets.check` return `busy` during an
active recording / concurrent update; `record.start` returns `busy` during an active run or asset
update.

`record.start` validates the `RecordingRequest` schema and supplied paths, creates the work dir
(`workDir/parts` cleared for a fresh run), writes `hlae.dir/ffmpeg/ffmpeg.ini`, prepares demo links
and calls `clipforge_core::rec::render::start_render_json` directly (not `job::start`). It responds
`{ok:true, result:{runId}}` immediately and renders asynchronously. Only one run is active at a
time; a concurrent `record.start` returns `code:"busy"`.

Async events have no `id`:

```json
{"event":"record.log","params":{"runId":"r1","message":"render started: 3 clip(s)"}}
{"event":"record.progress","params":{"runId":"r1","step":"Recording 1/3: Round 7 (clip-a)","progress":0.42,"clipIndex":0}}
{"event":"record.warning","params":{"runId":"r1","message":"..."}}
{"event":"record.error","params":{"runId":"r1","message":"...","cancelled":false}}
{"event":"record.cancelled","params":{"runId":"r1","message":"render stopped"}}
{"event":"record.done","params":{"runId":"r1","clips":[{"jobId":"job-1","clipId":"clip-1","index":0,"file":"/abs/work/parts/part_00.mp4"}],"warnings":[]}}
```

- Progress is normalized from the core's 0..100 scale to 0..1 and includes `step` (synthetic
  clip label from the progress position) and `clipIndex` (request-flat clip index) as documented
  in DemoLab's contract. Backwards-compatible extra fields are additive; consumers may ignore
  `step`/`clipIndex` if they only use `progress`.
- Exactly one terminal event is emitted: `record.done`, `record.error` or `record.cancelled`.
  Events are never emitted after the terminal event; events produced during the synchronous start
  call are queued and flushed after the `record.start` response.
- `clips` is in flattened request job/clip order. Each clip's file is the engine's deterministic
  `parts/part_NN.mp4` output (same `part_file_name(index)` helper as core). The pass planner reorders
  recording takes but keeps each clip's request-flat index, so `file`/`index`/camera metadata stay
  associated with the requested clip. Each entry may also carry optional `pass` (recording pass id)
  and `splitReason` (`"overlap"` / `"lead-in"` when the clip starts a split pass). A missing expected
  output is reported as `file:null` with a warning entry (or `record.error` when no clip files exist).
- `record.cancel` is idempotent and best-effort: it marks the run cancelled, calls
  `render::cancel_render()` and closes CS2; the terminal event is `record.cancelled` (a core
  `render stopped` error while cancelling is mapped to `record.cancelled`). With no matching active
  run it returns `{ok:true, result:{cancelled:false}}` and emits no terminal event.
- `shutdown` (or closing stdin) stops an active render, closes CS2, removes sidecar-created temp demo
  links and exits. If a run was active it emits a terminal `record.cancelled`
  (`message:"shutdown requested"`) before exiting (gate ordering guarantees no late terminal
  event); with no active run it only replies `{ok:true}` and exits. During an in-flight
  `assets.update`, shutdown ends the process (aborting the worker).

## Request → engine job mapping (parity slice)

- Flattens jobs/clips in request order; maps player `accountId` (explicit, else
  `steamid - 76561197960265728` when valid), `name`, `round`, `startTick`/`endTick`, `slot` and
  `killTicks` (explicit or from `kills[].tick`). Each clip also carries optional `hits` (damage
  numbers), `hsTicks` (from `kills[].headshot`), `shotTicks` (edit-pack shake) and per-clip preset
  `fx` overrides; `ClipRef` indexes, result ordering and `parts/part_NN.mp4` association stay in
  request-flat order via the planner's explicit `partIndex` (see Slice 4C below).
- Engine options: `width`/`height`/`fps` from `hlae`; `fov` default 90; `hud` default `"full"`;
  `xray`; `hideDemoUi: true`; `blur:false`; `merge:false`; `keepParts:false`; `keepRaw` from
  `options.keepRaw`; `partsDir: workDir/parts`; `out: workDir`; `setupCommands`; `autoStart`
  default true; `startKey` default `"f10"`; `fixDemo: false` (the sidecar never runs `fixdemo.cjs`,
  so it cannot modify the user's original demo and does not require Node). Music/skins/ReShade/Pixel
  world are disabled; per-clip preset effects are applied through `Clip.fx` overrides (see below).
- **Tickrate contract:** `job.tickrate` may be omitted or `64`; non-64 values are rejected as
  `invalid_request` because core render timing and `scripts/hud.cjs` use a fixed 64-tick timebase
  (mixing camera's `job.tickrate` with core timing would silently produce wrong timing).
- Engine changes in core: `Job.autoStart` (skip F10 binding, `clipforge_arm.cfg` runs
  `clipforge_run`), `Job.setupCommands` applied to the startup cfg, `Job.fixDemo` default true for
  the GUI (sidecar sets false), POV targeting parity (`mirv_script_load "mirv_script_spec_lock.js"`
  in the per-demo cfg after the demo loads, `cf_<i>_pre` ~32 ticks before clip start:
  `mirv_script_spec_lock 0`, `spec_mode 2`, `spec_player <slot>`/`"<sanitized name>"`, lock when
  numeric, plus a harmless lock re-issue in `cf_<i>_s`; slots 1..=64 and slot 0 with non-empty
  sanitized name fallback). `Clip.fx` (`ClipFx`) holds optional per-clip overrides for
  `slowmo`, `damage`, `xray`, `hud`, `keys`, `replayMark`, `replayVoice`, `killFlash`, `flashColor`,
  `hsZoom`, `editFx`, `fov`, `potato`, `blur`, `blurSamples`, `blurShort` and `viewmodelFov`;
  missing fields inherit the job-wide value, so the desktop GUI keeps its exact old behavior and
  multi-clip jobs can mix presets per clip. Job-wide defaults stay `blur:false`,
  `blurSamples:3`, `blurShort:false`, `potato:false` and `vmFov:68`; requests without the new
  Slice 5 effects emit no new keys and keep the previous cfg/ffmpeg output byte-identical.
- `closeRunningCs2` (default `false`): when true the sidecar closes an existing CS2 before
  `start_render_json`; when false core returns a clear "CS2 is already running" error.
- **`keepRaw`:** when `options.keepRaw` is true the sidecar sets `job.keepRaw=true`; core moves each
  raw take folder (all recorded streams) to `workDir/raw/take_<partIndex:02>` deterministically
  instead of using the best-effort `workDir/.clipforge_last` cache / free-space deletion. A fresh
  run clears `workDir/raw` when `keepRaw` is enabled. When `keepRaw` is false raw takes follow the
  existing `.clipforge_last` cache behavior (kept only with sufficient free space). DemoLab owns
  final `workDir` cleanup and must preserve `workDir` when `keepRaw` is set. `node.path`/`parserDir`
  are passed to core only when usable; nothing is downloaded and `fixdemo.cjs` is skipped in the
  sidecar path.

## Clip presets (Slice 3B)

`clip.preset` is read as a declarative `{ id, version?, effects: { ... }, camera?: { ... } }`
document. Only the whitelisted `effects` bag is used here; `camera` is parsed separately (Slice 4B,
below) and never leaks into `effects`. Unknown keys, raw console commands and invalid values (wrong
types, non-whitelisted enums, non-integer or out-of-range `fov`, non-number `viewmodelFov`) are
stripped deterministically.
A missing/empty/unknown preset is `pov-only` and leaves the Slice 1 parity behavior untouched.
Effects are resolved per clip into `Clip.fx` overrides and per-clip `cine`/`tail`/`voice`
metadata, so clips with different presets can live in one job with deterministic
`parts/part_NN.mp4` ordering.

| Preset effect | Engine mapping (per clip) |
| --- | --- |
| `slowmo` | `clip.fx.slowmo`; records with `rec_mult` 3x frames and post slow-mo around `killTicks` in ffmpeg (final fps stays `hlae.fps`). |
| `damage` | `clip.fx.damage`; drawtext damage numbers from `clip.hits` (optional request `hits[]`). |
| `xray` | `clip.fx.xray`; `spec_show_xray` set at clip start / restored after inserts. |
| `hud` (`full|killfeed|match|game|none`) | `clip.fx.hud`; `cl_draw_only_deathnotices` per clip, `match` overlay frames, `game` toggles the patched `mirv_pov` hook per clip. `none` is the clean plate: maps `hud:"none"` to `Clip.clean`/`cl_drawhud 0`, skips HUD frames, and keeps the clean state across camera-insert restore cfgs; `keys` still works with the helper when requested. Core also treats a job-wide `hud:"none"` (or `options.hud:"none"`) as clean even without a per-clip `fx.hud` override. |
| `keys` | `clip.fx.keys`; key/speed overlay frames from `scripts/hud.cjs` into `workDir/.clipforge_tmp/<stamp>/hud_<i>`. |
| `camVictim` | Builds `clip.cine` victim-POV replays from `kills[]` (`victimSlot` preferred, sanitized victim display name fallback); sorted by kill tick. |
| `replayMark` | `clip.fx.replayMark`; viewfinder/REC/VICTIM POV overlay on replay segment. |
| `replayVoice` | `clip.fx.replayVoice`; keeps voice chat audible during the victim replay instead of muting/restoring it. |
| `voiceTail` | Per-clip `clip.tail` from optional `endsRound`/`respawn`/`nextStart`/`tailSecs` metadata; requires a non-`none` `voice` mode. |
| `killFlash`, `flashColor` (`pink|white|gold`) | `clip.fx.killFlash` + `clip.fx.flashColor` (defaults `pink` when flash is on); ffmpeg screen-glow flash on kills. |
| `hsZoom` | `clip.fx.hsZoom`; ffmpeg zoom on `clip.hsTicks` populated from `kills[].headshot`. |
| `editFx` | `clip.fx.editFx`; ffmpeg grade/glow/punch-in/glitch/bars (shot shake uses optional `shotTicks`). |
| `voice` (`none|all|team|enemy`) | Per-clip `clip.voice = [lo, hi]` 32-bit words (`all = -1,-1`; slots 1..32 go to `lo = tv_listen_voice_indices`, slots 33..64 go to `hi = tv_listen_voice_indices_h`; `team`/`enemy` use optional job `roster[]` slots/teams). |
| `fov` (integer 60..120) | `clip.fx.fov`; `mirv_fov` set at clip start (job `fov` remains the baseline). |
| `potato` (boolean) | `clip.fx.potato`; uses the existing core `POTATO_CMDS` at clip start and `POTATO_GRADE` before HUD. In mixed jobs the cvars are restored (`mat_fullbright 0`, `mat_disable_normal_mapping 0`, `r_texture_stream_mip_bias 0`, `sc_force_lod_level 0`) at a potato clip end and at the start of following non-potato clips; all-potato jobs keep the old cfg. |
| `motionBlur` (`off|smooth|cinematic`) | `off` → `clip.fx.blur=false`; `smooth` → `blur=true, blurSamples=3, blurShort=false`; `cinematic` → `blur=true, blurSamples=12, blurShort=true`. Core records the whole job at the largest required multiplier (`3`/`12`, capped by `MAX_REC_FPS=960` and combined with slow-mo/edit/insert needs) and applies `tmix` per clip before HUD; `blurShort` halves the window (180° shutter). Clips without the field inherit job defaults (`blur:false, blurSamples:3, blurShort:false`). |
| `viewmodelFov` (number 54..68) | `clip.fx.viewmodelFov`; JSON numbers are rounded to the nearest integer and clamped to `54..=68` (default `68` when absent; wrong types/invalid values are stripped). Core emits `viewmodel_fov` in the clip start cfg when any clip overrides it, restoring the job baseline (`68`) for clips without an override; default requests keep only the startup cfg baseline line. |

Slice 5 effects use only commands/filters already present in core (`POTATO_CMDS`, `POTATO_GRADE`,
`viewmodel_fov`, blur subframe capture + `tmix`) and need no new demo metadata, assets, hooks or
network access. They are all per clip (`Clip.fx` fallbacks to job defaults), so a job can mix
`potato`/normal, `off`/`smooth`/`cinematic` and different `viewmodelFov` values across clips. They
are advertised by the `effects.v2` feature tag; clients should check it during hello before
recording a preset that requests them.

### Prerequisites and limitations (warnings instead of silent wrong output)

- **`hud: "match"` and `keys`** need the optional Node/parser helper supplied via
  `node.path`/`node.parserDir` (`scripts/hud.cjs` + `@laihoe/demoparser2`). The sidecar renders the
  HUD/key frames before starting the engine. If the helper is missing, fails, or the clip lacks
  `player.steamid`, the clip falls back from `match` HUD to `full` HUD, keys are disabled, and a
  `record.warning` is emitted. POV-only clips never need Node.
- **`hud: "game"`** needs the patched HLAE hook with `mirv_pov` (`pov/AfxHookSource2.dll` next to the
  sidecar; dev builds also look in `res/pov`). There is no download/self-update path. Runtime
  availability/status/prepare verify the hook's SHA-256 against `assets/PINS.json`; a missing or
  mismatched hook warns (including the hash-check reason) and falls back to `full` HUD instead of
  silently rendering the wrong HUD or loading an unverified DLL. When present and verified,
  `pov::prepare` copies the hook and junctions resources into the local app-data copy as in the
  desktop app.
- **`hud: "none"` (clean plate)** needs no helper or hook; it maps to `Clip.clean`/`cl_drawhud 0`
  and skips HUD frames. Combined with `keys: true` it still needs the optional HUD/key helper: if
  that helper is unavailable/fails, existing fail-soft handling disables `keys` with a warning while
  the clip stays a clean plate (`hud:"none"` is never rewritten to `full`). It is advertised by the
  `hud.none` feature tag. `hud:"game"` hook fallback still degrades `game` to `full`, and `match`
  still degrades to `full` on helper failure; these existing paths are unchanged.
- **`camVictim`** emits replay metadata only from the request `kills[]`: `victimSlot` (1..=64) is
  preferred; if absent, the sanitized `victim` display name is used as a fallback (warned, because
  display-name targeting is fragile). If no kill has either, the replay is skipped with a warning.
- **`damage`** needs `hits[]` (tick/dmg/head) on the clip; otherwise the overlay is empty and a
  warning is emitted. **`hsZoom`** needs `kills[].headshot`; **`editFx`** works without metadata but
  the shot-shake part needs `shotTicks` (warned when absent).
- **`voice: "team"|"enemy"`** needs optional `job.roster[]` entries (`steamid`/`accountId`, `slot`,
  `team`); without a matching roster/team it warns and falls back to `none`. Slots 1..32 use the
  low 32-bit word (`tv_listen_voice_indices`), slots 33..64 the high word (`_h`), shifted as
  unsigned 32-bit values so slot 64 never emits a negative 64-bit value. `none`/`all` need no
  roster.
- **`voiceTail`** requires a non-`none` voice mode and clip round metadata (`endsRound: true`,
  `respawn`, optional `nextStart`/`tailSecs`); otherwise it warns and skips the reaction tail.
- `fixDemo: false` is always sent; the sidecar never runs `fixdemo.cjs`, never modifies the original
  demo, and the record path never calls network/download/update functions (only explicit
  `assets.update` with a supplied vetted target may network; `assets.check` is local-only).
  `-insecure` HLAE/CS2 injection is the expected recording setup, not a sidecar download.

## Camera presets (Slice 4B)

`clip.preset.camera` is a whitelisted, bounded, declarative camera bag alongside `effects` (it is
never parsed into `effects`, and raw XML/console commands in the request are ignored/stripped).
A missing/unknown camera mode resolves to POV-only parity: no `inserts` entry, no `camera`
metadata, no warning.

| Field | Values / bounds | Default |
| --- | --- | --- |
| `mode` | `orbit`, `pan`, `zoom`, `static`, `chase` | required; unknown => POV-only (`post-zoom` is deferred/not accepted) |
| `anchor` | `last-kill`, `victim-death`, `target-death`, `clip-end`, `round-end`, `respawn` | `last-kill` |
| `target` | `victim`, `killer`, `pov-player`, `world` | `victim` (`killer` for `chase`) |
| `startDelaySec` | clamped `0..1` | `0.15` |
| `durationSec` | clamped `0.4..3.0` | `1.4` |
| `distance` | clamped `40..250` | `140` |
| `height` | clamped `0..150` | `50` |
| `orbitDeg` | clamped `-180..180` | `120` |
| `yawOffsetDeg` | clamped `-90..90` | `0` |
| `panDeg` | clamped `30..180` | `90` |
| `fovStart` / `fovEnd` | clamped `40..110` | `90` / `70` |
| `easing` | `linear`, `ease-in`, `ease-out`, `ease-in-out` | `ease-out` |
| `speed` | clamped `0.25..1` (honored per insert in core playback) | `0.4` |
| `phases` | optional array of `1..=3` bounded camera bags (same fields/defaults/bounds above); capped at 3, invalid entries skipped with warnings | absent (legacy single phase) |
| `pushIn` | clamped `0.7..1` | `0.88` |

Enums are trimmed/lowercased; invalid enum values fall back to defaults (mode falls back to POV-only);
invalid number types fall back to defaults and numeric values are clamped. `post-zoom` is **not**
an accepted mode in this pass (post-zoom implementation is deferred): like any unknown mode it is
dropped and the clip records POV-only with no camera metadata and no warning; it is not advertised
in the accepted mode list.

### Multi-phase camera contract (`camera.phases`, Slice 6)

`clip.preset.camera` keeps the legacy single-phase bag exactly as before; absent `phases` produces
byte-identical job JSON/XML/metadata. When `phases` is present it must be a non-empty array of
`1..=3` phase objects, each parsed with the same bounded camera whitelist/defaults/bounds above
(each phase has its own `mode`, `anchor`, `target`, `startDelaySec`, `durationSec`, `speed`, etc.;
there is no inheritance from the top-level camera bag). Rules:

- Entries beyond 3 are ignored with `camera supports at most 3 phases...`; non-object entries and
  entries with missing/unknown `mode` are skipped with per-phase warnings; extra phases are bounded
  deterministically. If no entry is valid and the top-level camera bag itself has a valid `mode`,
  the planner falls back to that single bag with a warning; otherwise the camera resolves to
  POV-only.
- Each phase is planned independently against the same `cameraAnchors` (anchor resolution, window
  clamp, coverage and `gameTimeOffset` checks as single phase). A failed phase keeps its own
  `used:false/fallback:true/take:"pov"` metadata and phase-prefixed warning; other phases continue.
- Windows that overlap an earlier accepted phase window are skipped with a warning (phase order is
  priority); accepted inserts are emitted in deterministic `(kill, from, to)` order, each with its
  own generated XML and `speed`.
- Result `camera` metadata for explicit phases adds a `phases` array (per-phase metadata in request
  phase order) and keeps the legacy fields on the top level as a summary of the first accepted phase
  (or first fallback when none is usable); `planHash` is a deterministic combined hash over phase
  hashes/warnings. Single-phase metadata omits `phases` entirely.

### `clip.cameraAnchors` request schema

DemoLab sends this optional camelCase document only for clips whose camera preset needs world/player
data. It is validated fail-soft: bad/missing anchors, non-monotonic samples, missing target roles or
short windows warn and fall back to POV-only; they never fail the run.

```jsonc
{
  "version": 1,
  "anchor": {
    "killTick": 1200,
    "attackerSteamid": "76561198000000000",
    "victimSteamid": "76561198000000001",
    "attackerSlot": 3,
    "victimSlot": 5,
    "killIndex": 0
  },
  "round": { "startTick": 400, "freezeEndTick": 500, "endTick": 2600, "nextStartTick": 4000 },
  "gameTimeOffset": 10.0, // REQUIRED for camera planning; absent/null warns + falls back to POV
  "stepTicks": 2,
  "players": [
    {
      "steamid": "76561198000000002",
      "slot": 5,
      "role": "victim", // "pov" | "victim" | "killer"
      // [tick, x, y, z, yaw, pitch, alive, duck] — 2-tick cadence, strictly increasing ticks
      "samples": [[900, 100.0, 200.0, 0.0, 45.0, -5.0, true, 0.0]]
    }
  ],
  "geometryPath": "/optional/cached/awpy/de_dust2.mesh"
}
```

- `version` must be `1`; extra/unknown fields are tolerated; numeric values must be finite; `alive`
  accepts boolean or `0/1`; `duck` is clamped `0..1`; `stepTicks` is clamped to `1..64` (default 2)
  and must be positive. `round.nextStartTick` may be `null`/absent on the last round (anchors that
  need it warn/fallback).
- **`gameTimeOffset` is required for a usable camera plan:** it is `game_time(anchorTick) -
  anchorTick / tickrate`; when DemoLab omits it (or sends `null`) because the parser has no
  `game_time`, the planner fails soft to POV (`used:false`, `fallback:true`, `take:"pov"`, no
  insert) with a warning mentioning `gameTimeOffset` instead of silently treating it as `0.0`.
  DemoLab deliberately omits the field when unavailable and treats the POV fallback as expected
  (never mistime `mirv_campath` XML).
- Sample arrays use `yaw` then `pitch` order exactly as shown (not the `scene.cjs` frame order).
- `geometryPath` is only probed for presence/readability (read-only, local path, never downloaded).
  4B does **not** perform AWMH mesh collision/occlusion filtering yet; an unreadable path emits a
  warning and continues without collision checks, while a readable path sets `geometryUsed: true`.
  The sidecar never calls `scene3d::map_file`, Source2Viewer or any download helper.

### Planning, XML and insert mapping

`plan_clip_camera` (legacy single phase) and `plan_clip_camera_batch` (legacy single or bounded
`camera.phases`) are deterministic (no randomness/network):

- Anchor resolution: `last-kill`/`victim-death` use `anchor.killTick` (fallback: clip `killTicks` max);
  `target-death` uses the victim/killer/POV kill tick or, when `killTick` is absent, the target
  track's first alive→dead transition (for the victim role too); `clip-end` uses `clip.endTick`;
  `round-end` uses `round.endTick`; `respawn` uses `round.nextStartTick` (missing on last round =>
  warning + POV fallback).
- Window: `start = anchorTick + round(startDelaySec * tickrate)`,
  `end = min(start + round(durationSec * tickrate), nextStartTick - 8)` (for kill anchors also clamped
  to `clip.endTick`; clip-end/round-end/respawn may run past clip end while staying before the next
  round). A window shorter than ~`0.35s` falls back to POV with a warning. `tickrate` comes from the
  job (`job.tickrate`, default 64; non-64 requests are rejected earlier). The required target track
  must have samples covering `[window.start, window.end]` within a small tolerance (0.1 s); a track
  ending before/starting after the window warns and falls back to POV instead of silently clamping
  to first/last sample.
- Target/role: victim/killer/pov-player tracks are matched by role (preferring the anchor
  SteamID/slot); `world` uses the midpoint of victim/killer tracks. `chase` follows the target track
  (killer default) with a fixed relative offset computed at the window start — not a SourceMVM live
  attach. Victim focuses at chest height; killer/pov focus at eye height adjusted by duck.
- XML: deterministic `<?xml ...?><campath><points>` with `<p t x y z fov rx ry rz/>` every
  `stepTicks` plus the window end. `t = gameTimeOffset + tick / tickrate`; `fov` ramps
  `fovStart → fovEnd` through the chosen easing; orbit/pan/zoom/static/chase use `distance`, `height`,
  `pushIn`, `yawOffsetDeg`/`orbitDeg`/`panDeg`. `rx` is 0 and `ry`/`rz` are pitch/yaw aiming at the
  focus point using FragLight's existing campath angle convention.
- Insert mapping: each successful in-engine phase adds one entry to `clip.inserts`:
  `{ "kill": anchorTick, "from": window.startTick, "to": window.endTick, "xml": "<generated XML>" }`
  plus optional `"speed"` only when the clamped camera `speed` differs from the `0.4` default
  (default/absent keeps the previous insert object shape; core `Insert.speed` defaults to `0.4`).
  Core `render.rs` keeps the existing post-kill insert splice/seek logic, sorts multiple inserts
  deterministically by kill for cfg recording and post splicing, and writes each XML to
  `cf_<i>_ins<r>.xml` in the CS2 cfg dir (no sidecar temp camera files or cleanup needed). Existing
  `pov-only`/effects-only jobs keep the exact same job JSON and cfg (no `inserts` key, no camera files).
- Core fixes: `rec_mult` accounts for each insert's effective speed (`ceil(1/speed)` recorded frames
  per output frame; `0.25x` => 4, `0.4x` => 3, `0.5x` => 2, `1.0x` => 1, combined with slow-mo,
  edit/insert needs, blur and `MAX_REC_FPS`); `own_segs`/`post_filter`/audio/concat/whoosh/duration
  math all use the per-insert speed and splice multiple inserts in kill order; after each insert,
  `cf_<i>_ins<r>_x` restores `mirv_fov` to the clip/job baseline (`clip_fov`) and `cl_drawhud` to
  the clip's clean state (`0` for `hud:"none"`/`Clip.clean`, otherwise `1`) alongside the existing
  viewmodel/HUD/xray/voice/spec-lock restores. Camera `speed` is parsed/clamped and reported in
  metadata/`planHash` and now honored in core playback (`Insert.speed`, clamped `0.25..=1.0` with
  non-finite/out-of-range values falling back/clamping deterministically).

### Result metadata and warnings

Each `record.done` clip entry keeps `{ jobId, clipId, index, file }` and adds optional `camera` when a
camera preset was resolved for that clip (omitted for POV/effects-only clips):

```json
"camera": {
  "mode": "orbit", "used": true, "anchor": "last-kill", "anchorTick": 1200,
  "target": "victim", "role": "victim",
  "window": { "startTick": 1206, "endTick": 1270 },
  "fov": { "start": 90.0, "end": 70.0 },
  "distance": 120.0, "height": 40.0, "orbitDeg": 90.0, "yawOffsetDeg": 10.0, "panDeg": 60.0,
  "easing": "ease-out", "speed": 0.5, "pushIn": 0.9,
  "take": "insert", "fallback": false, "geometryUsed": false,
  "planHash": "0123456789abcdef", "warnings": []
}
```

Fallbacks keep `used: false`, `fallback: true`, `take: "pov"`, no insert, and surface their messages
both in `camera.warnings` and through the existing `record.warning` event + terminal
`record.done.params.warnings` list (still exactly one terminal event). Warnings are intentionally
emitted live and repeated in `record.done.warnings` for clients that only inspect the terminal
result; clients such as DemoLab dedupe repeated warning lines. Explicit phases keep the same shape
plus `"phases": [ <per-phase metadata>, ... ]` (each phase metadata has the same fields and its own
`used`/`fallback`/`take`/`planHash`/`warnings`); for example a two-phase request returns
`camera.phases.length === 2` and up to two `clip.inserts` entries. `camera.mode` etc. on the top
level summarize the first accepted phase (or first fallback phase).

## Forward-only pass planner (Slice 4C)

`planner.rs` is a pure, deterministic forward-only planner wired into `request.rs` before the engine
job is built. It does not talk to the filesystem/network and only looks at the flattened clips,
resolved demo play paths, tick windows and appended window metadata.

- **Grouping/order:** clips are grouped by resolved demo in first-seen request order; within a demo
  they are sorted by `startTick` (ties keep request flat order). Clips in a demo pass record forward
  in that sorted order, and non-overlapping clips stay in their original request order/pass.
- **Split rule:** a same-demo clip starts a new pass when
  `next.startTick < previous.endTick + PREROLL_TICKS` (`PREROLL_TICKS = 192`, the existing 3 s
  seek lead-in); `splitReason` is `"overlap"` when it starts before the previous clip ends and
  `"lead-in"` when it is merely too close. Each pass gets a global `pass` id (`0..`), and a split
  emits a `record.warning` + done `warnings[]` entry with pass index, split reason and clip ids.
  Clips in the same demo can therefore appear in multiple consecutive passes.
- **Output/part mapping:** each engine job clip gets explicit `partIndex` (request-flat index) and
  `pass` (plus optional `splitReason`). Core writes `parts/part_NN.mp4` using `clip.partIndex` instead
  of take order and scopes `cf_<i>_load`/`cf_<i>_go`/`cf_<i>_rest` by demo+pass. A new pass on the
  same demo emits the same `mirv_cmd clear` + `exec cf_<next>_load` + `playdemo "<same demo>"` reload
  and schedule reset as a new demo; `partIndex`/`ClipRef`/`record.done` metadata stay associated with the
  request-flat clip. Jobs without `pass`/`partIndex` (desktop GUI) keep the exact old cfg/numbering.
- **Limits:** camera inserts, victim-POV replays and the post-round reaction tail are still appended
  inside their take (default append-in-take) using the existing intra-take backward `demo_gototick`
  seek (`from - 64` / replay/tail seeks). Only clip-window overlaps/close starts are split into
  reload passes in 4C; a separate-take fallback seam for appended windows is deferred to Windows/HLAE
  validation (4D). Progress stays normalized/clamped `0..1`, but pass reloads can make the estimated
  progress jump (demo ticks restart per pass); this is documented and safe.

### Camera limitations / deferred work (4C/4D)

- Appended camera inserts still record inside the clip's take after the clip/replays/tail via the
  existing backward `demo_gototick` seek (`from - 64`); the 4C pass planner splits only overlapping
  clip windows into forward pass reloads. A separate-take fallback for insert/replay/tail windows
  that move backward inside a take is deferred to 4D validation on the pinned HLAE/CS2 build.
- No collision/occlusion filtering from `geometryPath`; no live bone attach, ragdoll follow, DOF or
  camera shake. Camera timelines are bounded to `1..=3` declarative phases via `camera.phases`
  (Slice 6); overlapping phase windows are skipped with a warning.
- Multiple appends (phases/inserts, replays, tail) remain in-take with backward `demo_gototick` seeks;
  `core/build_cfg` sorts inserts by kill and records them sequentially after the clip, while
  `own_segs`/`post_filter` splice them in the same kill order. Windows/HLAE runtime behavior of
  multiple inserts/in-take backward seeks, `mirv_campath` timing/FOV, per-insert speed, and pass
  reload `playdemo` on the same demo still needs the Slice 4D validation checklist on pinned HLAE
  `v2.193.2` + current CS2 build.

## Tests

Unit tests live beside the code (`core/src/rec/render.rs`, `core/src/rec/assets.rs`,
`core/src/rec/hlae.rs`, `core/src/rec/pov.rs`, `sidecar/src/*.rs`) and cover auto-start
/manual cfg generation, POV pre-command ordering/lock/name fallback, slot validation, setup
commands, request→job mapping, camera preset/anchor parsing, planner/XML determinism and bounds,
fail-soft POV fallback + warnings, `record.done` camera metadata mapping, insert `rec_mult` and
per-clip `mirv_fov` restore + generated insert XML cfg files, early-clip/POV fallback cfg, demo-path
run-owned prep/cleanup (foreign temp file preserved), `keepRaw` job mapping/raw layout, tickrate
rejection, voice 32/33/64 high-word masks, `gameTimeOffset` absent/null fallback, victim
`target-death` fallback, camera sample coverage fallback, runtime POV hash check, partial asset
update results, `ffmpeg.ini`,
protocol serialization, explicit asset status/check/update verification/atomic swap/preservation,
`assets.progress`/`assets.log` event shapes, busy/shutdown guards, progress `step`/`clipIndex`,
manifest/POV-hash pins, and a broadened static no-hidden-network/child-stdout assertion (sidecar
record path vs asset module, sidecar dependency checks, core record-reachable modules).
Slice 4C adds tests for forward-only pass grouping/splits/deterministic ordering/flat part-index
preservation/warnings, request/prep integration with camera metadata and cleanup, done-result
ordering/part mapping, same-demo pass reload cfg, non-overlap cfg parity and part-index output
naming in core. Slice 5 adds pure parser tests for `potato`/`motionBlur`/`viewmodelFov`
whitelisting, enum casing and rounding/clamping, request mapping tests for per-clip `fx` and
absent-field parity, protocol `effects.v2` feature expectation, and core cfg/ffmpeg tests for
per-clip potato cvars/reset lines, mixed blur capture multiplier/post windows/rebuild caps,
per-clip `viewmodel_fov` override/restore and default cfg/filter byte parity. Slice 6 adds pure
tests for `hud:"none"` whitelisting, bounded `camera.phases` parsing/caps/skips/warnings,
multi-phase deterministic planning/metadata/overlap fallback, request mapping for clean plates,
insert `speed` omission/clamping and multi-insert/phase output, `camera.v2`/`hud.none` features,
and core tests for per-insert speed (`rec_mult`/timeline/audio/whoosh/concat), multiple insert
ordering, clean-HUD cfg/insert restore, and default `0.4`/absent byte parity.

### Linux / Ubuntu CI coverage

- `cargo fmt -p fraglight-engine -- --check` checks sidecar formatting only.
- `cargo test -p fraglight-engine --lib` runs the pure sidecar library tests (`protocol`,
  `preset`, `planner`, `camera`) without compiling `clipforge-core` (38 tests).
- `node --test scripts/hud.test.cjs` runs stub-parser contract tests for `scripts/hud.cjs`: JSON
  `{hud, keys}` output shape, clip/sample tick grid and freeze-end lookback, reserve accounting,
  top scoreboard time/bomb/round-end/side fields, key mask + `IN_SPEED` shift bit + speed
  hold/resync + missing row behavior, `weapon_fire` gun filter/burst shot ticks, `hud`/`keys`
  mode selection, and bad args/missing-parser errors. It injects a stub
  `@laihoe/demoparser2` through a preload hook, so no npm install, demo file or parser binary is
  required.
- Optional real-demo smoke test (skipped in CI unless a demo is supplied):
  `FRAGLIGHT_TEST_DEMO=/path/demo.dem node --test scripts/hud.test.cjs` (needs
  `@laihoe/demoparser2` resolvable, e.g. via `NODE_PATH`), or directly
  `node scripts/hud-smoke.cjs --demo /path/demo.dem [--steamid ID --start TICK --end TICK]`.
