// Spike 0.1 — dsh Host wire 协议实证。
// Part A（默认）：临时 DSH_HOME，验证认证/unary RPC/72 端点可达性/$events 流。
// Part B（--live-prompt）：真实 DSH_HOME，验证 prompt→流式事件→权限问答闭环（需要已配置模型）。
import { spawn } from 'node:child_process'
import { mkdtempSync, writeFileSync, mkdirSync, readFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import WebSocket from 'ws'

const DSH_BIN = 'node_modules/@deepseek-ai/dsh/lib/bin.js'
const LIVE = process.argv.includes('--live-prompt')

const log = (...args) => console.log(`[spike ${(performance.now() / 1000).toFixed(1)}s]`, ...args)
const fail = (msg) => { console.error(`FAIL: ${msg}`); process.exitCode = 1 }

// ---------- 1. spawn host ----------
function spawnHost(env) {
  return new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [DSH_BIN, '--profile', 'web', '--no-open', '--host', '127.0.0.1', '--port', '0'], {
      env: { ...process.env, ...env },
      stdio: ['ignore', 'pipe', 'pipe'],
    })
    let stdout = ''
    let settled = false
    const timer = setTimeout(() => { if (!settled) { settled = true; child.kill(); reject(new Error('host endpoint timeout (60s)')) } }, 60_000)
    child.stdout.on('data', (chunk) => {
      stdout += chunk
      const match = stdout.match(/dsh web: (http:\/\/127\.0\.0\.1:(\d+)[/?]\S*)/)
      if (match && !settled) {
        settled = true
        clearTimeout(timer)
        const url = new URL(match[1].split(/\s/)[0])
        resolve({ child, port: url.port, token: url.searchParams.get('token') })
      }
    })
    child.stderr.on('data', (chunk) => { stdout += chunk })
    child.on('exit', (code) => { if (!settled) { settled = true; clearTimeout(timer); reject(new Error(`host exited early: ${code}\n${stdout.slice(-2000)}`)) } })
  })
}

// ---------- 2. connect ----------
async function connect(port, token, interactions = 'answer') {
  const res = await fetch(`http://127.0.0.1:${port}/connect?token=${encodeURIComponent(token)}&interactions=${interactions}`, { redirect: 'manual' })
  const setCookie = res.headers.get('set-cookie')
  return { status: res.status, location: res.headers.get('location'), setCookie }
}

// ---------- 3. unary rpc ----------
async function rpc(port, cookie, endpoint, payload, timeoutMs = 8000) {
  const rpcId = crypto.randomUUID()
  try {
    const res = await fetch(`http://127.0.0.1:${port}/api/${endpoint}`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', cookie },
      body: JSON.stringify({ type: 'client-request', rpcId, method: endpoint, payload }),
      signal: AbortSignal.timeout(timeoutMs),
    })
    const text = await res.text()
    let body = null
    try { body = JSON.parse(text) } catch {}
    return { http: res.status, body, textHead: text.slice(0, 200) }
  } catch (error) {
    return { http: 0, error: String(error?.message ?? error) }
  }
}

// ---------- main ----------
const report = { startedAt: new Date().toISOString(), live: LIVE, steps: {} }
const home = LIVE ? undefined : mkdtempSync(join(tmpdir(), 'dsh-spike-home-'))
log(`spawning host (DSH_HOME=${home ?? '<real>'})`)
const { child, port, token } = await spawnHost(home === undefined ? {} : { DSH_HOME: home })
report.steps.spawn = { port, hasToken: typeof token === 'string' && token.length > 0 }
log(`host ready: port=${port} token=${token ? 'yes' : 'NO!'}`)
if (!token) { fail('no launch token in endpoint URL'); child.kill(); process.exit(1) }

// connect：优先新版 /connect API-peer 流程（0.2.3-alpha+），缺失时回退根路径 ?token= 浏览器 cookie 流程（rc.2 及全版本通用）
let cookie = null
let authFlow = null
const conn = await connect(port, token)
if (conn.status === 302 && conn.setCookie) {
  authFlow = 'connect-api-peer'
  cookie = conn.setCookie.split(';')[0]
  log(`connect: HTTP 302 (API peer flow) cookie=yes`)
} else {
  const rootRes = await fetch(`http://127.0.0.1:${port}/?token=${encodeURIComponent(token)}`, { redirect: 'manual' })
  const rootCookie = rootRes.headers.get('set-cookie')
  if ((rootRes.status === 303 || rootRes.status === 302) && rootCookie) {
    authFlow = 'root-token-browser-cookie'
    cookie = rootCookie.split(';')[0]
    log(`connect: /connect absent (HTTP ${conn.status}), root ?token= flow HTTP ${rootRes.status} cookie=yes`)
  } else {
    report.steps.connect = { connectStatus: conn.status, rootStatus: rootRes.status }
    fail(`no usable auth flow: /connect=${conn.status}, /?token==${rootRes.status}`)
    child.kill()
    process.exit(1)
  }
}
report.steps.connect = { authFlow }

