// 校验独立暂存安装：manifest 逐文件字节/SHA-256、无未列文件、无符号链接、平台包与 ABI 命中。
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';

function arg(name, fallback = null) {
  const idx = process.argv.indexOf(`--${name}`);
  return idx >= 0 && process.argv[idx + 1] ? process.argv[idx + 1] : fallback;
}

const dirArg = arg('dir');
const outArg = arg('out');
if (!dirArg) {
  console.error('usage: node scripts/verify-install.mjs --dir <staged> [--out <json>]');
  process.exit(2);
}
const root = fs.realpathSync.native(path.resolve(dirArg));
const manifestPath = path.join(root, 'install-manifest.json');
const manifest = JSON.parse(fs.readFileSync(manifestPath, 'utf8'));
const errors = [];
const files = new Map();
function walk(current) {
  for (const entry of fs.readdirSync(current, { withFileTypes: true })) {
    const full = path.join(current, entry.name);
    const stat = fs.lstatSync(full);
    if (stat.isSymbolicLink()) {
      errors.push(`symlink: ${path.relative(root, full)}`);
      continue;
    }
    if (stat.isDirectory()) walk(full);
    else if (stat.isFile()) {
      const rel = path.relative(root, full).replace(/\\/g, '/');
      if (rel !== 'install-manifest.json') files.set(rel, full);
    }
  }
}
walk(root);
const listed = new Set();
for (const entry of manifest.files) {
  listed.add(entry.path);
  const full = path.join(root, ...entry.path.split('/'));
  if (!files.has(entry.path)) {
    errors.push(`missing: ${entry.path}`);
    continue;
  }
  const data = fs.readFileSync(full);
  const sha = createHash('sha256').update(data).digest('hex');
  if (data.length !== entry.bytes) errors.push(`bytes mismatch: ${entry.path}`);
  if (sha !== entry.sha256) errors.push(`sha mismatch: ${entry.path}`);
}
for (const rel of files.keys()) {
  if (!listed.has(rel)) errors.push(`unlisted file: ${rel}`);
}
const hostPkg = JSON.parse(fs.readFileSync(path.join(root, 'node_modules/@game-gpt/factorio/package.json'), 'utf8'));
const platformPkgPath = path.join(root, 'node_modules', ...manifest.platformPackage.split('/'), 'package.json');
const platformPkg = JSON.parse(fs.readFileSync(platformPkgPath, 'utf8'));
const binaryPath = path.join(path.dirname(platformPkgPath), manifest.binary);
const buildInfoPath = path.join(path.dirname(platformPkgPath), 'build-info.json');
const buildInfo = fs.existsSync(buildInfoPath) ? JSON.parse(fs.readFileSync(buildInfoPath, 'utf8')) : null;
const binarySha = fs.existsSync(binaryPath)
  ? createHash('sha256').update(fs.readFileSync(binaryPath)).digest('hex')
  : null;
if (platformPkg.main !== manifest.binary) errors.push('platform main mismatch');
if (hostPkg.optionalDependencies?.[manifest.platformPackage] !== hostPkg.version) {
  errors.push('host optionalDependencies not pinned to host version');
}
if (hostPkg.devDependencies || hostPkg.scripts) errors.push('host package still carries devDependencies/scripts');
if (buildInfo && buildInfo.sha256 !== binarySha) errors.push('build-info sha mismatch');
const expectedPlatformPackage = `@game-gpt/factorio-${process.platform}-${process.arch}`;
const abiHit =
  manifest.platformPackage === expectedPlatformPackage &&
  manifest.binary === platformPkg.main &&
  buildInfo?.sha256 === binarySha &&
  manifest.node.platform === process.platform &&
  manifest.node.arch === process.arch &&
  manifest.node.napi === (process.versions.napi ?? 'unknown');
if (!abiHit) errors.push('platform/ABI identity does not match current host');
const report = {
  schema: 'factorio.install.verify/v1',
  root,
  ok: errors.length === 0,
  errors,
  fileCount: manifest.files.length,
  package: hostPkg.name,
  version: hostPkg.version,
  platformPackage: manifest.platformPackage,
  platformTriple: manifest.platformTriple,
  binary: manifest.binary,
  binaryBytes: binarySha ? fs.statSync(binaryPath).size : null,
  binarySha256: binarySha,
  buildInfoSha256: buildInfo?.sha256 ?? null,
  node: {
    version: process.version,
    napi: process.versions.napi ?? null,
    platform: process.platform,
    arch: process.arch,
  },
  abiHit,
  manifestSha256: createHash('sha256').update(fs.readFileSync(manifestPath)).digest('hex'),
};
if (outArg) {
  fs.mkdirSync(path.dirname(path.resolve(outArg)), { recursive: true });
  fs.writeFileSync(outArg, `${JSON.stringify(report, null, 2)}\n`);
}
console.log(JSON.stringify(report));
process.exit(errors.length === 0 ? 0 : 1);