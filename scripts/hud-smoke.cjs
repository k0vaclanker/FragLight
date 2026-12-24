#!/usr/bin/env node
// Optional real-demo smoke test for scripts/hud.cjs.
// Usage:
//   FRAGLIGHT_TEST_DEMO=/path/demo.dem node scripts/hud-smoke.cjs
//   node scripts/hud-smoke.cjs --demo /path/demo.dem [--steamid ID --start TICK --end TICK] [--mode hud,keys]
// Without steamid/range args, it asks @laihoe/demoparser2 for a weapon_fire/player_death event and
// smoke-checks a short range around it. No demo means usage error; CI skips this via node --test.
'use strict';

const fs = require('node:fs');
const path = require('node:path');
const { spawnSync } = require('node:child_process');

const HUD = path.join(__dirname, 'hud.cjs');

function usage() {
  console.error('usage: node scripts/hud-smoke.cjs --demo <demo.dem> [--steamid <id>] [--start <tick>] [--end <tick>] [--mode <hud,keys>]');
  console.error('   or: FRAGLIGHT_TEST_DEMO=<demo.dem> node scripts/hud-smoke.cjs');
}

function parseArgs(argv) {
  const out = {};
  const flags = new Set(['demo', 'steamid', 'start', 'end', 'mode']);
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === '--help' || arg === '-h') {
      out.help = true;
      continue;
    }
    if (arg.startsWith('--')) {
      const eq = arg.indexOf('=');
      const name = (eq >= 0 ? arg.slice(2, eq) : arg.slice(2));
      if (!flags.has(name)) throw new Error(`unknown argument: ${arg}`);
      const value = eq >= 0 ? arg.slice(eq + 1) : argv[++i];
      if (value === undefined) throw new Error(`${arg} needs a value`);
      out[name] = value;
      continue;
    }
    throw new Error(`unexpected argument: ${arg}`);
  }
  return out;
}

const NOT_GUN = /knife|bayonet|grenade|flashbang|smoke|molotov|incgrenade|decoy|c4|taser|melee/i;

function fail(message) {
  console.error(`hud.cjs real-demo smoke FAILED: ${message}`);
  process.exit(1);
}

function main() {
  const args = parseArgs(process.argv.slice(2));
  if (args.help) {
    usage();
    return;
  }
  const demo = args.demo || process.env.FRAGLIGHT_TEST_DEMO;
  if (!demo) {
    usage();
    process.exit(2);
  }
  if (!fs.existsSync(demo)) fail(`demo not found: ${demo}`);

  let steamid = args.steamid || process.env.FRAGLIGHT_TEST_STEAMID;
  let start = args.start !== undefined ? Number(args.start) : undefined;
  let end = args.end !== undefined ? Number(args.end) : undefined;

  if (!steamid || !Number.isInteger(start) || !Number.isInteger(end)) {
    let parseEvent;
    try {
      ({ parseEvent } = require('@laihoe/demoparser2'));
    } catch (e) {
      fail(`@laihoe/demoparser2 is required to auto-pick a clip range (set NODE_PATH or pass --steamid/--start/--end): ${e.message}`);
    }
    let events = [];
    for (const name of ['weapon_fire', 'player_death']) {
      try {
        events = parseEvent(demo, name, [], []);
      } catch {
        events = [];
      }
      if (Array.isArray(events) && events.length) break;
    }
    const candidates = (Array.isArray(events) ? events : []).filter((e) => {
      const id = e.user_steamid ?? e.attacker_steamid;
      return id != null && String(id).length > 0 && Number.isFinite(Number(e.tick));
    });
    const event = candidates.find((e) => !NOT_GUN.test(String(e.weapon || ''))) || candidates[0];
    if (!event) fail('could not find a weapon_fire/player_death event; pass --steamid, --start and --end');
    if (!steamid) steamid = String(event.user_steamid ?? event.attacker_steamid);
    const tick = Number(event.tick);
    if (!Number.isInteger(start)) start = Math.max(0, tick - 16);
    if (!Number.isInteger(end)) end = start + 64;
  }
  if (!Number.isInteger(start) || !Number.isInteger(end) || start < 0 || end < start) {
    fail(`invalid range start=${start} end=${end}`);
  }

  const mode = args.mode || process.env.FRAGLIGHT_TEST_HUD_MODE || 'hud,keys';
  const ranges = [[start, end]];
  const run = spawnSync(
    process.execPath,
    [HUD, demo, String(steamid), JSON.stringify(ranges), mode],
    { encoding: 'utf8', timeout: 180000, maxBuffer: 256 * 1024 * 1024 },
  );
  if (run.error) fail(run.error.message);
  if (run.status !== 0) fail(`hud.cjs exit ${run.status}: ${run.stderr || run.stdout}`);
  let out;
  try {
    out = JSON.parse(run.stdout);
  } catch (e) {
    fail(`hud.cjs stdout is not JSON: ${e.message}`);
  }
  if (!Array.isArray(out) || out.length !== 1) fail(`expected one clip result, got ${out.length}`);
  const item = out[0];
  if (!item || !Array.isArray(item.hud)) fail('missing hud array');
  const wantsHud = mode.split(',').includes('hud');
  const wantsKeys = mode.split(',').includes('keys');
  if (wantsHud) {
    if (!item.hud.length) fail('hud mode returned no samples');
    for (const sample of item.hud) {
      for (const key of ['t', 'hp', 'armor', 'helmet', 'kit', 'money', 'weapon', 'clip', 'reserve', 'inv', 'top']) {
        if (!(key in sample)) fail(`hud sample missing ${key}`);
      }
    }
  } else if (item.hud.length !== 0) {
    fail('keys-only mode must return an empty hud array');
  }
  if (wantsKeys) {
    const keys = item.keys;
    if (!keys || typeof keys !== 'object') fail('keys mode returned no keys object');
    if (keys.from !== Math.max(0, start - 96) || keys.step !== 2) {
      fail(`unexpected keys grid from=${keys.from} step=${keys.step}`);
    }
    const expected = Math.floor((end - keys.from) / 2) + 1;
    if (keys.keys.length !== expected || keys.speed.length !== expected) {
      fail(`unexpected keys/speed length ${keys.keys.length}/${keys.speed.length}, want ${expected}`);
    }
    if (!keys.shots.every((t) => t >= keys.from && t <= end)) fail('shot tick outside keys window');
  } else if (item.keys !== null) {
    fail('hud-only mode must return keys: null');
  }
  console.log(
    `hud.cjs real-demo smoke OK: steamid=${steamid} range=[${start},${end}] mode=${mode} ` +
    `hudSamples=${item.hud.length} keySamples=${item.keys ? item.keys.keys.length : 0} ` +
    `shots=${item.keys ? item.keys.shots.length : 0}`,
  );
}

try {
  main();
} catch (e) {
  console.error(`hud.cjs real-demo smoke FAILED: ${e.message}`);
  process.exit(1);
}
