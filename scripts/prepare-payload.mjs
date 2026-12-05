/**
 * Stage the runtime payload for a single-binary CLI (or the GUI's installed
 * resources):
 *   <out>/node/              bundled Node runtime (fetch-node.mjs)
 *   <out>/app/node_modules/  production dependency closure, pruned
 *   <out>/THIRD_PARTY_NOTICES.txt + LICENSE
 *
 * Usage: node scripts/prepare-payload.mjs <win|linux> <out-dir>
 */
import { spawnSync } from 'node:child_process'
import { appendFileSync, cpSync, existsSync, lstatSync, mkdirSync, readdirSync, readFileSync, realpathSync, rmSync } from 'node:fs'
import { basename, dirname, isAbsolute, join, relative, resolve, sep } from 'node:path'
import { fileURLToPath } from 'node:url'
import { findPackageCopies, verifyPayloadContract, writePayloadManifest } from './payload-contract.mjs'

const root = fileURLToPath(new URL('..', import.meta.url))
const plat = process.argv[2]
if (plat !== 'win' && plat !== 'linux') {
  throw new Error('prepare-payload: target must be exactly "win" or "linux"')
}
if (process.arch !== 'x64') {
  throw new Error(`prepare-payload: only x64 payloads are supported, got ${process.arch}`)
}
const outDir = resolve(root, process.argv[3] ?? join('.work', `payload-${plat}`))
const workRoot = resolve(root, '.work')
const pathKey = (path) => process.platform === 'win32' ? path.toLowerCase() : path
const outFromWork = relative(workRoot, outDir)
if (
  outFromWork === '' ||
  outFromWork === '..' ||
  outFromWork.startsWith(`..${sep}`) ||
  isAbsolute(outFromWork) ||
  pathKey(dirname(outDir)) !== pathKey(workRoot) ||
  !basename(outDir).startsWith('payload-')
) {
  throw new Error(`prepare-payload: output directory must be a ${workRoot}${sep}payload-* path, got ${outDir}`)
}

mkdirSync(workRoot, { recursive: true })
const workStat = lstatSync(workRoot)
const realRoot = realpathSync(root)
const realWorkRoot = realpathSync(workRoot)
if (
  !workStat.isDirectory() ||
  workStat.isSymbolicLink() ||
  pathKey(dirname(realWorkRoot)) !== pathKey(realRoot)
) {
  throw new Error(`prepare-payload: .work must be a real directory directly below the repository, got ${realWorkRoot}`)
}
if (existsSync(outDir)) {
  const outStat = lstatSync(outDir)
  const realOutDir = realpathSync(outDir)
  if (
    !outStat.isDirectory() ||
    outStat.isSymbolicLink() ||
    pathKey(dirname(realOutDir)) !== pathKey(realWorkRoot)
  ) {
    throw new Error(`prepare-payload: refusing to replace non-directory or redirected output ${realOutDir}`)
  }
}

const run = (args, label) => {
  console.log(`prepare-payload: ${label}: node ${args.join(' ')}`)
  const result = spawnSync(process.execPath, args, { cwd: root, stdio: 'inherit' })
  if (result.status !== 0) throw new Error(`prepare-payload: ${label} failed (exit ${String(result.status)})`)
}

// 1. Node runtime (reuses the cached download).
run(['scripts/fetch-node.mjs', plat], 'node runtime')
rmSync(outDir, { recursive: true, force: true })

