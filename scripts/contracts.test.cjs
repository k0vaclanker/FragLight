'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawnSync } = require('node:child_process');
const {
  checkRepo,
  compareContract,
  normalizeLfHash,
  parseCli,
  main
} = require('./check-contracts.cjs');
const { buildManifest, buildReleasePin, main: releaseMain } = require('./build-release-manifest.cjs');

const ROOT = path.join(__dirname, '..');
const clone = value => JSON.parse(JSON.stringify(value));

function inputs() {
  const read = rel => fs.readFileSync(path.join(ROOT, rel), 'utf8');
  return {
    contract: JSON.parse(read('contracts/demolab-contract.json')),
    presetSource: read('sidecar/src/preset.rs'),
    cameraSource: read('sidecar/src/camera.rs'),
    protocolSource: read('sidecar/src/protocol.rs'),
    mainSource: read('sidecar/src/main.rs'),
    readme: read('sidecar/README.md'),
    pins: JSON.parse(read('assets/PINS.json')),
    hudSha256: normalizeLfHash(path.join(ROOT, 'scripts', 'hud.cjs')),
    povSha256: require('node:crypto')
      .createHash('sha256')
      .update(fs.readFileSync(path.join(ROOT, 'res', 'pov', 'AfxHookSource2.dll')))
      .digest('hex')
  };
}

test('FragLight repo contract, source constants, README and asset hashes match', () => {
  const result = checkRepo(ROOT);
  assert.deepEqual(result.errors, []);
  assert.equal(result.summary.protocol, 1);
  assert.equal(result.summary.engine, 'fraglight-sidecar');
  assert.equal(result.summary.version, '0.28.0');
  assert.equal(result.summary.effects, 18);
  assert.equal(result.summary.cameraFields, 15);
  assert.equal(result.summary.methods, 7);
});

test('contract comparator reports protocol, preset, camera, method, README and asset drift', () => {
  const base = inputs();
  const mutate = fn => {
    const copy = clone(base);
    fn(copy);
    return compareContract(copy).errors;
  };

  assert(mutate(x => (x.contract.features = ['record'])).some(e => e.startsWith('features:')));
  assert(mutate(x => (x.contract.protocol = 2)).some(e => e.startsWith('protocol:')));
  assert(mutate(x => (x.contract.version = '0.29.0')).some(e => e.startsWith('version:')));
  assert(mutate(x => (x.contract.methods = x.contract.methods.filter(m => m !== 'shutdown'))).some(e => e.includes('contract.methods')));
  assert(mutate(x => (x.contract.events = x.contract.events.filter(e => e !== 'assets.log'))).some(e => e.includes('contract.events')));
  assert(mutate(x => (x.contract.effects.fields.hud.values = ['full', 'killfeed'])).some(e => e.startsWith('effects.fields.hud:')));
  assert(mutate(x => (x.contract.effects.fields.motionBlur.values = ['off', 'cinematic'])).some(e => e.startsWith('effects.fields.motionBlur:')));
  assert(mutate(x => (x.contract.effects.fields.fov.max = 121)).some(e => e.startsWith('effects.fields.fov:')));
  assert(mutate(x => (x.contract.effects.fields.viewmodelFov.min = 50)).some(e => e.startsWith('effects.fields.viewmodelFov:')));
  assert(mutate(x => (x.contract.effects.fields.potato.type = 'number')).some(e => e.startsWith('effects.fields.potato:')));
  assert(mutate(x => (x.contract.camera.modes = ['orbit', 'pan'])).some(e => e.startsWith('camera.modes:')));
  assert(mutate(x => (x.contract.camera.fields.distance.max = 300)).some(e => e.startsWith('camera.fields.distance:')));
  assert(mutate(x => (x.contract.camera.fields.speed.max = 0.9)).some(e => e.startsWith('camera.fields.speed:')));
  assert(mutate(x => (x.contract.camera.maxPhases = 4)).some(e => e.startsWith('camera.maxPhases:')));
  assert(mutate(x => delete x.contract.camera.fields.pushIn).some(e => e.startsWith('camera.fields keys')));
  assert(mutate(x => (x.contract.pov.sha256 = 'a'.repeat(64))).some(e => e.includes('pov')));
  assert(mutate(x => (x.contract.hud.sha256 = 'b'.repeat(64))).some(e => e.includes('hud.cjs sha256')));
  assert(mutate(x => (x.contract.assets.schema = 1)).some(e => e.includes('assets.schema')));
  assert(mutate(x => (x.contract.release.binary = '')).some(e => e.includes('release.binary')));
  assert(mutate(x => (x.pins.layout.hlae.requiredFiles = ['HLAE.exe'])).some(e => e.includes('hlae requiredFiles')));
  assert(mutate(x => (x.pins.pov.sha256 = 'c'.repeat(64))).some(e => e.includes('assets/PINS.json pov.sha256')));
  assert(
    mutate(x => {
      x.cameraSource = x.cameraSource.replace('CAMERA_SPEED_DEFAULT: f64 = 0.4', 'CAMERA_SPEED_DEFAULT: f64 = 0.5');
    }).some(e => e.startsWith('camera.speed:'))
  );
  assert(
    mutate(x => {
      x.protocolSource = x.protocolSource.replace('"hud.none"', '"other"');
    }).some(e => e.startsWith('features:'))
  );
  assert(
    mutate(x => {
      x.mainSource = x.mainSource.replace('"shutdown" =>', '"exit" =>');
    }).some(e => e.includes('dispatch methods'))
  );
  assert(
    mutate(x => {
      x.readme = x.readme.replaceAll('camera.phases', 'phases');
    }).some(e => e.includes('camera.phases'))
  );
});


