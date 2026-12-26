#!/usr/bin/env node
// FragLight owning-repo contract check: validates `contracts/demolab-contract.json` against the
// actual pure sidecar source constants (protocol/hello features/preset/camera whitelists and
// bounds), the sidecar dispatch and README, and the shipped engine-owned asset hashes (hud.cjs,
// patched POV hook, assets/PINS.json). Runs locally and in FragLight CI; demoLab's cross-repo job
// checks out this repo at a pinned commit and verifies the same contract.
const fs = require('fs');
const path = require('path');
const crypto = require('crypto');

const CONTRACT_FILE = path.join('contracts', 'demolab-contract.json');
const EXPECTED_METHODS = ['hello', 'record.start', 'record.cancel', 'assets.status', 'assets.check', 'assets.update', 'shutdown'];
const EXPECTED_EVENTS = [
  'record.log',
  'record.progress',
  'record.warning',
  'record.done',
  'record.error',
  'record.cancelled',
  'assets.progress',
  'assets.log'
];
const REQUIRED_README_TOKENS = ['protocol', 'target', 'targets', 'camera.phases', 'hud: "none"'];

function sha256Buffer(buffer) {
  return crypto.createHash('sha256').update(buffer).digest('hex');
}

function sha256File(file) {
  return sha256Buffer(fs.readFileSync(file));
}

function normalizeLfHash(file) {
  return sha256Buffer(Buffer.from(fs.readFileSync(file, 'utf8').replace(/\r\n/g, '\n'), 'utf8'));
}

function stripTestModule(source) {
  const marker = source.indexOf('\n#[cfg(test)]');
  return marker === -1 ? source : source.slice(0, marker);
}

function parseStringArray(source, name) {
  const match = new RegExp(`pub const ${name}: \\[&str; \\d+\\] = \\[([\\s\\S]*?)\\];`).exec(source);
  if (!match) return null;
  return [...match[1].matchAll(/"([^"]+)"/g)].map(item => item[1]);
}

function parseStringConst(source, name) {
  const match = new RegExp(`pub const ${name}: &str = "([^"]+)";`).exec(source);
  return match ? match[1] : null;
}

function parseNumberConst(source, name) {
  const match = new RegExp(`pub const ${name}: \\w+ = (-?[\\d.]+);`).exec(source);
  return match ? Number(match[1]) : null;
}

