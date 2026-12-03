/**
 * Build and stage a standalone, slimmed Rune-native Windows distribution under .work/rune-dist/
 * (no Tauri, no WebView2, optional Office conversion kit, optional bundled Node).
 *
 * Usage:
 *   node scripts/pack-rune.mjs [--skip-build] [--skip-prepare] [--no-office] [--system-node] [--no-zip]
 */
import { spawn, spawnSync } from 'node:child_process'
import {
  cpSync,
  existsSync,
  lstatSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  rmSync,
  statSync,
} from 'node:fs'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { collectTreeStats } from './payload-contract.mjs'

const root = fileURLToPath(new URL('..', import.meta.url))
const args = new Set(process.argv.slice(2))
const skipBuild = args.has('--skip-build')
const skipPrepare = args.has('--skip-prepare')
const noOffice = args.has('--no-office')
const systemNode = args.has('--system-node')
const noZip = args.has('--no-zip')

const run = (cmd, cmdArgs, label, opts = {}) => {
  console.log(`pack-rune: ${label}: ${cmd} ${cmdArgs.join(' ')}`)
  const res = spawnSync(cmd, cmdArgs, { cwd: root, stdio: 'inherit', ...opts })
  if (res.status !== 0) {
    throw new Error(`pack-rune: ${label} failed (exit ${String(res.status)})`)
  }
}

const resolvedCargo = existsSync('C:/Users/xiufe/.rustup/toolchains/1.97.1-x86_64-pc-windows-msvc/bin/cargo.exe')
  ? 'C:/Users/xiufe/.rustup/toolchains/1.97.1-x86_64-pc-windows-msvc/bin/cargo.exe'
  : 'cargo'

if (!skipBuild) {
  run(
    resolvedCargo,
    ['build', '--manifest-path', 'rune/Cargo.toml', '--release', '-p', 'dsh-shell'],
    'cargo release build',
  )
}

const payloadWorkDir = join(root, '.work', 'payload-win')
if (!skipPrepare) {
  run(process.execPath, ['scripts/prepare-payload.mjs', 'win', payloadWorkDir], 'stage base payload')
}

const exeSrc = join(root, 'rune', 'target', 'release', 'dsh-shell.exe')
if (!existsSync(exeSrc)) {
  throw new Error(`pack-rune: missing release binary ${exeSrc}`)
}

const distDir = join(root, '.work', 'rune-dist')
rmSync(distDir, { recursive: true, force: true })
mkdirSync(distDir, { recursive: true })

cpSync(exeSrc, join(distDir, 'dsh-shell.exe'))
cpSync(join(payloadWorkDir, 'app'), join(distDir, 'app'), { recursive: true })
if (!systemNode && existsSync(join(payloadWorkDir, 'node'))) {
  cpSync(join(payloadWorkDir, 'node'), join(distDir, 'node'), { recursive: true })
}
for (const docFile of ['LICENSE', 'THIRD_PARTY_NOTICES.txt']) {
  const src = join(payloadWorkDir, docFile)
  if (existsSync(src)) cpSync(src, join(distDir, docFile))
}

const nmRoot = join(distDir, 'app', 'node_modules')

// Deduplicate identical nested `zod` copies against top-level `node_modules/zod` and strip TS `src/`
// folders that Node never executes at runtime (keeping packages that publish compiled JS in `lib/`/`dist/`).
let removedBytes = 0
let removedFiles = 0
const rmCount = (target) => {
  if (!existsSync(target)) return
  const st = lstatSync(target)
  if (st.isDirectory()) {
    const s = collectTreeStats(target)
    removedBytes += s.bytes
    removedFiles += s.files
  } else {
    removedBytes += st.size
    removedFiles += 1
  }
  rmSync(target, { recursive: true, force: true })
}

const topZodPkg = join(nmRoot, 'zod', 'package.json')
const topZodVer = existsSync(topZodPkg) ? JSON.parse(readFileSync(topZodPkg, 'utf8')).version : null

