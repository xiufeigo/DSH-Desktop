import { spawnSync } from 'node:child_process'
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'

const usage = 'usage: node scripts/optimize-payload-resolution.mjs <node-binary> <payload-app-node_modules>'
const [, , nodeBinaryArg, destRootArg] = process.argv
if (!nodeBinaryArg || !destRootArg) throw new Error(usage)

const nodeBinary = resolve(nodeBinaryArg)
const destRoot = resolve(destRootArg)
const bootPackage = join(destRoot, '@deepseek-ai', 'dsh-app-boot')
const overridePackage = join(destRoot, '@deepseek-ai', 'node_modules', '@deepseek-ai', 'dsh-app-boot')
const cacheFile = join(destRoot, '.dsh-installation-resolution.json')

if (!existsSync(join(bootPackage, 'package.json'))) {
  throw new Error(`optimize-payload-resolution: missing ${bootPackage}`)
}
if (!existsSync(nodeBinary)) {
  throw new Error(`optimize-payload-resolution: missing node binary ${nodeBinary}`)
}

rmSync(overridePackage, { recursive: true, force: true })
mkdirSync(dirname(overridePackage), { recursive: true })
cpSync(join(bootPackage, 'package.json'), join(overridePackage, 'package.json'))
cpSync(join(bootPackage, 'LICENSE'), join(overridePackage, 'LICENSE'))
cpSync(join(bootPackage, 'lib'), join(overridePackage, 'lib'), { recursive: true })

const indexFile = join(overridePackage, 'lib', 'index.js')
const source = readFileSync(indexFile, 'utf8')
const functionNeedle = 'function collectInstallationScopePackages(installAnchor, skippedBundles) {'
const commentNeedle = '/** Resolve the installation packages that the runtime resolver supplies to every profile. */\n'
if (!source.includes(commentNeedle + functionNeedle)) {
  throw new Error('optimize-payload-resolution: collectInstallationScopePackages anchor changed')
}
if ((source.match(/collectInstallationScopePackages/g) ?? []).length !== 2) {
  throw new Error('optimize-payload-resolution: expected exactly one collectInstallationScopePackages definition and one caller')
}

const helper = String.raw`
const INSTALLATION_RESOLUTION_CACHE_FILE = ".dsh-installation-resolution.json";
function installationRootFromAnchor(installAnchor) {
	return dirname(dirname(dirname(installAnchor)));
}
function readPrecomputedInstallationScope(installAnchor, skippedBundles) {
	if (process.env.DSH_RESOLUTION_CACHE_DISABLE === "1" || skippedBundles.size !== 0) return;
	try {
		const installRoot = installationRootFromAnchor(installAnchor);
		const normalizePath = (value) => {
			const normalized = resolve(value);
			return process.platform === "win32" ? normalized.toLowerCase() : normalized;
		};
		if (normalizePath(realpathSync.native(installRoot)) !== normalizePath(installRoot)) return;
		const snapshot = JSON.parse(readFileSync(join(installRoot, INSTALLATION_RESOLUTION_CACHE_FILE), "utf8"));
		const appManifest = readPackageManifest(installAnchor);
		if (appManifest.name !== "@deepseek-ai/dsh") return;
		if (snapshot.format !== 1 || snapshot.dshVersion !== appManifest.version || !Array.isArray(snapshot.entries) || snapshot.entries.length < 500) return;
		const packageDirs = /* @__PURE__ */ new Map();
		const declarers = /* @__PURE__ */ new Map();
		const versions = /* @__PURE__ */ new Map();
		for (const row of snapshot.entries) {
			if (typeof row?.name !== "string" || typeof row.packageDir !== "string" || typeof row.declarer !== "string" || typeof row.version !== "string") return;
			if (isAbsolute(row.packageDir) || isAbsolute(row.declarer)) return;
			const packageDir = join(installRoot, row.packageDir);
			const declarer = join(installRoot, row.declarer);
			const packageRel = relative(installRoot, packageDir);
			const declarerRel = relative(installRoot, declarer);
			if (packageRel === ".." || packageRel.startsWith(".." + sep) || declarerRel === ".." || declarerRel.startsWith(".." + sep)) return;
			packageDirs.set(row.name, packageDir);
			declarers.set(row.name, declarer);
			versions.set(row.name, row.version);
		}
		return {
			packageNames: new Set(packageDirs.keys()),
			packageDirs,
			declarers,
			versions
		};
	} catch {
		return;
	}
}
`