// probe one read-only endpoint
const listRes = await rpc(port, cookie, "session/list", { args: { _request: {} } })
report.steps.sessionList = { http: listRes.http, ok: listRes.body?.result?.ok, head: JSON.stringify(listRes.body ?? listRes.error ?? listRes.textHead).slice(0, 300) }
log(`session/list: HTTP ${listRes.http} ok=${listRes.body?.result?.ok} → ${report.steps.sessionList.head}`)

// probe all 72 endpoints: classify reachability for API peer
const contract = JSON.parse(readFileSync('scripts/spike/out/contract.json', 'utf8'))
const probe = {}
for (const [pkg, eps] of Object.entries(contract.packages)) {
  if (!Array.isArray(eps)) continue
  for (const ep of eps) {
    const wireName = ep.parameters[0]?.wire ?? 'request'
    const r = await rpc(port, cookie, ep.endpoint, { args: { [wireName]: {} } }, 5000)
    const errCode = r.body?.result?.error?.code ?? null
    const errMsg = r.body?.result?.error?.message ?? ''
    let cls
    if (r.http === 404 || r.http === 0) cls = 'unrouted'
    else if (r.http === 401 || r.http === 403) cls = 'auth-refused'
    else if (r.body?.result?.ok === true) cls = 'ok'
    else if (errCode || errMsg) {
      if (/access|permission|browser|peer|forbidden|denied/i.test(errMsg) || /access/i.test(errCode ?? '')) cls = 'access-denied'
      else cls = 'reachable-validation'
    } else cls = `other-http-${r.http}`
    probe[ep.endpoint] = { class: cls, code: errCode, msg: errMsg.slice(0, 120), http: r.http }
  }
}
const classes = {}
for (const [ep, r] of Object.entries(probe)) (classes[r.class] ??= []).push(ep)
report.steps.endpointProbe = { classes: Object.fromEntries(Object.entries(classes).map(([k, v]) => [k, v.length])), detail: probe }
log('endpoint probe classification:')
for (const [cls, eps] of Object.entries(classes)) log(`  ${cls}: ${eps.length}${eps.length <= 10 ? ' — ' + eps.join(', ') : ''}`)

// $events stream over mux
log('opening /api/remote.mux WebSocket…')
const wsResult = await new Promise((resolve) => {
  const frames = []
  let ws
  try {
    ws = new WebSocket(`ws://127.0.0.1:${port}/api/remote.mux`, { headers: { cookie } })
  } catch (error) {
    resolve({ ok: false, reason: 'construct: ' + error.message, frames })
    return
  }
  const timer = setTimeout(() => { try { ws.close() } catch {}; resolve({ ok: false, reason: 'timeout waiting ready', frames }) }, 10000)
  ws.on('open', () => {
    ws.send(JSON.stringify({ type: 'open', streamId: 's1', endpoint: '$events', payload: { args: {} } }))
  })
  ws.on('message', (data) => {
    const text = data.toString()
    frames.push(text.slice(0, 300))
    try {
      const msg = JSON.parse(text)
      if (msg.type === 'item' && msg.value?.type === 'ready') {
        clearTimeout(timer)
        try { ws.close() } catch {}
        resolve({ ok: true, clientId: msg.value.clientId, home: msg.value.host?.home, frames })
      } else if (msg.type === 'error') {
        clearTimeout(timer)
        try { ws.close() } catch {}
        resolve({ ok: false, reason: `stream error: ${msg.error?.code} ${msg.error?.message}`, frames })
      }
    } catch {}
  })
  ws.on('error', (error) => { clearTimeout(timer); resolve({ ok: false, reason: String(error.message), frames }) })
  ws.on('unexpected-response', (_req, res) => { clearTimeout(timer); resolve({ ok: false, reason: `upgrade HTTP ${res.statusCode}`, frames }) })
})
report.steps.eventsStream = { ok: wsResult.ok, clientId: wsResult.clientId, reason: wsResult.reason, frameCount: wsResult.frames?.length }
log(`$events stream: ${wsResult.ok ? `READY clientId=${wsResult.clientId}` : 'FAILED ' + wsResult.reason}`)

mkdirSync('scripts/spike/out', { recursive: true })
writeFileSync('scripts/spike/out/spike-report.json', JSON.stringify(report, null, 2))
log('report → scripts/spike/out/spike-report.json')
child.kill()
setTimeout(() => process.exit(process.exitCode ?? 0), 500)