// 2. Production closure -> out/app/node_modules (mirrors after-pack.cjs sync logic).
const destRoot = join(outDir, 'app', 'node_modules')
const fetchedNode = join(root, 'payload', 'node')
mkdirSync(destRoot, { recursive: true })
const npm = process.platform === 'win32' ? 'npm.cmd' : 'npm'
const ls = spawnSync(
  npm,
  ['ls', '--omit=dev', '--all', '--parseable', '--silent'],
  { cwd: root, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'], shell: process.platform === 'win32' },
)
if (ls.error !== undefined) throw ls.error
if (ls.status !== 0) {
  throw new Error(`prepare-payload: npm dependency tree is invalid (exit ${String(ls.status)}):\n${ls.stderr ?? ''}`)
}
let copied = 0
for (const line of (ls.stdout ?? '').split(/\r?\n/)) {
  const trimmed = line.trim()
  if (trimmed === '') continue
  const src = resolve(root, trimmed)
  const rel = relative(join(root, 'node_modules'), src)
  if (rel === '' || rel === '.' || rel.startsWith('..')) continue
  const dest = join(destRoot, rel)
  if (existsSync(dest)) continue
  mkdirSync(join(dest, '..'), { recursive: true })
  cpSync(src, dest, { recursive: true, force: true })
  copied += 1
}
console.log(`prepare-payload: copied ${copied} packages to app/node_modules`)

// 3. Keep only the native prebuild for this target. Linux node-pty may use
// build/Release instead of a prebuild, which is intentionally preserved.
// Windows node-pty 1.2 ships conpty.node (older builds used pty.node).
const nodePtyCopies = findPackageCopies(destRoot, 'node-pty')
if (nodePtyCopies.length !== 1) {
  throw new Error(`prepare-payload: expected one node-pty package, found ${String(nodePtyCopies.length)}`)
}
const targetPrebuild = plat === 'win' ? 'win32-x64' : 'linux-x64'
const prebuildsDir = join(nodePtyCopies[0].packageDir, 'prebuilds')
if (existsSync(prebuildsDir)) {
  for (const entry of readdirSync(prebuildsDir, { withFileTypes: true })) {
    if (entry.isDirectory() && entry.name !== targetPrebuild) {
      rmSync(join(prebuildsDir, entry.name), { recursive: true, force: true })
    }
  }
}
rmSync(join(nodePtyCopies[0].packageDir, 'build', 'Debug'), { recursive: true, force: true })

// 4. Prune files that cannot participate in JavaScript runtime resolution.
// LICENSE/NOTICE, runtime config and package manifests stay.
let prunedFiles = 0
let prunedDirs = 0
const NON_RUNTIME_DIRS = new Set([
  'test',
  'tests',
  '__tests__',
  '__mocks__',
  'example',
  'examples',
  'benchmark',
  'benchmarks',
  'coverage',
  '.github',
  '.vscode',
  '.idea',
  'man',
])
const hasJsFiles = (dir) => {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name)
    if (entry.isDirectory()) {
      if (hasJsFiles(full)) return true
    } else if (/\.(?:js|mjs|cjs|json|node)$/i.test(entry.name)) {
      return true
    }
  }
  return false
}
const prune = (dir) => {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name)
    if (entry.isDirectory()) {
      if (
        NON_RUNTIME_DIRS.has(entry.name) ||
        ((entry.name === 'docs' || entry.name === 'doc') && !hasJsFiles(full))
      ) {
        rmSync(full, { recursive: true, force: true })
        prunedDirs += 1
      } else {
        prune(full)
      }
    } else if (
      /\.(?:map|pdb|d\.ts|d\.mts|d\.cts|ts|tsx|mts|cts|tsbuildinfo)$/i.test(entry.name) ||
      /^(?:CHANGELOG|HISTORY|CONTRIBUTING|SECURITY|AUTHORS)(?:\.[^.]+)?\.md$/i.test(entry.name) ||
      /^(?:tsconfig(?:\.[^.]+)?\.json|\.(?:eslintrc|prettierrc|editorconfig|npmignore|gitattributes|babelrc).*|(?:vitest|jest|eslint)\.config\..*)$/i.test(entry.name) ||
      (/\.md$/i.test(entry.name) &&
        !full.includes(`${sep}@deepseek-ai${sep}`) &&
        !/^(?:LICENSE|LICENCE|NOTICE|COPYING)/i.test(entry.name))
    ) {
      rmSync(full, { force: true })
      prunedFiles += 1
    }
  }
}
prune(destRoot)
if (plat === 'win') {
  // Windows x64 runtime uses libreoffice-kit-win32-x64; cross-platform wasm/non-win32 native prebuilds are redundant.
  const redundantPaths = [
    join(destRoot, '@deepseek-ai', 'libreoffice-kit-wasm'),
    join(destRoot, '@deepseek-ai', 'libreoffice-kit', 'frame-forwarding', 'prebuilds', 'darwin-arm64'),
    join(destRoot, '@deepseek-ai', 'libreoffice-kit', 'frame-forwarding', 'prebuilds', 'darwin-x64'),
    join(destRoot, '@deepseek-ai', 'libreoffice-kit', 'frame-forwarding', 'prebuilds', 'win32-arm64'),
    join(destRoot, '@deepseek-ai', 'libreoffice-kit', 'frame-forwarding', 'src'),
  ]
  for (const p of redundantPaths) {
    if (existsSync(p)) {
      rmSync(p, { recursive: true, force: true })
      prunedDirs += 1
    }
  }
  const koffiBuild = join(destRoot, 'koffi', 'build', 'koffi')
  if (existsSync(koffiBuild)) {
    for (const entry of readdirSync(koffiBuild, { withFileTypes: true })) {
      if (entry.isDirectory() && entry.name !== 'win32_x64') {
        rmSync(join(koffiBuild, entry.name), { recursive: true, force: true })
        prunedDirs += 1
      }
    }
  }
}

