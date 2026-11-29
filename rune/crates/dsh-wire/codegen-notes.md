# dsh-wire 契约 codegen 可行性研究（Phase 2 原型）

> 结论先行：**机械生成可行，建议做**。`scripts/spike/out/contract.json` 的 JSON Schema 丰富度足以覆盖
> 72 端点中 53 个完全机械生成 + 6 个带 opaque 字段生成（Value 兜底）+ 8 个 void 结果直接映射 `()`；
> 真正残缺的只有 5 个端点（4 输入 + 1 结果），需要手写补丁。但有几个**契约固有缺陷**必须用一张
> 小型人工覆盖表解决，见下文「非机械因素」。
>
> 原型证据：`scripts/codegen_proto.py`（约 300 行 Python）为 session/create、session/prompt、session/page
> 生成 `src/gen_proto.rs`（14 个类型 + 3 个 typed fn），**编译通过且对真实 host 端到端验证成功**
> （`examples/wire_codegen_probe.rs`：create/prompt/page 全链路，生成类型与手写类型结果逐项一致）。

## 1. 契约内容丰富度盘点（72 端点全量扫描）

| 维度 | 数量 | 说明 |
|---|---|---|
| 完全机械（输入+结果 schema 齐备、无递归 ref） | **53/72 (74%)** | 直接生成 |
| schema 完整但含 opaque 递归 ref | 6 | session/control, session/follow, session/list, session/page, session/projections, settings/describe —— 事件数据/投影值，zod `unknown`/`json` 类型所致；正确映射就是 `serde_json::Value`，**信息无损失** |
| 结果转换错误但语义明确（`Void`/`Undefined`） | 8 | session/initializeDefaultModel、credentials/set+unset、workspace/initializeDefault、terminal/close+rename+resize+write —— "Void cannot be represented" 意思是**结果为空**，映射 `()` 即可，错误本身携带了正确语义 |
| 输入 schema 整体缺失 | 4 | settings/mutate+replace+update（某字段是 zod `.undefined()` 致整个 schema 转换失败）、directoryPicker/list（同）——需手写补丁或上游修复 |
| 结果真正不可生成 | 1 | workspaceFiles/readBytes（"Custom types cannot be represented"——二进制字节类型） |
| schema 构造使用量 | type×1926, properties×301, required×292, anyOf×179, allOf×165, items×164, const×495 | 无 oneOf/enum/format/pattern/minimum —— zod 输出方言**非常规整** |

anyOf 方言分布（179 处）：nullable/opaque 106、string-literal-union 53、object-tagged-union 18、其他 2。
allOf 方言（165 处）：161 处是 zod branded string 的 `[{type:string},{}]` 退化形——机械折叠即可。

## 2. 已验证的机械映射规则（原型实现）

| JSON Schema 方言 | Rust | 原型状态 |
|---|---|---|
| object + properties + required | struct，非 required 字段 `Option<T>` + `#[serde(default, skip_serializing_if)]` | ✅ |
| branded string `allOf:[{type:string},{}]` | 折叠为 `String` | ✅ |
| string-literal-union（anyOf of const string） | unit-variant enum，`#[serde(rename)]` | ✅（如 prompt mode queue/steer、mediaType） |
| object-tagged-union（共享 const 判别字段） | `#[serde(tag)]` 内标记 enum，struct variants | ✅（prompt content text/image/file、page address session/subagent） |
| nullable（anyOf null + X） | `Option<X>` | ✅ |
| opaque 递归签名（anyOf null/string/number/bool×2/array/object + `$ref`） | `serde_json::Value` | ✅（page records 的 event.data 等） |
| array | `Vec<T>` | ✅ |
| object 无 properties 有 additionalProperties | `HashMap<String, T>` | ✅（实现，三端点未触发） |
| const 标量（如 `accepted: {const true}`） | 底层类型（bool），**丢失恒等校验** | ✅ 有意为之，见 §3 |
| `{args:{<wire>:…}}` 包装 + typed fn | 每端点一个 `fn(client, &Req) -> Result<Res>` | ✅（wire 名取自 parameters[].wire） |

## 3. 非机械因素（必须人工覆盖表，这是 codegen 的真实成本）

1. **整数性擦除**：JSON Schema 只有 `number`，zod int 不输出 format。seq/throughSeq/maxMessages 等
   语义上是整数（且服务端校验 "must be an integer"——实证），时间戳是浮点 ms。原型用
   `INT_FIELDS` 名字覆盖表（seq/throughSeq/beforeSeq/maxMessages/minMessages/minTurns/atSeq/updatedAt → i64，
   其余 number → f64）。名字撞车风险低，但这是一张**需要维护的人工表**。
2. **stream vs unary 不可辨**：契约里 invocation 全部 `{"kind":"direct"}`。哪些端点开 mux 流、
   哪些走 unary POST 需要人工表（按命名+实证：session/follow、session/control、workspace/follow、
   terminal/follow、job/follow、account/watch、account/watchExpiry、workspaceFiles/changes）。
3. **lookup 参数**：14 个端点（terminal/*、workspaceFiles/*、fileReferences/list）有 `source:lookup`
   参数（agentId/workspaceFileScopeId）——它们进 `{args:{…}}` 的铺平方式实证不足，
   Phase 2 用不到 terminal/workspaceFiles 时可暂缓。
4. **validation 损耗（有意接受）**：const 字段退化为底层类型、 branded 退化为 String——客户端
   只是反序列化服务端输出 + 序列化请求，服务端自身做边界校验（实证：`gateway/input-invalid`、
   `gateway/bad-request` 错误信息质量很好），客户端重复校验无价值。
5. **serde tag 与 skip_serializing 的交互**：已验证无冲突。enum variant 字段不能带 `pub`（E0449）——
   生成器已处理。
6. **zero-param 端点**（15 个）：payload 必须 `{args:{}}`，多传 `request` 字段反而报
   `gateway/arguments-invalid`（实证）。生成器按 parameters 为空特判。

## 4. 原型验证证据（2026-11-29，真实 home + stepfun/step-5-preview）

`cargo run -p dsh-wire --example wire_codegen_probe`：

```
== generated session_create ==
empty request serializes to: {}                                    ← Option 字段全 skip，形状正确
create ok: sessionId=session-96f2c52a-… agentPreset=Some("standard")
== generated session_prompt ==
prompt serializes to: {"content":[{"type":"text","text":…}],"mode":"queue",…}   ← tagged union 正确
prompt accepted=true
== generated session_page ==
page: records=3 hasMore=true
generated seqs=[15, 16, 17] manual seqs=[15, 16, 17] equal=true    ← 生成/手写类型结果一致
```

## 5. 对 Phase-2 全量 codegen 的建议

- **做**。预期收益：72 端点类型面一次覆盖，上游契约漂移时 `dump-contract.mjs` 重跑 +
  codegen 重生成 + git diff 审查即可吸收（计划文档第 7 节设想的流程成立）。
- 形态：保持 Python 生成器（无构建期依赖、diff 友好）；生成物提交进仓库（不用 build.rs 运行时生成），
  审查 diff 就是契约漂移审查。
- 覆盖表集中一处：int 字段名、stream/unary 分类、lookup 参数铺平方式、4+1 残缺端点手写补丁。
- 类型冗余命名用 namespace-method 层级（原型已用 `SessionCreateRequest` 风格，碰撞已避免）。
- 手写的 `types.rs`（本 crate 现有）与生成面关系：Phase 2 初期手写面是已验证的紧致子集，
  全量 codegen 落地后以生成面为准、手写面瘦身为例行封装。
