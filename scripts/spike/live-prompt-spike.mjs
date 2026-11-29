// Spike 0.1 Part B — 真实 DSH_HOME 端到端会话闭环验证。
// 验证：session/create → mux 双流（$events + session/follow）→ prompt → 流式事件收集。
// 注意：会在真实主目录创建一个测试会话（内容无害："reply with ok"），并消耗极少量模型额度。
import { spawn } from 'node:child_process'
import { writeFileSync, mkdirSync, readFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { mkdtempSync } from 'node:fs'
import { join } from 'node:path'
import WebSocket from 'ws'

const DSH_BIN = process.argv.includes('--alpha')
  ? 'C:/Users/xiufe/AppData/Local/Temp/dsh-alpha-test/node_modules/@deepseek-ai/dsh/lib/bin.js'
  : 'node_modules/@deepseek-ai/dsh/lib/bin.js'

const log = (...args) => console.log(`[live ${(performance.now() / 1000).toFixed(1)}s]`, ...args)

function spawnHost(useTempHome) {
  return new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [DSH_BIN, '--profile', 'web', '--no-open', '--host', '127.0.0.1', '--port', '0'], {
      env: useTempHome ? { ...process.env, DSH_HOME: mkdtempSync(join(tmpdir(),'dsh-spike-home-')) } : { ...process.env },
      stdio: ['ignore', 'pipe', 'pipe'],
    })
    let stdout = ''
    let settled = false
    const timer = setTimeout(() => { if (!settled) { settled = true; child.kill(); reject(new Error('endpoint timeout')) } }, 90_000)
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
    child.on('exit', (code) => { if (!settled) { settled = true; clearTimeout(timer); reject(new Error(`host exited: ${code}\n${stdout.slice(-1500)}`)) } })
  })
}

async function rpc(port, cookie, endpoint, payload, timeoutMs = 15000) {
  const rpcId = crypto.randomUUID()
  const res = await fetch(`http://127.0.0.1:${port}/api/${endpoint}`, {
    method: 'POST',
    headers: { 'content-type': 'application/json', cookie },
    body: JSON.stringify({ type: 'client-request', rpcId, method: endpoint, payload }),
    signal: AbortSignal.timeout(timeoutMs),
  })
  const body = await res.json().catch(() => null)
  return { http: res.status, body }
}

const events = []
const waterframes = []
let clientId = null
let wsOpen = false

function openMux(port, cookie, sessionId) {
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(`ws://127.0.0.1:${port}/api/remote.mux`, { headers: { cookie } })
    const timer = setTimeout(() => reject(new Error('mux ready timeout')), 15000)
    ws.on('open', () => {
      wsOpen = true
      ws.send(JSON.stringify({ type: 'open', streamId: 'events', endpoint: '$events', payload: { args: {} } }))
      ws.send(JSON.stringify({ type: 'open', streamId: 'follow', endpoint: 'session/follow', payload: { args: { request: { address: { kind: 'session', sessionId } } } } }))
    })
    ws.on('message', (data) => {
      let msg
      try { msg = JSON.parse(data.toString()) } catch { return }
      if (msg.type !== 'item') {
        if (msg.type === 'error') events.push({ stream: msg.streamId, kind: 'stream-error', error: msg.error })
        return
      }
      const v = msg.value
      if (msg.streamId === 'events') {
        if (v?.type === 'ready') {
          clientId = v.clientId
          clearTimeout(timer)
          resolve(ws)
          return
        }
        if (v?.type === 'waterfall') {
          waterframes.push(v)
          events.push({ stream: 'events', kind: 'waterfall', event: v.event, eventId: v.eventId, requestKeys: Object.keys(v.request ?? {}) })
          return
        }
        if (v?.type === 'emit') {
          events.push({ stream: 'events', kind: 'emit', event: v.event, argsHead: JSON.stringify(v.args).slice(0, 200) })
          return
        }
        events.push({ stream: 'events', kind: v?.type ?? 'unknown', head: JSON.stringify(v).slice(0, 200) })
        return
      }
      // follow stream
      if (v?.type === 'event') {
        events.push({ stream: 'follow', kind: 'session-event', eventType: v.event?.type, seq: v.event?.seq, dataHead: JSON.stringify(v.event?.data).slice(0, 160) })
      } else {
        events.push({ stream: 'follow', kind: v?.type ?? 'unknown', head: JSON.stringify(v).slice(0, 200) })
      }
    })
    ws.on('error', (e) => { clearTimeout(timer); reject(e) })
  })
}