test('release manifest script pins staged files and writes a release-pin candidate', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'fraglight-release-'));
  try {
    const stage = path.join(dir, 'stage');
    fs.mkdirSync(path.join(stage, 'pov'), { recursive: true });
    fs.writeFileSync(path.join(stage, 'fraglight-engine.exe'), 'binary');
    fs.writeFileSync(path.join(stage, 'LICENSE'), 'MIT');
    fs.writeFileSync(path.join(stage, 'pov', 'AfxHookSource2.dll'), 'hook');
    const built = buildManifest({ dir: stage, commit: '2eea2c437e2505f1970d7e1ebb5aaddc2cf9f0e0' });
    assert.deepEqual(Object.keys(built.manifest.files).sort(), ['LICENSE', 'fraglight-engine.exe', 'pov/AfxHookSource2.dll']);
    assert.equal(built.manifest.version, '0.28.0');
    assert.equal(built.manifest.protocol, 1);
    assert.ok(!Object.keys(built.manifest.files).includes('manifest.json'));
    const rebuilt = buildManifest({ dir: stage, commit: '2eea2c437e2505f1970d7e1ebb5aaddc2cf9f0e0' });
    assert.deepEqual(rebuilt.manifest, built.manifest);

    const archive = path.join(dir, 'fraglight-engine-windows-x64.zip');
    fs.writeFileSync(archive, 'zip-bytes');
    const pin = buildReleasePin({
      dir: stage,
      manifest: built.manifest,
      contractJson: built.contractJson,
      archive,
      assetName: 'fraglight-engine-windows-x64.zip',
      tag: 'v0.28.0',
      commit: '2eea2c437e2505f1970d7e1ebb5aaddc2cf9f0e0'
    });
    assert.equal(pin.repository, 'k0vaclanker/FragLight');
    assert.equal(pin.tag, 'v0.28.0');
    assert.equal(pin.releaseAsset.name, 'fraglight-engine-windows-x64.zip');
    assert.equal(pin.releaseAsset.size, 9);
    assert.match(pin.releaseAsset.sha256, /^[0-9a-f]{64}$/);
    assert.equal(pin.pov.sha256, built.contractJson.pov.sha256);
    assert.equal(releaseMain(['--dir', stage, '--commit', 'not-a-sha']), 1);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('CRLF normalization keeps hud hash stable across checkouts', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'fraglight-contract-'));
  try {
    const lf = path.join(dir, 'lf.cjs');
    const crlf = path.join(dir, 'crlf.cjs');
    fs.writeFileSync(lf, "console.log('hud');\n", 'utf8');
    fs.writeFileSync(crlf, "console.log('hud');\r\n", 'utf8');
    assert.equal(normalizeLfHash(lf), normalizeLfHash(crlf));
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('CLI validates the repo, prints JSON and rejects bad arguments', () => {
  const run = spawnSync(process.execPath, [path.join(__dirname, 'check-contracts.cjs'), '--json'], {
    cwd: ROOT,
    encoding: 'utf8',
    timeout: 15000
  });
  assert.equal(run.status, 0, run.stderr);
  const parsed = JSON.parse(run.stdout);
  assert.equal(parsed.ok, true);
  assert.deepEqual(parsed.errors, []);
  assert.throws(() => parseCli(['--nope']), /unknown argument/);
  assert.equal(main(['--help']), 0);
});