// 4b. Hoist identical nested `zod` copies inside `@deepseek-ai/*/node_modules/zod` into a single
//     shared `@deepseek-ai/node_modules/zod` so Node module resolution preserves exact versions
//     without duplicating ~235 MiB / 25k files 67 times.
const scopeDir = join(destRoot, '@deepseek-ai')
const sharedZodDir = join(scopeDir, 'node_modules', 'zod')
if (existsSync(scopeDir)) {
  const nestedByVer = new Map()
  for (const pkg of readdirSync(scopeDir, { withFileTypes: true })) {
    if (!pkg.isDirectory() || pkg.name === 'node_modules') continue
    const nestedZod = join(scopeDir, pkg.name, 'node_modules', 'zod')
    const nestedPkg = join(nestedZod, 'package.json')
    if (!existsSync(nestedPkg)) continue
    const ver = JSON.parse(readFileSync(nestedPkg, 'utf8')).version
    const list = nestedByVer.get(ver) ?? []
    list.push({ pkgDir: join(scopeDir, pkg.name), nestedZod })
    nestedByVer.set(ver, list)
  }
  let topVer = null
  if (nestedByVer.size > 0) {
    // Pick the dominant version to place once at @deepseek-ai/node_modules/zod.
    let bestVer = null
    let bestList = []
    for (const [ver, list] of nestedByVer.entries()) {
      if (list.length > bestList.length) {
        bestVer = ver
        bestList = list
      }
    }
    if (bestList.length > 1) {
      mkdirSync(dirname(sharedZodDir), { recursive: true })
      cpSync(bestList[0].nestedZod, sharedZodDir, { recursive: true, force: true })
      for (const item of bestList) {
        rmSync(item.nestedZod, { recursive: true, force: true })
        prunedDirs += 1
        const nm = join(item.pkgDir, 'node_modules')
        if (existsSync(nm) && readdirSync(nm).length === 0) {
          rmSync(nm, { recursive: true, force: true })
        }
      }
      topVer = bestVer
      console.log(`prepare-payload: hoisted ${bestList.length}x zod@${topVer} -> @deepseek-ai/node_modules/zod`)
    }
  }
}

// 4c. Prune unexecuted TypeScript `src/` directories when compiled outputs (`lib/`, `dist/`, `v4/`)
//     exist and package.json does not point to `./src/` / `src/`.
const pruneSrcDirs = (dir) => {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (!entry.isDirectory()) continue
    const full = join(dir, entry.name)
    if (entry.name.startsWith('@') || entry.name === 'node_modules') {
      pruneSrcDirs(full)
      continue
    }
    const pkgJson = join(full, 'package.json')
    const srcDir = join(full, 'src')
    if (existsSync(pkgJson) && existsSync(srcDir)) {
      const raw = readFileSync(pkgJson, 'utf8')
      const hasCompiled =
        existsSync(join(full, 'lib')) ||
        existsSync(join(full, 'dist')) ||
        existsSync(join(full, 'v4'))
      if (hasCompiled && !raw.includes('./src/') && !raw.includes('"src/')) {
        rmSync(srcDir, { recursive: true, force: true })
        prunedDirs += 1
      }
    }
    const nestedNm = join(full, 'node_modules')
    if (existsSync(nestedNm)) pruneSrcDirs(nestedNm)
  }
}
pruneSrcDirs(destRoot)
console.log(`prepare-payload: pruned ${prunedFiles} non-runtime files + ${prunedDirs} non-runtime dir(s)`)

run(
  [
    'scripts/optimize-payload-resolution.mjs',
    plat === 'win' ? join(fetchedNode, 'node.exe') : join(fetchedNode, 'bin', 'node'),
    destRoot,
  ],
  'installation resolution cache',
)