const walkDir = (dir, visit) => {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name)
    if (entry.isDirectory()) {
      const keep = visit(full, entry.name)
      if (keep !== false) walkDir(full, visit)
    }
  }
}

walkDir(nmRoot, (full, name) => {
  if (name === 'zod' && full !== join(nmRoot, 'zod') && topZodVer) {
    const p = join(full, 'package.json')
    if (existsSync(p)) {
      const v = JSON.parse(readFileSync(p, 'utf8')).version
      if (v === topZodVer) {
        rmCount(full)
        return false
      }
    }
  }
  if (name === 'src' && full.includes(`${join('node_modules', '')}`)) {
    const parent = join(full, '..')
    if (
      existsSync(join(parent, 'lib')) ||
      existsSync(join(parent, 'dist')) ||
      existsSync(join(parent, 'v4'))
    ) {
      rmCount(full)
      return false
    }
  }
  return true
})

if (noOffice) {
  rmCount(join(nmRoot, '@deepseek-ai', 'libreoffice-kit-win32-x64'))
}

// Verify staged node + dsh host actually boots and prints `dsh web: http://127.0.0.1:...`.
const nodeBin = systemNode ? 'node' : join(distDir, 'node', 'node.exe')
const dshBin = join(nmRoot, '@deepseek-ai', 'dsh', 'lib', 'bin.js')
if (existsSync(dshBin)) {
  console.log('pack-rune: verifying pruned host boot...')
  const t0 = Date.now()
  await new Promise((resolveBoot) => {
    const child = spawn(
      nodeBin,
      [dshBin, '--profile', 'web', '--no-open', '--host', '127.0.0.1', '--port', '0'],
      { cwd: distDir, windowsHide: true },
    )
    let out = ''
    let settled = false
    const finish = (ok) => {
      if (settled) return
      settled = true
      try { child.kill() } catch {}
      if (ok) {
        console.log(`pack-rune: pruned host boot OK (${Date.now() - t0} ms)`)
      } else {
        throw new Error(`pack-rune: host banner not observed within 15s:\n${out.slice(0, 600)}`)
      }
      resolveBoot()
    }
    const timer = setTimeout(() => finish(false), 15000)
    const onData = (buf) => {
      out += buf.toString('utf8')
      if (out.includes('http://127.0.0.1:')) {
        clearTimeout(timer)
        finish(true)
      }
    }
    child.stdout?.on('data', onData)
    child.stderr?.on('data', onData)
    child.on('exit', () => {
      clearTimeout(timer)
      finish(out.includes('http://127.0.0.1:'))
    })
  })
}

const baseStats = collectTreeStats(payloadWorkDir)
const distStats = collectTreeStats(distDir)
const exeBytes = statSync(join(distDir, 'dsh-shell.exe')).size

const zipPath = join(root, '.work', 'rune-dist.zip')
let zipBytes = 0
if (!noZip) {
  rmSync(zipPath, { force: true })
  run('tar', ['-a', '-c', '-f', zipPath, '-C', join(root, '.work'), 'rune-dist'], 'create zip archive')
  zipBytes = statSync(zipPath).size
}

const fmtMiB = (b) => `${(b / 1024 / 1024).toFixed(2)} MiB`
console.log('\n=== pack-rune summary ===')
console.log(`dsh-shell.exe (release stripped): ${fmtMiB(exeBytes)}`)
console.log(`base payload-win:                ${fmtMiB(baseStats.bytes)} (${baseStats.files} files)`)
console.log(`rune-dist (dedup+pruned dir):    ${fmtMiB(distStats.bytes)} (${distStats.files} files)`)
console.log(`saved by rune-dist pruning:      ${fmtMiB(removedBytes)} (${removedFiles} files)`)
if (zipBytes > 0) {
  console.log(`rune-dist.zip (compressed):      ${fmtMiB(zipBytes)}`)
}