function parsePresetContract(source) {
  const keys = [...source.matchAll(/bag\.get\("([^"]+)"\)/g)].map(match => match[1]);
  const fovBlock = /fn as_fov[\s\S]*?\((\d+)\.\.=(\d+)\)/.exec(source);
  return {
    keys: [...new Set(keys)],
    hud: parseStringArray(source, 'HUD_MODES'),
    flashColors: parseStringArray(source, 'FLASH_COLORS'),
    voice: parseStringArray(source, 'VOICE_MODES'),
    motionBlur: parseStringArray(source, 'MOTION_BLUR_MODES'),
    fov: fovBlock ? { min: Number(fovBlock[1]), max: Number(fovBlock[2]) } : null,
    viewmodelFov: {
      min: parseNumberConst(source, 'VIEWMODEL_FOV_MIN'),
      max: parseNumberConst(source, 'VIEWMODEL_FOV_MAX')
    },
    hasViewmodelParser: /fn as_viewmodel_fov/.test(source)
  };
}

function parseCameraContract(source) {
  const numbers = {};
  const re = /clamped_number\(\s*bag\.get\("([^"]+)"\),\s*(-?[\d.]+),\s*(-?[\d.]+),/g;
  for (const match of source.matchAll(re)) {
    numbers[match[1]] = { min: Number(match[2]), max: Number(match[3]) };
  }
  const speed = {
    min: parseNumberConst(source, 'CAMERA_SPEED_MIN'),
    max: parseNumberConst(source, 'CAMERA_SPEED_MAX'),
    default: parseNumberConst(source, 'CAMERA_SPEED_DEFAULT')
  };
  return {
    modes: parseStringArray(source, 'CAMERA_MODES'),
    anchors: parseStringArray(source, 'CAMERA_ANCHORS'),
    targets: parseStringArray(source, 'CAMERA_TARGETS'),
    easings: parseStringArray(source, 'CAMERA_EASINGS'),
    numbers: { ...numbers, speed: { min: speed.min, max: speed.max } },
    speed,
    maxPhases: parseNumberConst(source, 'MAX_CAMERA_PHASES'),
    parsesPhases: /pub fn parse_camera_phases/.test(source) && /get\("phases"\)/.test(source)
  };
}

function parseProtocolContract(source) {
  return {
    protocol: parseNumberConst(source, 'PROTOCOL_VERSION'),
    engine: parseStringConst(source, 'ENGINE_NAME'),
    version: parseStringConst(source, 'ENGINE_VERSION'),
    features: parseStringArray(source, 'FEATURES')
  };
}

function parseMainMethods(source) {
  const prod = stripTestModule(source);
  const methods = [];
  for (const match of prod.matchAll(/^\s*"([a-z]+\.[a-z.]+|hello|shutdown)"\s*=>/gm)) {
    if (!methods.includes(match[1])) methods.push(match[1]);
  }
  return methods;
}

function hasEventInSources(eventName, protocolSource, mainSource) {
  const text = `${stripTestModule(protocolSource)}\n${stripTestModule(mainSource)}`;
  return text.includes(`"${eventName}"`) || text.includes(`event("${eventName}"`);
}

function sameList(a, b) {
  return Array.isArray(a) && Array.isArray(b) && a.length === b.length && a.every((value, index) => value === b[index]);
}

function sameSet(a, b) {
  if (!Array.isArray(a) || !Array.isArray(b) || a.length !== b.length) return false;
  const sortedA = [...a].sort();
  const sortedB = [...b].sort();
  return sameList(sortedA, sortedB);
}

function stable(value) {
  if (Array.isArray(value)) return value.map(stable);
  if (value && typeof value === 'object') {
    return Object.fromEntries(
      Object.keys(value)
        .sort()
        .map(key => [key, stable(value[key])])
    );
  }
  return value;
}

function diffValue(errors, label, expected, actual) {
  if (JSON.stringify(stable(expected)) !== JSON.stringify(stable(actual))) {
    errors.push(`${label}: expected ${JSON.stringify(expected)} vs actual ${JSON.stringify(actual)}`);
  }
}

function compareContract({
  contract,
  presetSource,
  cameraSource,
  protocolSource,
  mainSource,
  readme,
  pins,
  hudSha256,
  povSha256
}) {
  const errors = [];
  if (!contract || typeof contract !== 'object') return { errors: ['contract must be a JSON object'], summary: null };
  if (contract.schema !== 1) errors.push('contract.schema must be 1');
  if (contract.contract !== 'demolab-fraglight-sidecar') errors.push('contract.contract must be demolab-fraglight-sidecar');

  const sidePreset = parsePresetContract(presetSource);
  const sideCamera = parseCameraContract(cameraSource);
  const sideProtocol = parseProtocolContract(protocolSource);
  const methods = parseMainMethods(mainSource);

  if (!sameList(contract.methods, EXPECTED_METHODS)) {
    errors.push(`contract.methods must be ${JSON.stringify(EXPECTED_METHODS)}`);
  }
  if (!sameSet(methods, contract.methods)) {
    errors.push(`main.rs dispatch methods ${JSON.stringify(methods)} do not match contract.methods ${JSON.stringify(contract.methods)}`);
  }
  if (!sameList(contract.events, EXPECTED_EVENTS)) errors.push(`contract.events must be ${JSON.stringify(EXPECTED_EVENTS)}`);
  for (const eventName of contract.events || []) {
    if (!hasEventInSources(eventName, protocolSource, mainSource)) {
      errors.push(`contract event ${eventName} is not referenced in protocol.rs/main.rs`);
    }
  }
  for (const method of contract.methods || []) {
    if (!readme.includes(method)) errors.push(`sidecar/README.md missing method ${method}`);
  }
  for (const token of REQUIRED_README_TOKENS) {
    if (!readme.includes(token)) errors.push(`sidecar/README.md missing contract token ${JSON.stringify(token)}`);
  }

  // Protocol / hello.
  diffValue(errors, 'protocol', contract.protocol, sideProtocol.protocol);
  diffValue(errors, 'engine', contract.engine, sideProtocol.engine);
  diffValue(errors, 'version', contract.version, sideProtocol.version);
  diffValue(errors, 'features', contract.features, sideProtocol.features);

  // Preset effects.
  const fields = contract.effects?.fields;
  if (!contract.effects || !Array.isArray(contract.effects.keys) || !fields || typeof fields !== 'object') {
    errors.push('contract.effects must contain keys[] and fields{}');
  } else {
    diffValue(errors, 'effects.keys', contract.effects.keys, sidePreset.keys);
    if (!sameSet(Object.keys(fields), sidePreset.keys)) {
      errors.push(`effects.fields keys ${JSON.stringify(Object.keys(fields))} do not match sidecar effect keys ${JSON.stringify(sidePreset.keys)}`);
    }
    const expectEnum = (key, values) => {
      if (!fields[key]) return;
      diffValue(errors, `effects.fields.${key}`, { type: 'enum', values }, fields[key]);
    };
    expectEnum('hud', sidePreset.hud);
    expectEnum('flashColor', sidePreset.flashColors);
    expectEnum('voice', sidePreset.voice);
    expectEnum('motionBlur', sidePreset.motionBlur);
    if (fields.fov) {
      diffValue(errors, 'effects.fields.fov', { type: 'number', min: sidePreset.fov?.min, max: sidePreset.fov?.max, integer: true }, fields.fov);
    }
    if (fields.viewmodelFov) {
      diffValue(
        errors,
        'effects.fields.viewmodelFov',
        { type: 'number', min: sidePreset.viewmodelFov.min, max: sidePreset.viewmodelFov.max, integer: true },
        fields.viewmodelFov
      );
    }
    if (!sidePreset.hasViewmodelParser) errors.push('preset.rs is missing as_viewmodel_fov');
    const enumKeys = new Set(['hud', 'flashColor', 'voice', 'motionBlur']);
    const numberKeys = new Set(['fov', 'viewmodelFov']);
    for (const key of sidePreset.keys) {
      if (!fields[key]) {
        errors.push(`effects.fields missing sidecar effect key ${key}`);
        continue;
      }
      if (enumKeys.has(key) || numberKeys.has(key)) continue;
      diffValue(errors, `effects.fields.${key}`, { type: 'boolean' }, fields[key]);
    }
  }

  // Camera.
  const cam = contract.camera;
  if (!cam || !cam.fields || typeof cam.fields !== 'object') {
    errors.push('contract.camera must contain fields{}');
  } else {
    diffValue(errors, 'camera.modes', cam.modes, sideCamera.modes);
    diffValue(errors, 'camera.anchors', cam.anchors, sideCamera.anchors);
    diffValue(errors, 'camera.targets', cam.targets, sideCamera.targets);
    diffValue(errors, 'camera.easings', cam.easings, sideCamera.easings);
    diffValue(errors, 'camera.speed', cam.speed, sideCamera.speed);
    diffValue(errors, 'camera.maxPhases', cam.maxPhases, sideCamera.maxPhases);
    if (!sideCamera.parsesPhases) errors.push('camera.rs missing bounded camera.phases parsing');
    const enumFields = { mode: sideCamera.modes, anchor: sideCamera.anchors, target: sideCamera.targets, easing: sideCamera.easings };
    for (const [key, values] of Object.entries(enumFields)) {
      diffValue(errors, `camera.fields.${key}`, { type: 'enum', values }, cam.fields[key]);
    }
    const expectedCameraKeys = [...Object.keys(enumFields), ...Object.keys(sideCamera.numbers)];
    if (!sameSet(Object.keys(cam.fields), expectedCameraKeys)) {
      errors.push(`camera.fields keys ${JSON.stringify(Object.keys(cam.fields))} do not match sidecar camera keys ${JSON.stringify(expectedCameraKeys)}`);
    }
    for (const [key, bounds] of Object.entries(sideCamera.numbers)) {
      if (!cam.fields[key]) continue;
      diffValue(errors, `camera.fields.${key}`, { type: 'number', min: bounds.min, max: bounds.max }, cam.fields[key]);
    }
  }

  // Engine-owned asset pins.
  if (!pins || pins.schema !== 2) errors.push('assets/PINS.json schema must be 2');
  const pinsPov = pins?.pov || {};
  if (contract.pov?.file !== pinsPov.file) errors.push(`contract.pov.file ${contract.pov?.file} != assets/PINS.json ${pinsPov.file}`);
  if (contract.pov?.version !== pinsPov.version) {
    errors.push(`contract.pov.version ${contract.pov?.version} != assets/PINS.json ${pinsPov.version}`);
  }
  if (contract.pov?.sha256 !== pinsPov.sha256) errors.push('contract.pov.sha256 does not match assets/PINS.json pov.sha256');
  if (povSha256 && contract.pov?.sha256 !== povSha256) errors.push(`res/pov hook sha256 ${povSha256} != contract.pov.sha256 ${contract.pov?.sha256}`);
  if (povSha256 && pinsPov.sha256 !== povSha256) errors.push(`res/pov hook sha256 ${povSha256} != assets/PINS.json pov.sha256 ${pinsPov.sha256}`);
  if (contract.hud?.sha256 !== hudSha256) errors.push(`scripts/hud.cjs sha256 ${hudSha256} != contract.hud.sha256 ${contract.hud?.sha256}`);
  if (contract.hud?.source !== 'scripts/hud.cjs') errors.push('contract.hud.source must be scripts/hud.cjs');
  if (contract.assets?.pinsFile !== 'assets/PINS.json') errors.push('contract.assets.pinsFile must be assets/PINS.json');
  if (contract.assets?.schema !== pins?.schema) errors.push('contract.assets.schema does not match assets/PINS.json schema');
  if (!pins?.layout?.hlae?.requiredFiles?.includes('HLAE.exe')) errors.push('assets/PINS.json hlae requiredFiles must include HLAE.exe');
  if (!pins?.layout?.hlae?.requiredFiles?.includes('x64/AfxHookSource2.dll')) {
    errors.push('assets/PINS.json hlae requiredFiles must include x64/AfxHookSource2.dll');
  }
  if (pins?.layout?.ffmpeg?.executables?.win32 !== 'bin/ffmpeg.exe') errors.push('assets/PINS.json ffmpeg win32 executable mismatch');
  if (pins?.layout?.ffmpeg?.executables?.linux !== 'bin/ffmpeg') errors.push('assets/PINS.json ffmpeg linux executable mismatch');

  // Release metadata.
  for (const key of ['assetName', 'archiveRoot', 'binary']) {
    if (typeof contract.release?.[key] !== 'string' || !contract.release[key]) errors.push(`contract.release.${key} must be a non-empty string`);
  }
  if (!Array.isArray(contract.release?.platforms) || !contract.release.platforms.includes('win32-x64')) {
    errors.push('contract.release.platforms must include win32-x64');
  }
  return { errors, summary: { protocol: sideProtocol.protocol, engine: sideProtocol.engine, version: sideProtocol.version, features: sideProtocol.features, effects: sidePreset.keys.length, cameraFields: Object.keys(contract.camera?.fields || {}).length, methods: methods.length } };
}

function checkRepo(root = path.join(__dirname, '..')) {
  const read = rel => fs.readFileSync(path.join(root, rel), 'utf8');
  const contract = JSON.parse(read(CONTRACT_FILE));
  const pins = JSON.parse(read('assets/PINS.json'));
  const packageJson = JSON.parse(read('package.json'));
  const sidecarCargo = read('sidecar/Cargo.toml');
  const sidecarVersion = /^version\s*=\s*"([^"]+)"/m.exec(sidecarCargo)?.[1] || null;
  const result = compareContract({
    contract,
    presetSource: read('sidecar/src/preset.rs'),
    cameraSource: read('sidecar/src/camera.rs'),
    protocolSource: read('sidecar/src/protocol.rs'),
    mainSource: read('sidecar/src/main.rs'),
    readme: read('sidecar/README.md'),
    pins,
    hudSha256: normalizeLfHash(path.join(root, 'scripts', 'hud.cjs')),
    povSha256: sha256File(path.join(root, 'res/pov/AfxHookSource2.dll'))
  });
  if (packageJson.version !== contract.version) {
    result.errors.push(`package.json version ${packageJson.version} != contract.version ${contract.version}`);
  }
  if (sidecarVersion !== contract.version) {
    result.errors.push(`sidecar/Cargo.toml version ${sidecarVersion} != contract.version ${contract.version}`);
  }
  for (const rel of contract.pov?.companionFiles || []) {
    const file = path.join(root, 'res', 'pov', rel);
    if (!fs.existsSync(file) || !fs.statSync(file).isFile() || !fs.statSync(file).size) {
      result.errors.push(`res/pov companion file missing or empty: ${rel}`);
    }
  }
  return { ...result, contract };
}