// 5. windowsHide 覆盖断言（不再修改上游源码）。
//    GUI 进程自身没有控制台，dsh 通过 dsh-subprocess-local 拉起 pwsh / bash /
//    taskkill 等控制台程序时若不设 windowsHide，Windows 会为每个子进程新开一个
//    空白终端窗口。上游从 0.1.5 起自己就在这些点设好了（runner 的 detached 启动
//    点 + 两处 taskkill），因此这里只断言覆盖仍然存在，不再打补丁：既守住"不改
//    上游源"的接入规范，也不依赖会被重新哈希的 runner-launch-*.js 文件名。
{
  const subprocessLib = join(destRoot, '@deepseek-ai', 'dsh-subprocess-local', 'lib')
  if (!existsSync(subprocessLib)) {
    throw new Error('prepare-payload: dsh-subprocess-local/lib missing from closure')
  }
  const sources = readdirSync(subprocessLib)
    .filter((name) => name.endsWith('.js'))
    .map((name) => readFileSync(join(subprocessLib, name), 'utf8'))
    .join('\n')
  const taskkillSites = [...sources.matchAll(/"taskkill"/g)].map((match) => match.index ?? 0)
  if (taskkillSites.length === 0) {
    throw new Error('prepare-payload: no taskkill spawn site found in dsh-subprocess-local — upstream changed?')
  }
  for (const index of taskkillSites) {
    if (!sources.slice(index, index + 400).includes('windowsHide')) {
      throw new Error('prepare-payload: a taskkill spawn site lost windowsHide — console windows would flash again')
    }
  }
  if (!/detached:\s*platform !== "win32"[\s\S]{0,160}?windowsHide/.test(sources)) {
    throw new Error('prepare-payload: the detached runner spawn lost windowsHide — console windows would flash again')
  }
  console.log(
    `prepare-payload: windowsHide 覆盖断言通过（runner 启动点 + ${String(taskkillSites.length)} 处 taskkill）`,
  )
}

// 6. The shell invokes only Node itself. npm, npx and corepack are not runtime
// dependencies, so stage the executable and the upstream license only.
const stagedNode = join(outDir, 'node')
mkdirSync(plat === 'win' ? stagedNode : join(stagedNode, 'bin'), { recursive: true })
cpSync(
  plat === 'win' ? join(fetchedNode, 'node.exe') : join(fetchedNode, 'bin', 'node'),
  plat === 'win' ? join(stagedNode, 'node.exe') : join(stagedNode, 'bin', 'node'),
  { force: true, preserveTimestamps: true },
)
cpSync(join(fetchedNode, 'LICENSE'), join(stagedNode, 'LICENSE'), { force: true })
run(['scripts/collect-notices.mjs', join(outDir, 'THIRD_PARTY_NOTICES.txt')], 'third-party notices')
cpSync(join(root, 'LICENSE'), join(outDir, 'LICENSE'))

// 7. Statically linked Rust crates section (vendored manifest, see collect-rust-licenses.mjs).
const rustManifest = join(root, 'build', 'rust-licenses.txt')
if (!existsSync(rustManifest)) {
  throw new Error('prepare-payload: build/rust-licenses.txt missing — run `node scripts/collect-rust-licenses.mjs` first')
}
appendFileSync(
  join(outDir, 'THIRD_PARTY_NOTICES.txt'),
  `\n${readFileSync(rustManifest, 'utf8')}`,
)

// 8. Desktop profile boot entry for the packaged shell. It anchors resolution inside the
//    payload's own @deepseek-ai/dsh package, so dsh-app-boot hits the shadow copy that carries
//    the installation resolution cache fast path (see optimize-payload-resolution.mjs).
const bootEntrySrc = join(root, 'scripts', 'payload-boot-desktop-profile.mjs')
const bootEntryDest = join(outDir, 'app', 'boot-desktop-profile.mjs')
if (!existsSync(bootEntrySrc)) {
  throw new Error('prepare-payload: scripts/payload-boot-desktop-profile.mjs is missing')
}
cpSync(bootEntrySrc, bootEntryDest, { force: true })
console.log('prepare-payload: staged app/boot-desktop-profile.mjs')

const manifest = writePayloadManifest(outDir, plat)
verifyPayloadContract(outDir, plat)
console.log(
  `prepare-payload: staged ${String(manifest.files)} files, ${(manifest.bytes / 1024 / 1024).toFixed(1)} MiB, ` +
  `frontend ${manifest.frontend.version}, ${String(manifest.nativeModules.length)} native module(s) at ${outDir}`,
)
