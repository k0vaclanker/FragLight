# fraglight-engine (recording sidecar)

Headless sidecar for the FragLight recording engine (Slice 1 of the DemoLab handoff contract).
It reuses `clipforge-core`'s existing `rec::render` engine without the iced UI.

## Build

```sh
cargo build --release -p fraglight-engine
```

The binary is `fraglight-engine` (`sidecar/src/main.rs`) and the package is a workspace member
(`sidecar/Cargo.toml`). It depends only on `clipforge-core`, `serde` and `serde_json`.

## No network / pinned assets

The sidecar **never** downloads or updates anything. It does not call `ensure_hlae`,
`ensure_ffmpeg`, `ensure_reshade` or any download/update helper, and it has no HTTP client
dependency. DemoLab owns pinned HLAE/FFmpeg acquisition and passes explicit paths in every
`record.start` request:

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

## Protocol v1

Transport: newline-delimited UTF-8 JSON objects. Requests come from stdin; responses and async
events go to stdout. **Stdout is protocol-only**; logs/diagnostics go to stderr. Unknown methods
return an error. Requests have an `id`; responses echo it.

Requests:

```json
{"id":1,"method":"hello","params":{}}
{"id":2,"method":"record.start","params":{ "...RecordingRequest..." }}
{"id":3,"method":"record.cancel","params":{"runId":"r1"}}
{"id":4,"method":"shutdown","params":{}}
```

Responses:

```json
{"id":1,"ok":true,"result":{"protocol":1,"engine":"fraglight-sidecar","version":"0.28.0","features":["record","autoStart","pov-target"]}}
{"id":2,"ok":true,"result":{"runId":"r1"}}
{"id":2,"ok":false,"error":{"code":"invalid_request","message":"..."}}
```

Error codes: `invalid_json`, `invalid_request`, `unknown_method`, `busy`, `start_failed`.

`record.start` validates the `RecordingRequest` schema and supplied paths, creates the work dir
(`workDir/parts` cleared for a fresh run), writes `hlae.dir/ffmpeg/ffmpeg.ini`, prepares demo links
and calls `clipforge_core::rec::render::start_render_json` directly (not `job::start`). It responds
`{ok:true, result:{runId}}` immediately and renders asynchronously. Only one run is active at a
time; a concurrent `record.start` returns `code:"busy"`.

Async events have no `id`:

```json
{"event":"record.log","params":{"runId":"r1","message":"render started: 3 clip(s)"}}
{"event":"record.progress","params":{"runId":"r1","progress":0.42}}
{"event":"record.warning","params":{"runId":"r1","message":"..."}}
{"event":"record.error","params":{"runId":"r1","message":"...","cancelled":false}}
{"event":"record.cancelled","params":{"runId":"r1","message":"render stopped"}}
{"event":"record.done","params":{"runId":"r1","clips":[{"jobId":"job-1","clipId":"clip-1","index":0,"file":"/abs/work/parts/part_00.mp4"}],"warnings":[]}}
```

- Progress is normalized from the core's 0..100 scale to 0..1.
- Exactly one terminal event is emitted: `record.done`, `record.error` or `record.cancelled`.
  Events are never emitted after the terminal event; events produced during the synchronous start
  call are queued and flushed after the `record.start` response.
- `clips` is in flattened request job/clip order. Each clip's file is the engine's deterministic
  `parts/part_NN.mp4` output (same `part_file_name(index)` helper as core). A missing expected
  output is reported as `file:null` with a warning entry (or `record.error` when no clip files exist).
- `record.cancel` is idempotent and best-effort: it marks the run cancelled, calls
  `render::cancel_render()` and closes CS2; the terminal event is `record.cancelled` (a core
  `render stopped` error while cancelling is mapped to `record.cancelled`). With no matching active
  run it returns `{ok:true, result:{cancelled:false}}` and emits no terminal event.
- `shutdown` (or closing stdin) stops an active render, closes CS2, removes sidecar-created temp demo
  links and exits.

## Request → engine job mapping (parity slice)

