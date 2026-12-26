#!/usr/bin/env node
// Builds the staged FragLight release manifest.json (file size/SHA-256 list + contract pins) and,
// when `--pin-out`/`--archive` are supplied, a release-pin candidate JSON that maintainers can use
// to bump DemoLab's `vendor/fraglight/PIN.json` / runtime dependency manifest. Run by the tag-driven
// release workflow (and usable locally against a staged directory). Read-only outside the output
// files; no network.
const fs = require('fs');
const path = require('path');
const crypto = require('crypto');

const ROOT = path.join(__dirname, '..');

function sha256Buffer(buffer) {
  return crypto.createHash('sha256').update(buffer).digest('hex');
}

function sha256File(file) {
  return sha256Buffer(fs.readFileSync(file));
}

function listFiles(dir, base = dir, out = []) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) listFiles(full, base, out);
    else if (entry.isFile()) out.push(path.relative(base, full).replace(/\\/g, '/'));
  }
  return out;
}

function parseCli(argv = process.argv.slice(2)) {
  const opts = { dir: null, commit: '', tag: '', pinOut: null, archive: null, assetName: null, contract: null };
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    const take = () => {
      const value = argv[++i];
      if (!value || value.startsWith('--')) throw new Error(`${arg} requires a value`);
      return value;
    };
    if (arg === '--dir') opts.dir = path.resolve(take());
    else if (arg === '--commit') opts.commit = take();
    else if (arg === '--tag') opts.tag = take();
    else if (arg === '--pin-out') opts.pinOut = path.resolve(take());
    else if (arg === '--archive') opts.archive = path.resolve(take());
    else if (arg === '--asset-name') opts.assetName = take();
    else if (arg === '--contract') opts.contract = path.resolve(take());
    else if (arg === '--help' || arg === '-h') opts.help = true;
    else throw new Error(`unknown argument: ${arg}`);
  }
  return opts;
}

const HELP = `Usage: node scripts/build-release-manifest.cjs --dir <stagedDir> --commit <sha> [options]
Options:
  --tag <tag>             Release tag (for release-pin output)
  --pin-out <file>        Write release-pin candidate JSON (requires --archive/--asset-name)
  --archive <file>        Built release archive (size/SHA-256 written to release pin)
  --asset-name <name>     Release asset file name (default: basename of --archive)
  --contract <file>       Contract JSON path (default: contracts/demolab-contract.json)`;

function buildManifest({ dir, commit, contract }) {
  if (!dir || !fs.existsSync(dir)) throw new Error('--dir must point to an existing staged directory');
  if (!/^[0-9a-f]{40}$/.test(commit || '')) throw new Error('--commit must be a full 40-character commit SHA');
  const contractPath = contract || path.join(ROOT, 'contracts', 'demolab-contract.json');
  const contractData = fs.readFileSync(contractPath);
  const contractJson = JSON.parse(contractData.toString('utf8'));
  const files = {};
  for (const rel of listFiles(dir)) {
    if (rel === 'manifest.json') continue;
    const full = path.join(dir, ...rel.split('/'));
    files[rel] = { size: fs.statSync(full).size, sha256: sha256File(full) };
  }
  const manifest = {
    schema: 1,
    id: 'fraglight-engine',
    repository: 'k0vaclanker/FragLight',
    commit,
    version: contractJson.version,
    protocol: contractJson.protocol,
    engine: contractJson.engine,
    features: contractJson.features,
    pov: { version: contractJson.pov.version, file: contractJson.pov.file, sha256: contractJson.pov.sha256 },
    hud: { source: contractJson.hud.source, sha256: contractJson.hud.sha256 },
    contract: { file: 'contracts/demolab-contract.json', sha256: sha256Buffer(contractData) },
    files
  };
  const manifestPath = path.join(dir, 'manifest.json');
  fs.writeFileSync(manifestPath, `${JSON.stringify(manifest, null, 2)}\n`);
  return { manifest, manifestPath, contractJson };
}

function buildReleasePin({ dir, manifest, contractJson, archive, assetName, tag, commit }) {
  if (!archive || !fs.existsSync(archive)) throw new Error('--pin-out requires --archive pointing at the built archive');
  const name = assetName || path.basename(archive);
  const manifestPath = path.join(dir, 'manifest.json');
  return {
    schema: 1,
    id: 'fraglight-engine',
    repository: 'k0vaclanker/FragLight',
    tag: tag || null,
    commit,
    version: contractJson.version,
    engine: contractJson.engine,
    protocol: contractJson.protocol,
    features: contractJson.features,
    releaseAsset: {
      name,
      archiveRoot: contractJson.release.archiveRoot,
      size: fs.statSync(archive).size,
      sha256: sha256File(archive)
    },
    pov: { version: contractJson.pov.version, file: contractJson.pov.file, sha256: contractJson.pov.sha256 },
    hud: { source: contractJson.hud.source, sha256: contractJson.hud.sha256 },
    manifest: { size: fs.statSync(manifestPath).size, sha256: sha256File(manifestPath) },
    contract: manifest.contract
  };
}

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
  try {
    if (!opts.dir) throw new Error('--dir is required');
    const { manifest, contractJson } = buildManifest({ dir: opts.dir, commit: opts.commit, contract: opts.contract });
    if (opts.pinOut) {
      const pin = buildReleasePin({
        dir: opts.dir,
        manifest,
        contractJson,
        archive: opts.archive,
        assetName: opts.assetName,
        tag: opts.tag,
        commit: opts.commit
      });
      fs.mkdirSync(path.dirname(opts.pinOut), { recursive: true });
      fs.writeFileSync(opts.pinOut, `${JSON.stringify(pin, null, 2)}\n`);
      console.log(`release pin: ${opts.pinOut} (${pin.releaseAsset.name} ${pin.releaseAsset.size} bytes sha256 ${pin.releaseAsset.sha256.slice(0, 12)}…)`);
    }
    console.log(`wrote ${path.join(opts.dir, 'manifest.json')} (${Object.keys(manifest.files).length} files, commit ${opts.commit.slice(0, 8)})`);
    return 0;
  } catch (error) {
    console.error(`build-release-manifest: ${error.message}`);
    return 1;
  }
}

if (require.main === module) process.exit(main());

module.exports = { parseCli, buildManifest, buildReleasePin, listFiles, sha256File, main };