// ---------- main ----------
log('spawning host with REAL DSH_HOME…')
const useTemp = process.argv.includes('--temp-home')
const { child, port, token } = await spawnHost(useTemp)
log(`host ready port=${port}`)

// auth（兼容两种流程）
let cookie = null
const connRes = await fetch(`http://127.0.0.1:${port}/connect?token=${encodeURIComponent(token)}&interactions=answer`, { redirect: 'manual' })
if (connRes.status === 302 && connRes.headers.get('set-cookie')) {
  cookie = connRes.headers.get('set-cookie').split(';')[0]
  log('auth: /connect API-peer flow')
} else {
  const rootRes = await fetch(`http://127.0.0.1:${port}/?token=${encodeURIComponent(token)}`, { redirect: 'manual' })
  cookie = rootRes.headers.get('set-cookie')?.split(';')[0]
  log(`auth: root token flow (HTTP ${rootRes.status})`)
}
if (!cookie) { console.error('FAIL: no cookie'); child.kill(); process.exit(1) }

// create session in a temp cwd
const cwd = join(tmpdir(), 'dsh-spike-workspace')
mkdirSync(cwd, { recursive: true })
const created = await rpc(port, cookie, 'session/create', { args: { request: { cwd } } })
const sessionId = created.body?.result?.value?.sessionId
log(`session/create: HTTP ${created.http} sessionId=${sessionId ?? 'FAILED: ' + JSON.stringify(created.body?.result?.error ?? created.body).slice(0, 200)}`)
if (!sessionId) { child.kill(); process.exit(1) }

// open mux streams
log('opening mux streams…')
const ws = await openMux(port, cookie, sessionId)
log(`mux ready, clientId=${clientId}`)

// send trivial prompt
const requestId = crypto.randomUUID()
const prompted = await rpc(port, cookie, 'session/prompt', {
  args: { request: { requestId, sessionId, mode: 'queue', content: [{ type: 'text', text: 'Reply with exactly the single word: ok' }] } },
})
log(`session/prompt: HTTP ${prompted.http} ok=${prompted.body?.result?.ok} ${prompted.body?.result?.ok ? '' : JSON.stringify(prompted.body?.result?.error ?? '').slice(0, 200)}`)

// collect events for up to 75s, stop when session goes idle
log('collecting events (max 75s)…')
const start = Date.now()
let lastCount = 0
let idleSince = null
while (Date.now() - start < 75_000) {
  await new Promise((r) => setTimeout(r, 1000))
  if (events.length === lastCount) {
    idleSince ??= Date.now()
    if (Date.now() - idleSince > 12_000 && events.length > 0) break
  } else {
    lastCount = events.length
    idleSince = null
  }
}

// summarize
const histogram = {}
for (const e of events) {
  const key = e.stream === 'follow' ? `follow:${e.eventType ?? e.kind}` : `events:${e.kind}${e.event ? ':' + e.event : ''}`
  histogram[key] = (histogram[key] ?? 0) + 1
}
log('event histogram:')
for (const [k, n] of Object.entries(histogram).sort((a, b) => b[1] - a[1])) log(`  ${k}: ${n}`)
log(`waterfall frames: ${waterframes.length}`)

mkdirSync('scripts/spike/out', { recursive: true })
writeFileSync('scripts/spike/out/live-prompt-report.json', JSON.stringify({
  startedAt: new Date().toISOString(),
  sessionId,
  histogram,
  waterfallCount: waterframes.length,
  waterfallSamples: waterframes.slice(0, 3),
  events: events.slice(0, 400),
}, null, 2))
log('report → scripts/spike/out/live-prompt-report.json')
try { ws.close() } catch {}
child.kill()
setTimeout(() => process.exit(0), 500)
