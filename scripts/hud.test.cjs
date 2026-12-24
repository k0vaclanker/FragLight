// Contract tests for scripts/hud.cjs using an injected stub parser. No demo or parser install
// is required; the real-demo smoke test is skipped unless FRAGLIGHT_TEST_DEMO is set.
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawnSync } = require('node:child_process');

const ROOT = path.resolve(__dirname, '..');
const HUD = path.join(ROOT, 'scripts', 'hud.cjs');
const SMOKE = path.join(ROOT, 'scripts', 'hud-smoke.cjs');
const TARGET = '76561198000000001';
const OTHER = '76561198000000002';

const PROPS = 'health,armor_value,has_helmet,has_defuser,balance,active_weapon_name,active_weapon_ammo,inventory';
const KEY_PROPS = 'FORWARD,LEFT,BACK,RIGHT,FIRE,RIGHTCLICK,JUMP,DUCK,usercmd_buttonstate_1,X,Y';
const TOP_PROPS = 'team_num,health,team_rounds_total,total_rounds_played';

const STUB_SOURCE = String.raw`
const fs = require('node:fs');
const fixture = JSON.parse(fs.readFileSync(process.env.FRAGLIGHT_HUD_FIXTURE, 'utf8'));
function parseEvent(file, name) {
  if (Array.isArray(fixture.failEvents) && fixture.failEvents.includes(name)) {
    throw new Error('fixture parseEvent failure: ' + name);
  }
  return fixture.events && Array.isArray(fixture.events[name]) ? fixture.events[name] : [];
}
function parseTicks(file, props, ticks, players) {
  const key = props.join(',');
  if (Array.isArray(fixture.failProps) && fixture.failProps.includes(key)) {
    throw new Error('fixture parseTicks failure: ' + key);
  }
  const rows = fixture.ticks && Array.isArray(fixture.ticks[key]) ? fixture.ticks[key] : [];
  const wanted = new Set((ticks || []).map(Number));
  const allowed = Array.isArray(players) ? new Set(players.map(String)) : null;
  return rows.filter((row) => {
    if (!wanted.has(Number(row.tick))) return false;
    if (allowed && row.steamid != null && !allowed.has(String(row.steamid))) return false;
    return true;
  });
}
module.exports = { parseEvent, parseTicks };
`;

const HOOK_SOURCE = String.raw`
const Module = require('node:module');
const originalLoad = Module._load;
Module._load = function (request, parent, isMain) {
  if (request === '@laihoe/demoparser2') {
    if (process.env.FRAGLIGHT_HUD_STUB_MISSING === '1') {
      const err = new Error("Cannot find module '@laihoe/demoparser2'");
      err.code = 'MODULE_NOT_FOUND';
      throw err;
    }
    return originalLoad.call(this, process.env.FRAGLIGHT_HUD_STUB, parent, isMain);
  }
  return originalLoad.apply(this, arguments);
};
`;

