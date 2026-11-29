// Spike 0.1 资产：从已安装的 @deepseek-ai/* 包中提取 Typert 生成的 Remote 契约。
// 输出 machine-readable JSON：每个端点的 namespace/method、参数 wire 名、输入/输出 JSON Schema。
// 这是后续 Rust codegen 的输入，也是 spike 脚本构造 payload 的依据。
import { z } from 'zod'
import { mkdirSync, writeFileSync } from 'node:fs'
import { pathToFileURL } from 'node:url'

const PACKAGES = [
  'dsh-api-session-controller',
  'dsh-api-settings-controller',
  'dsh-api-workspace-controller',
  'dsh-api-terminal-controller',
  'dsh-api-job-controller',
  'dsh-api-account-controller',
  'dsh-api-workspace-files',
]

function toJsonSchema(create) {
  try {
    const schema = create()
    return z.toJSONSchema(schema, { io: 'input' })
  } catch (error) {
    return { error: String(error?.message ?? error) }
  }
}

const out = {}
let endpointCount = 0
for (const pkg of PACKAGES) {
  const url = pathToFileURL(`C:/sensorsdata/main/program/DSH-Desktop/node_modules/@deepseek-ai/${pkg}/lib/typert.remote-client.js`).href
  try {
    const mod = await import(url)
    const remote = mod.default
    const endpoints = []
    for (const descriptor of remote.descriptors ?? []) {
      endpointCount++
      endpoints.push({
        id: descriptor.id,
        endpoint: `${descriptor.namespace}/${descriptor.method}`,
        namespace: descriptor.namespace,
        method: descriptor.method,
        service: descriptor.service,
        invocation: descriptor.invocation,
        cancellation: descriptor.cancellation ?? null,
        parameters: (descriptor.parameters ?? []).map((p) => ({
          name: p.name,
          wire: p.wire ?? p.name,
          source: p.source,
          inputSchema: toJsonSchema(p.codec.create),
        })),
        resultSchema: descriptor.result?.create ? toJsonSchema(descriptor.result.create) : null,
      })
    }
    out[pkg] = endpoints
    console.log(`${pkg}: ${endpoints.length} endpoints`)
  } catch (error) {
    console.log(`${pkg}: FAILED ${error.message}`)
    out[pkg] = { error: error.message }
  }
}
mkdirSync('scripts/spike/out', { recursive: true })
writeFileSync('scripts/spike/out/contract.json', JSON.stringify({ generated: new Date().toISOString(), endpointCount, packages: out }, null, 2))
console.log(`total: ${endpointCount} endpoints → scripts/spike/out/contract.json`)