function parseCli(argv = process.argv.slice(2)) {
  const opts = { root: null, json: false, help: false };
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === '--json') opts.json = true;
    else if (arg === '--help' || arg === '-h') opts.help = true;
    else if (arg === '--root') {
      const value = argv[++i];
      if (!value || value.startsWith('--')) throw new Error('--root requires a directory');
      opts.root = path.resolve(value);
    } else if (arg.startsWith('--root=')) opts.root = path.resolve(arg.slice('--root='.length));
    else throw new Error(`unknown argument: ${arg}`);
  }
  return opts;
}

const HELP = `Usage: node scripts/check-contracts.cjs [--root <dir>] [--json]
Validates contracts/demolab-contract.json against the pure sidecar source constants, dispatch,
README, assets/PINS.json and the hud.cjs / POV hook hashes. Read-only; no network.`;

function main(argv = process.argv.slice(2)) {
  let opts;
  try {
    opts = parseCli(argv);
  } catch (error) {
    console.error(error.message);
    return 2;
  }
  if (opts.help) {
    console.log(HELP);
    return 0;
  }
  const root = opts.root || path.join(__dirname, '..');
  let result;
  try {
    result = checkRepo(root);
  } catch (error) {
    console.error(`FragLight contract check failed to read repo files: ${error.message}`);
    return 2;
  }
  const report = { ok: result.errors.length === 0, errors: result.errors, summary: result.summary, root };
  if (opts.json) console.log(JSON.stringify(report, null, 2));
  else if (!report.ok) {
    console.error(`FragLight contract mismatches (${report.errors.length}):`);
    for (const error of report.errors) console.error(`- ${error}`);
  } else {
    const s = result.summary;
    console.log(
      `FragLight contracts OK: protocol ${s.protocol} ${s.engine} ${s.version}, ${s.effects} effects, ${s.cameraFields} camera fields, ${s.methods} methods, features [${s.features.join(', ')}]`
    );
  }
  return report.ok ? 0 : 1;
}

if (require.main === module) process.exit(main());

module.exports = {
  CONTRACT_FILE,
  EXPECTED_METHODS,
  EXPECTED_EVENTS,
  sha256Buffer,
  sha256File,
  normalizeLfHash,
  parseStringArray,
  parseStringConst,
  parseNumberConst,
  parsePresetContract,
  parseCameraContract,
  parseProtocolContract,
  parseMainMethods,
  compareContract,
  checkRepo,
  parseCli,
  main
};