- Flattens jobs/clips in request order; maps player `accountId` (explicit, else
  `steamid - 76561197960265728` when valid), `name`, `round`, `startTick`/`endTick`, `slot` and
  `killTicks` (explicit or from `kills[].tick`). Each clip also carries optional `hits` (damage
  numbers), `hsTicks` (from `kills[].headshot`), `shotTicks` (edit-pack shake) and per-clip preset
  `fx` overrides; clip order, `ClipRef` indexes and `parts/part_NN.mp4` association stay unchanged.
- Engine options: `width`/`height`/`fps` from `hlae`; `fov` default 90; `hud` default `"full"`;
  `xray`; `hideDemoUi: true`; `blur:false`; `merge:false`; `keepParts:false`;
  `partsDir: workDir/parts`; `out: workDir`; `setupCommands`; `autoStart` default true;
  `startKey` default `"f10"`; `fixDemo: false` (the sidecar never runs `fixdemo.cjs`, so it cannot
  modify the user's original demo and does not require Node). Music/skins/ReShade/Pixel world are
  disabled; per-clip preset effects are applied through `Clip.fx` overrides (see below).
- Engine changes in core: `Job.autoStart` (skip F10 binding, `clipforge_arm.cfg` runs
  `clipforge_run`), `Job.setupCommands` applied to the startup cfg, `Job.fixDemo` default true for
  the GUI (sidecar sets false), POV targeting parity (`mirv_script_load "mirv_script_spec_lock.js"`
  in the per-demo cfg after the demo loads, `cf_<i>_pre` ~32 ticks before clip start:
  `mirv_script_spec_lock 0`, `spec_mode 2`, `spec_player <slot>`/`"<sanitized name>"`, lock when
  numeric, plus a harmless lock re-issue in `cf_<i>_s`; slots 1..=64 and slot 0 with non-empty
  sanitized name fallback). `Clip.fx` (`ClipFx`) holds optional per-clip overrides for
  `slowmo`, `damage`, `xray`, `hud`, `keys`, `replayMark`, `replayVoice`, `killFlash`, `flashColor`,
  `hsZoom`, `editFx` and `fov`; missing fields inherit the job-wide value, so the desktop GUI keeps
  its exact old behavior and multi-clip jobs can mix presets per clip.
- `closeRunningCs2` (default `false`): when true the sidecar closes an existing CS2 before
  `start_render_json`; when false core returns a clear "CS2 is already running" error.
- `keepRaw` is accepted in the schema; raw takes remain in `workDir/.clipforge_last` under core's
  existing cache behavior. DemoLab owns final `workDir` cleanup and preserves workDir when `keepRaw`
  is set. `node.path`/`parserDir` are passed to core only when usable; nothing is downloaded and
  `fixdemo.cjs` is skipped in the sidecar path.

## Clip presets (Slice 3B)

`clip.preset` is read as a declarative `{ id, version?, effects: { ... } }` document. Only the
whitelisted `effects` bag is used; unknown keys, raw console commands and invalid values (wrong
types, non-whitelisted enums, non-integer or out-of-range `fov`) are stripped deterministically.
A missing/empty/unknown preset is `pov-only` and leaves the Slice 1 parity behavior untouched.
Effects are resolved per clip into `Clip.fx` overrides and per-clip `cine`/`tail`/`voice`
metadata, so clips with different presets can live in one job with deterministic
`parts/part_NN.mp4` ordering.

| Preset effect | Engine mapping (per clip) |
| --- | --- |
| `slowmo` | `clip.fx.slowmo`; records with `rec_mult` 3x frames and post slow-mo around `killTicks` in ffmpeg (final fps stays `hlae.fps`). |
| `damage` | `clip.fx.damage`; drawtext damage numbers from `clip.hits` (optional request `hits[]`). |
| `xray` | `clip.fx.xray`; `spec_show_xray` set at clip start / restored after inserts. |
| `hud` (`full|killfeed|match|game`) | `clip.fx.hud`; `cl_draw_only_deathnotices` per clip, `match` overlay frames, `game` toggles the patched `mirv_pov` hook per clip. |
| `keys` | `clip.fx.keys`; key/speed overlay frames from `scripts/hud.cjs` into `workDir/.clipforge_tmp/<stamp>/hud_<i>`. |
| `camVictim` | Builds `clip.cine` victim-POV replays from `kills[]` (`victimSlot` preferred, sanitized victim display name fallback); sorted by kill tick. |
| `replayMark` | `clip.fx.replayMark`; viewfinder/REC/VICTIM POV overlay on replay segment. |
| `replayVoice` | `clip.fx.replayVoice`; keeps voice chat audible during the victim replay instead of muting/restoring it. |
| `voiceTail` | Per-clip `clip.tail` from optional `endsRound`/`respawn`/`nextStart`/`tailSecs` metadata; requires a non-`none` `voice` mode. |
| `killFlash`, `flashColor` (`pink|white|gold`) | `clip.fx.killFlash` + `clip.fx.flashColor` (defaults `pink` when flash is on); ffmpeg screen-glow flash on kills. |
| `hsZoom` | `clip.fx.hsZoom`; ffmpeg zoom on `clip.hsTicks` populated from `kills[].headshot`. |
| `editFx` | `clip.fx.editFx`; ffmpeg grade/glow/punch-in/glitch/bars (shot shake uses optional `shotTicks`). |
| `voice` (`none|all|team|enemy`) | Per-clip `clip.voice = [lo, hi]` mask (`all = -1,-1`; `team`/`enemy` use optional job `roster[]` slots/teams). |
| `fov` (integer 60..120) | `clip.fx.fov`; `mirv_fov` set at clip start (job `fov` remains the baseline). |

### Prerequisites and limitations (warnings instead of silent wrong output)

- **`hud: "match"` and `keys`** need the optional Node/parser helper supplied via
  `node.path`/`node.parserDir` (`scripts/hud.cjs` + `@laihoe/demoparser2`). The sidecar renders the
  HUD/key frames before starting the engine. If the helper is missing, fails, or the clip lacks
  `player.steamid`, the clip falls back from `match` HUD to `full` HUD, keys are disabled, and a
  `record.warning` is emitted. POV-only clips never need Node.
- **`hud: "game"`** needs the patched HLAE hook with `mirv_pov` (`pov/AfxHookSource2.dll` next to the
  sidecar; dev builds also look in `res/pov`). There is no download/self-update path. When the hook
  is unavailable the sidecar warns and falls back to `full` HUD instead of silently rendering the
  wrong HUD; when present, `pov::prepare` copies the hook and junctions resources into the local
  app-data copy as in the desktop app.
- **`camVictim`** emits replay metadata only from the request `kills[]`: `victimSlot` (1..=64) is
  preferred; if absent, the sanitized `victim` display name is used as a fallback (warned, because
  display-name targeting is fragile). If no kill has either, the replay is skipped with a warning.
- **`damage`** needs `hits[]` (tick/dmg/head) on the clip; otherwise the overlay is empty and a
  warning is emitted. **`hsZoom`** needs `kills[].headshot`; **`editFx`** works without metadata but
  the shot-shake part needs `shotTicks` (warned when absent).
- **`voice: "team"|"enemy"`** needs optional `job.roster[]` entries (`steamid`/`accountId`, `slot`,
  `team`); without a matching roster/team it warns and falls back to `none`. `none`/`all` need no
  roster.
- **`voiceTail`** requires a non-`none` voice mode and clip round metadata (`endsRound: true`,
  `respawn`, optional `nextStart`/`tailSecs`); otherwise it warns and skips the reaction tail.
- `fixDemo: false` is always sent; the sidecar never runs `fixdemo.cjs`, never modifies the original
  demo, and never calls network/download/update functions. `-insecure` HLAE/CS2 injection is the
  expected recording setup, not a sidecar download.

## Tests

Unit tests live beside the code (`core/src/rec/render.rs`, `sidecar/src/*.rs`) and cover auto-start
/manual cfg generation, POV pre-command ordering/lock/name fallback, slot validation, setup
commands, request→job mapping, demo-path prep/cleanup, `ffmpeg.ini`, protocol serialization and a
static no-network/no-download assertion for the sidecar.