let patched = source.replace(
  commentNeedle + functionNeedle,
  helper + '\n' + commentNeedle + functionNeedle,
)
if (patched === source) throw new Error('optimize-payload-resolution: helper insertion failed')
const callNeedle = functionNeedle + '\n\tconst canonicalAnchor'
if (!patched.includes(callNeedle)) {
  throw new Error('optimize-payload-resolution: collectInstallationScopePackages body anchor changed')
}
patched = patched.replace(
  callNeedle,
  functionNeedle + '\n\tconst precomputed = readPrecomputedInstallationScope(installAnchor, skippedBundles);\n\tif (precomputed !== void 0) return precomputed;\n\tconst canonicalAnchor',
)
writeFileSync(indexFile, patched)

const generator = `
import { createRuntimeResolution } from ${JSON.stringify(pathToFileURL(indexFile).href)};
import { readFileSync, writeFileSync } from 'node:fs';
import { relative, resolve, sep } from 'node:path';

const [installAnchor, installRoot, output] = process.argv.slice(2);
const root = resolve(installRoot);
process.env.DSH_RESOLUTION_CACHE_DISABLE = '1';
const freshStart = performance.now();
const resolution = await createRuntimeResolution({ installAnchor: resolve(installAnchor) });
const freshMs = performance.now() - freshStart;
const rows = [];
let outside = 0;
for (const row of resolution.entries) {
  if (row.scope !== 'installation') continue;
  const packageDir = relative(root, row.packageDir);
  const declarer = relative(root, row.declarer);
  if (packageDir.startsWith('..' + sep) || packageDir === '..' || declarer.startsWith('..' + sep) || declarer === '..') {
    outside += 1;
    continue;
  }
  rows.push({
    name: row.name,
    version: row.version,
    packageDir: packageDir.split(sep).join('/'),
    declarer: declarer.split(sep).join('/'),
  });
}
if (rows.length < 500) throw new Error('resolution snapshot too small: ' + String(rows.length));
const appManifest = JSON.parse(readFileSync(installAnchor, 'utf8'));
const snapshot = {
  format: 1,
  dshVersion: appManifest.version,
  entries: rows,
};
writeFileSync(output, JSON.stringify(snapshot) + '\\n');
process.env.DSH_RESOLUTION_CACHE_DISABLE = '0';
const cachedStart = performance.now();
const cached = await createRuntimeResolution({ installAnchor: resolve(installAnchor) });
const cachedMs = performance.now() - cachedStart;
if (cachedMs > 80 || cachedMs > freshMs / 4) {
  throw new Error('resolution cache did not produce a fast path: fresh=' + freshMs.toFixed(1) + 'ms cached=' + cachedMs.toFixed(1) + 'ms');
}
const normalize = (entries) => entries
  .filter((row) => row.scope === 'installation')
  .map((row) => [row.name, row.version, relative(root, row.packageDir).split(sep).join('/'), relative(root, row.declarer).split(sep).join('/')])
  .filter((row) => !row[2].startsWith('../') && row[2] !== '..' && !row[3].startsWith('../') && row[3] !== '..');
const left = JSON.stringify(normalize(resolution.entries));
const right = JSON.stringify(normalize(cached.entries));
if (left !== right) throw new Error('cached resolution does not match a fresh scan');
console.log(JSON.stringify({ entries: rows.length, outside, freshMs, cachedMs }));
`

const tempDir = mkdtempSync(join(tmpdir(), 'dsh-resolution-cache-'))
const generatorFile = join(tempDir, 'generate.mjs')
writeFileSync(generatorFile, generator)
const anchor = join(destRoot, '@deepseek-ai', 'dsh', 'package.json')
const result = spawnSync(nodeBinary, [generatorFile, anchor, destRoot, cacheFile], {
  encoding: 'utf8',
  stdio: ['ignore', 'pipe', 'pipe'],
})
rmSync(tempDir, { recursive: true, force: true })
if (result.status !== 0) {
  rmSync(cacheFile, { force: true })
  throw new Error(`optimize-payload-resolution: generation failed:\n${result.stderr ?? ''}`)
}
const summary = JSON.parse(result.stdout.trim())
console.log(
  `optimize-payload-resolution: cached ${String(summary.entries)} installation package rows ` +
  `(${summary.freshMs.toFixed(1)}ms fresh -> ${summary.cachedMs.toFixed(1)}ms cached)` +
  (summary.outside ? `, ignored ${String(summary.outside)} host-fallback row(s)` : ''),
)