function runHud({ fixture = {}, args, ranges = [[0, 0]], mode, steamid = TARGET, file = '/tmp/hud-fixture.dem', missingParser = false }) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'fraglight-hud-test-'));
  try {
    const fixturePath = path.join(dir, 'fixture.json');
    const stubPath = path.join(dir, 'stub.cjs');
    const hookPath = path.join(dir, 'hook.cjs');
    fs.writeFileSync(fixturePath, JSON.stringify(fixture));
    fs.writeFileSync(stubPath, STUB_SOURCE);
    fs.writeFileSync(hookPath, HOOK_SOURCE);
    let argv = args;
    if (!argv) {
      argv = [file, String(steamid), JSON.stringify(ranges)];
      if (mode !== undefined) argv.push(mode);
    }
    return spawnSync(process.execPath, ['--require', hookPath, HUD, ...argv], {
      encoding: 'utf8',
      timeout: 30000,
      env: {
        ...process.env,
        FRAGLIGHT_HUD_FIXTURE: fixturePath,
        FRAGLIGHT_HUD_STUB: stubPath,
        FRAGLIGHT_HUD_STUB_MISSING: missingParser ? '1' : '0',
      },
    });
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

function runHudJson(options) {
  const result = runHud(options);
  assert.equal(result.status, 0, `hud.cjs failed: ${result.stderr}`);
  assert.equal(result.stderr, '');
  return JSON.parse(result.stdout);
}

test('default hud mode locks output/item shape, tick grid, reserve accounting and top summary', () => {
  const fixture = {
    events: {
      round_freeze_end: [{ tick: 180 }, { tick: 220 }],
      round_end: [{ tick: 400 }],
      bomb_planted: [],
    },
    ticks: {
      [PROPS]: [
        { tick: 180, steamid: TARGET, health: 100, active_weapon_name: 'AK-47', active_weapon_ammo: 30 },
        { tick: 184, steamid: TARGET, health: 100, active_weapon_name: 'AK-47', active_weapon_ammo: 25 },
        { tick: 188, steamid: TARGET, health: 100, active_weapon_name: 'AK-47', active_weapon_ammo: 30 },
        { tick: 196, steamid: TARGET, health: 100, active_weapon_name: 'AK-47', active_weapon_ammo: 28 },
        {
          tick: 200, steamid: TARGET, health: 91, armor_value: 87, has_helmet: true,
          has_defuser: false, balance: 1234, active_weapon_name: 'AK-47', active_weapon_ammo: 30,
          inventory: ['AK-47', 'Knife'],
        },
        {
          tick: 204, steamid: TARGET, health: 88, armor_value: 85, has_helmet: true,
          has_defuser: true, balance: 1250, active_weapon_name: 'AWP', active_weapon_ammo: 5,
          inventory: ['AWP'],
        },
        { tick: 208, steamid: OTHER, health: 1, active_weapon_name: 'AK-47', active_weapon_ammo: 1 },
        { tick: 212, steamid: TARGET, active_weapon_name: 'Knife', active_weapon_ammo: 0 },
      ],
      [TOP_PROPS]: [
        { tick: 200, steamid: TARGET, team_num: 3, health: 91, team_rounds_total: 5, total_rounds_played: 9 },
        { tick: 200, steamid: OTHER, team_num: 3, health: 0, team_rounds_total: 5, total_rounds_played: 9 },
        { tick: 200, steamid: '76561198000000003', team_num: 2, health: 80, team_rounds_total: 4, total_rounds_played: 9 },
      ],
    },
  };

  const out = runHudJson({ fixture, ranges: [[200, 212]] });
  assert.deepStrictEqual(out, [{
    hud: [
      {
        t: 200, hp: 91, armor: 87, helmet: true, kit: false, money: 1234,
        weapon: 'AK-47', clip: 30, reserve: 83, inv: ['AK-47', 'Knife'],
        top: { ct: 5, t: 4, round: 10, ctAlive: 1, tAlive: 1, ctN: 2, tN: 1, time: 115, bomb: false, side: 3 },
      },
      {
        t: 204, hp: 88, armor: 85, helmet: true, kit: true, money: 1250,
        weapon: 'AWP', clip: 5, reserve: 30, inv: ['AWP'], top: null,
      },
      {
        t: 212, hp: 0, armor: 0, helmet: false, kit: false, money: 0,
        weapon: 'Knife', clip: null, reserve: null, inv: [], top: null,
      },
    ],
    keys: null,
  }]);
  assert.deepStrictEqual(Object.keys(out[0]), ['hud', 'keys']);
});

test('top scoreboard selects CT/T sides, bomb timer, round end and target side fallback', () => {
  const top = [
    { tick: 100, steamid: TARGET, team_num: 3, health: 100, team_rounds_total: 5, total_rounds_played: 9 },
    { tick: 100, steamid: '76561198000000003', team_num: 2, health: 100, team_rounds_total: 4, total_rounds_played: 9 },
    { tick: 120, steamid: TARGET, team_num: 2, health: 50, team_rounds_total: 4, total_rounds_played: 9 },
    { tick: 120, steamid: '76561198000000003', team_num: 3, health: 80, team_rounds_total: 5, total_rounds_played: 9 },
    { tick: 160, steamid: OTHER, team_num: 3, health: 25, team_rounds_total: 5, total_rounds_played: 9 },
    { tick: 160, steamid: '76561198000000003', team_num: 2, health: 75, team_rounds_total: 4, total_rounds_played: 9 },
  ];
  const fixture = {
    events: {
      round_freeze_end: [{ tick: 100 }],
      round_end: [{ tick: 160 }],
      bomb_planted: [{ tick: 120 }],
    },
    ticks: {
      [PROPS]: [
        { tick: 100, steamid: TARGET, health: 100, active_weapon_name: 'AK-47', active_weapon_ammo: 30 },
        { tick: 120, steamid: TARGET, health: 50, active_weapon_name: 'AK-47', active_weapon_ammo: 30 },
        { tick: 160, steamid: TARGET, health: 25, active_weapon_name: 'AK-47', active_weapon_ammo: 30 },
      ],
      [TOP_PROPS]: top,
    },
  };

  const out = runHudJson({ fixture, ranges: [[100, 100], [120, 120], [160, 160]] });
  assert.equal(out.length, 3);
  assert.equal(out[0].keys, null);
  assert.deepStrictEqual(out[0].hud[0].top, {
    ct: 5, t: 4, round: 10, ctAlive: 1, tAlive: 1, ctN: 1, tN: 1, time: 115, bomb: false, side: 3,
  });
  assert.deepStrictEqual(out[1].hud[0].top, {
    ct: 5, t: 4, round: 10, ctAlive: 1, tAlive: 1, ctN: 1, tN: 1, time: 40, bomb: true, side: 2,
  });
  assert.deepStrictEqual(out[2].hud[0].top, {
    ct: 5, t: 4, round: 10, ctAlive: 1, tAlive: 1, ctN: 1, tN: 1, time: null, bomb: false, side: 0,
  });
});

function keysFixture() {
  return {
    events: {
      weapon_fire: [
        { tick: 100, user_steamid: TARGET, weapon: 'AK-47' },
        { tick: 50, user_steamid: TARGET, weapon: 'M4A1-S' },
        { tick: 80, user_steamid: TARGET, weapon: 'AWP' },
        { tick: 60, user_steamid: TARGET, weapon: 'AK-47' },
        { tick: 130, user_steamid: TARGET, weapon: 'Desert Eagle' },
        { tick: 70, user_steamid: OTHER, weapon: 'AK-47' },
        { tick: 90, user_steamid: TARGET, weapon: 'weapon_knife' },
        { tick: 95, user_steamid: TARGET, weapon: 'hegrenade' },
      ],
    },
    ticks: {
      [PROPS]: [
        {
          tick: 100, steamid: TARGET, health: 77, armor_value: 70, has_helmet: true,
          has_defuser: false, balance: 500, active_weapon_name: 'AK-47', active_weapon_ammo: 24,
          inventory: ['AK-47'],
        },
      ],
      [KEY_PROPS]: [
        { tick: 4, steamid: TARGET, usercmd_buttonstate_1: 0, X: 0, Y: 0 },
        {
          tick: 6, steamid: TARGET, FORWARD: true, LEFT: true, BACK: true, RIGHT: true,
          FIRE: true, RIGHTCLICK: true, JUMP: true, DUCK: true,
          usercmd_buttonstate_1: 65536, X: 1, Y: 0,
        },
        { tick: 8, steamid: TARGET, usercmd_buttonstate_1: 0, X: 2, Y: 0 },
        { tick: 10, steamid: TARGET, FORWARD: true, usercmd_buttonstate_1: 65535, X: 100, Y: 0 },
        { tick: 14, steamid: TARGET, usercmd_buttonstate_1: 0, X: 200, Y: 0 },
        { tick: 6, steamid: OTHER, FORWARD: true, usercmd_buttonstate_1: 65536, X: 99, Y: 99 },
      ],
    },
  };
}

test('keys-only mode locks key mask, shift bit, speed hold/resync, missing rows and shot ticks', () => {
  const out = runHudJson({ fixture: keysFixture(), ranges: [[100, 110]], mode: 'keys' });
  const expectedKeys = Array(54).fill(0);
  const expectedSpeed = Array(54).fill(0);
  expectedKeys[1] = 511; // all 8 buttons + IN_SPEED bit (256)
  expectedKeys[3] = 1; // FORWARD only; usercmd 65535 has no IN_SPEED bit
  expectedSpeed[1] = 32;
  expectedSpeed[2] = 32;
  expectedSpeed[3] = 32; // teleport > 400 keeps previous speed
  // tick 12 has no row: keys 0 and previous speed, then tick 14 resyncs from prev=null to speed 0
  expectedSpeed[4] = 32;
  assert.deepStrictEqual(out, [{
    hud: [],
    keys: { from: 4, step: 2, keys: expectedKeys, speed: expectedSpeed, shots: [50, 80, 100] },
  }]);
  assert.deepStrictEqual(Object.keys(out[0]), ['hud', 'keys']);
  assert.deepStrictEqual(Object.keys(out[0].keys), ['from', 'step', 'keys', 'speed', 'shots']);
});

test('hud,keys mode includes both clip data and keys; unknown mode without hud stays keys-only', () => {
  const both = runHudJson({ fixture: keysFixture(), ranges: [[100, 110]], mode: 'hud,keys' });
  assert.equal(both.length, 1);
  assert.equal(both[0].hud.length, 1);
  assert.deepStrictEqual(both[0].hud[0], {
    t: 100, hp: 77, armor: 70, helmet: true, kit: false, money: 500,
    weapon: 'AK-47', clip: 24, reserve: 90, inv: ['AK-47'], top: null,
  });
  assert.equal(both[0].keys.from, 4);
  assert.equal(both[0].keys.step, 2);
  assert.deepStrictEqual(both[0].keys.shots, [50, 80, 100]);

  const noHud = runHudJson({ fixture: keysFixture(), ranges: [[100, 110]], mode: 'custom' });
  assert.deepStrictEqual(noHud, [{ hud: [], keys: both[0].keys }]);
});

test('bad args exit non-zero with stderr and no stdout', () => {
  for (const args of [
    ['/tmp/hud-fixture.dem'],
    ['/tmp/hud-fixture.dem', TARGET, '{not json'],
    ['/tmp/hud-fixture.dem', TARGET, '[1]'],
  ]) {
    const result = runHud({ fixture: {}, args });
    assert.equal(result.status, 1, `args=${JSON.stringify(args)} stderr=${result.stderr}`);
    assert.equal(result.stdout, '');
    assert.ok(result.stderr.length > 0, `expected stderr for args=${JSON.stringify(args)}`);
  }
});

test('missing @laihoe/demoparser2 exits non-zero with module error', () => {
  const result = runHud({ fixture: {}, ranges: [[0, 4]], missingParser: true });
  assert.equal(result.status, 1);
  assert.equal(result.stdout, '');
  assert.match(result.stderr, /Cannot find module '@laihoe\/demoparser2'/);
});

const realDemo = process.env.FRAGLIGHT_TEST_DEMO;
test(
  'optional real-demo smoke',
  {
    skip: !realDemo &&
      'set FRAGLIGHT_TEST_DEMO=/path/demo.dem (or run node scripts/hud-smoke.cjs --demo /path/demo.dem)',
  },
  () => {
    const result = spawnSync(process.execPath, [SMOKE], {
      encoding: 'utf8',
      timeout: 180000,
      env: { ...process.env, FRAGLIGHT_TEST_DEMO: realDemo },
    });
    assert.equal(result.status, 0, `smoke failed: ${result.stderr || result.stdout}`);
    assert.match(result.stdout, /hud\.cjs real-demo smoke OK/);
  },
);
