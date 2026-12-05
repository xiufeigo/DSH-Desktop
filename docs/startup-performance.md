# DSH node 启动性能诊断与优化记录

状态：已完成第一轮实现，并完成第二轮「产物优先 + 打包内置 desktop boot 入口」（2026-12-05）。本文记录 2026-12-04 与 12-05 在本机 Windows 环境得到的启动链路数据、根因判断、已落地优化和剩余风险。测量对象是 `0.2.2-rc.5` 上游载荷和本仓库的 Windows wrapper。

## 结论

node 进程本身不是瓶颈。空 `node -e` 进程退出只需要约 40ms。慢的是 dsh 应用 boot，主要成本是 ES module graph 的解析、文件系统调用和编译。

第一轮已经落地两项优化：

1. native、WSL、CLI 三条 node 启动路径都加了 `--expose-internals`。
2. payload staging 阶段生成 installation runtime resolution cache，避免每次启动重新扫描 587 个安装闭包包。

在本机 staged payload 上，resolution cache 的直接效果是：

- 构建期对照扫描：252.0ms fresh → 11.1ms cached。
- 8 组交错端到端 benchmark 合并中位数：ready 2811.4ms → 2436.9ms，少约 374ms。
- 同一批早期实验里 `--expose-internals` 另省约 89ms。

不同日期和系统负载下绝对值会漂移约 200ms，endpoint 数据噪声尤其大。因此这些数字应理解为本机量级：第一轮合计大约省 0.4–0.5 秒，不是精确承诺。

## 测量方法

benchmark 脚本在 `.work/bench-dsh-startup.mjs`。它用与 GUI 相同的参数启动 node：

```text
node --expose-internals bin.js --profile web --no-open --host 127.0.0.1 --port 0
```

脚本记录四个时间点：

- `spawnMs`。`node.exe` spawn 完成。
- `firstStdoutMs`。第一条 stdout 到达。
- `endpointMs`。stdout 出现 `dsh web: http://127.0.0.1:<port>`。
- `readyMs`。HTTP 页面返回并包含 `__DSH_BOOT__`。

不同日期和系统负载下的绝对值会漂移。只有同一组交错运行的 A/B 数据适合直接比较。

## Baseline 与 profile

repo 开发树的 baseline 约为 endpoint 3862ms、ready 4217ms。staged production payload 的 baseline 约为 endpoint 2365ms、ready 2783ms。

两个树不是同一个测量面。repo 开发树有 95,383 个文件和 68 个 zod 副本；staged payload 有 14,920 个文件和 2 个 zod 副本。`scripts/prepare-payload.mjs` 已经把多数重复的 zod hoist 到 `@deepseek-ai/node_modules/zod`。

staged payload 的 cpuprofile 覆盖约 2792ms。靠前的 self time 是：

| 函数 | self time |
|---|---:|
| `compileSourceTextModule` | 205ms |
| `existsSync` | 189ms |
| `internalModuleStat` | 169ms |
| `requireBuiltin` | 156ms |
| `readFileUtf8` | 154ms |
| `lstat` | 114ms |
| `realpath` | 100ms |

完整 profile 分析在 `.work/startup-prof-staged/summary.json`。

resolution cache 后的 profile 里，`createRuntimeResolution()` 已经从 top-total 中消失；剩余前列变成 `internalModuleStat` 239ms、`compileSourceTextModule` 218ms、`lstat` 158ms、`readFileUtf8` 130ms。这说明第一轮缓存命中了目标，剩余瓶颈是 active runtime module graph 本身，而不是 installation closure 预扫描。见 `.work/startup-prof-resolution-cache/summary.json`。

## Runtime resolution 根因

`composeProfile()` 在挂载插件树前调用 `createRuntimeResolution()`。这个调用从 `@deepseek-ai/dsh/package.json` 开始递归扫描 dependencies、peerDependencies 和 optionalDependencies。

实测结果：

- installation scope 有 587 个 package entries。
- 同进程重复扫描需约 191–247ms。
- 在完整 boot profile 里，`createRuntimeResolution()` 的 total time 约 413ms。
- 根包 `@deepseek-ai/dsh` 直接依赖 91 个包，其中包含 experimental 和 optional bundles。

web profile 只选择 `@deepseek-ai/dsh-base` 和 `@deepseek-ai/dsh-web-app`，但 installation resolution 仍会扫描完整依赖闭包。disabled 的 loader entries 不会 import 插件模块，所以 optional bundles 不是通过「插件被执行」拖慢启动；它们主要通过依赖闭包扫描和 node_modules 文件树规模影响启动。

测量 artifact 是 `.work/resolution-probe-result.json`。

## 已实现：resolution cache 包装转换

实现入口是 `scripts/optimize-payload-resolution.mjs`，由 `scripts/prepare-payload.mjs` 在裁剪、zod hoist 之后自动运行。

设计要点：

1. 原始 `@deepseek-ai/dsh-app-boot` 包保持原位、逐字不变。
2. 构建脚本复制一个最小运行副本到 `@deepseek-ai/node_modules/@deepseek-ai/dsh-app-boot`。Node 的正常 scoped node_modules 解析会优先命中这个副本。
3. 构建脚本只修改这个生成的 shadow copy，在里面给 `collectInstallationScopePackages()` 加一个 cache fast path。
4. cache 写入 `app/node_modules/.dsh-installation-resolution.json`，当前为 586 行 payload 内部 entry，约 86KiB。
5. cache entry 全部存相对路径，运行时按实际安装根目录 rebase。
6. cache 只覆盖 installation scope；profile scope、profile 插件、worker structured clone 和 refresh 流程仍走 upstream 原逻辑。

这不是手工维护的 patch 文件，也不是直接改 checkout 里的 upstream 包。它是每次打包重新生成、上游结构漂移就 fail-fast 的 packaging overlay。

### 运行时回退

以下情况会静默回退到 upstream 原始扫描，保证正确性优先：

- `DSH_RESOLUTION_CACHE_DISABLE=1`。
- 当前 profile 有 skipped bundles。
- 安装根目录经过 symlink，路径 canonicalization 可能改变语义。
- cache 缺失、JSON 损坏、格式不对、entry 太少或版本不匹配。
- entry 形状非法、路径越出安装根或是绝对路径。

运行时故意不对 586 个 entry 逐一 `existsSync`，否则会把省下的文件系统成本再吃回去。正确性验证放在构建期。

### 构建期验证

`optimize-payload-resolution.mjs` 做两类 fail-fast 验证：

1. upstream 源码 shape 检查：目标函数、调用点和注释 anchor 必须完全匹配；上游升级后 shape 漂移会让打包失败，而不是 silently 生成错误 patch。
2. 行为对照：先生成 fresh scan，再用 cache 重算 resolution；payload 内部 entries 必须逐项一致，cached path 还必须显著快于 fresh path。

`scripts/payload-contract.mjs` 进一步检查：

- cache 格式、entry 数量和 dsh 版本。
- 每个 entry 的 package manifest 存在，name/version 与 cache 一致。
- declarer manifest 存在。
- 原始和 override 两份 `dsh-app-boot` 同时存在。
- `@deepseek-ai/dsh` 实际 resolve 到 override copy。
- override copy 中存在 cache fast path marker。

在 `.work` 开发 staging 里，有一个 upstream optional package 会从仓库根部的宿主 `node_modules` fallback 被扫到。cache 生成时有意忽略这种 payload 外 entry，因为发行安装包是密封的；构建对照也只比较 payload 内部 entries。

## 已实现：`--expose-internals`

以下启动路径都加了 `--expose-internals`：

- `crates/dsh-gui/src/main.rs` native backend。
- `crates/dsh-gui/src/wsl.rs` WSL backend。
- `crates/dsh-cli/src/main.rs` CLI launcher。

`@deepseek-ai/cordis-plugin-loader` 显式支持这个 fast path。收益有限，因为 `@deepseek-ai/dsh-app-boot` 仍直接通过 `node-addon-require-builtin` 读取 Node internals，但它是低风险改动。

`scripts/verify-payload.mjs` 的 web smoke 也改为使用同一参数，确保 verification 跑的是真实启动形状。

## 端到端结果

两组交错实验，每组 4 次 fresh/cache 对照，且两边都带 `--expose-internals`：

| 数据组 | fresh ready 中位数 | cache ready 中位数 | delta |
|---|---:|---:|---:|
| 第一组 | 2800.0ms | 2353.1ms | -446.9ms |
| 第二组 | 3130.2ms | 2557.6ms | -572.6ms |
| 合并 8 次 | 2811.4ms | 2436.9ms | -374.4ms |

第二组有明显系统噪声和离群值；合并 median 更保守。原始数据在：

- `.work/resolution-cache-ab/summary.json`
- `.work/resolution-cache-final-ab/summary.json`
- `.work/resolution-cache-pooled-summary.json`

构建期 cache probe 在 `.work/optimize-resolution-final.log`：252.0ms fresh → 11.1ms cached。

## 已否定或暂缓的方向

### `NODE_COMPILE_CACHE`

不建议现在做。repo tree 中约省 250ms，但 staged payload 只约省 38ms。它处理的是编译成本，不处理更大的 resolution 和文件系统成本。实验 cache 目录有 1400 个文件、约 12MiB，还出现过一次 readiness timeout。portable compile cache 还要处理生成、失效、只读安装目录和版本绑定，复杂度不匹配收益。

### `--preserve-symlinks`

暂缓。本机实验有约 139ms 信号，但当前 repo 和 staged payload 都没有 symlink，因此机制不够清晰。未来如果用户通过 symlink 安装本地插件，`--preserve-symlinks` 会改变 module identity；同一物理包可能变成多个 module instance，native addon 也可能重复加载。这个参数不应该和 `--expose-internals` 混在一起上线。

### runtime module customization hooks

做过空 hooks 对照实验：仅注册 customization hooks 就让 median 从约 2717ms 变慢到约 3101ms。也就是说，运行时 hooks 自身的 loader 开销已经吃掉了 resolution cache 可能省下的时间。这个方向不适合做启动优化。

### 打包 active runtime module graph

暂不在 downstream 做。普通 esbuild bundle 很可能破坏以下内容：

- cordis loader 的运行时动态 specifier。
- package/importer identity。
- `import.meta.url` 资源定位。
- worker 入口。
- Node internals patching。
- runtime `pnpm add` 插件安装。
- HMR 的文件级身份语义。

真正的大收益仍然需要 upstream 架构改造：把 installation resolution 变成可序列化 manifest、按需扫描、或懒加载 active runtime graph。downstream 可以继续做封装和验证，但不应该假装能安全重写整个插件图。

## 额外修复

`scripts/fetch-node.mjs` 在 Windows 上现在显式调用 `%SystemRoot%\System32\tar.exe`。原因是 Git Bash 的 `/usr/bin/tar` 是 GNU tar，既不能读取 Node 的 zip 发行包，又会把 `C:\...` 解释成远程主机；而 Windows 自带 bsdtar 可以处理 zip。这是运行 `prepare-payload` 时暴露出来的构建阻塞问题。

## 验证结果

已完成：

- `npm test`：4/4 通过。
- `node scripts/prepare-payload.mjs win`：成功，staged 14930 files / 477.2 MiB。
- `node scripts/verify-payload.mjs win .work/payload-win`：contract、Node、native module、web smoke 全部通过。
- resolution cache 端到端 benchmark：ready median 约少 374ms。
- `cargo check`：dsh-cli 与 dsh-gui 都通过。dsh-gui 检查前需要临时补齐 pack 才会生成的 `payload/` 与 `icons/` 资源；临时资源已在检查后删除。

## 真实 GUI 二进制验证

`dist/DSH-Desktop-Setup-0.2.2-rc.5.1.exe` 已构建，大小 112MB。直接运行 `crates/dsh-gui/target/release/dsh-gui.exe`，用同一个二进制做 3 次 cache/fresh 交错对照。`DSH_RESOLUTION_CACHE_DISABLE=1` 只禁用 resolution cache，两边都保留 `--expose-internals`。

| phase | cache median | fresh median | delta |
|---|---:|---:|---:|
| server_listening | 2253.7ms | 2338.2ms | -84.5ms |
| backend_ready | 2379.4ms | 2655.3ms | -275.9ms |
| interactive | 3034.4ms | 3323.3ms | -288.9ms |

artifact 在 `.work/gui-startup-ab2/summary.json`。这个真实 GUI 结果和 staged node benchmark 的方向一致，但 server_listening 的 delta 更小，因为 GUI 还有 webview 创建、代理初始化、页面导航和前端 interactive 成本。

## 第二轮：产物优先 + 打包内置 desktop boot 入口（2026-12-05）

### 问题

第一轮的 resolution cache 只存在于打包产物里。真实 shell 的 spawn 计划却硬编码 repo 开发树（`DSH_BIN`、`DESKTOP_BOOT_JS` 两个常量），而 repo 树里既没有 shadow 副本 `@deepseek-ai/node_modules/@deepseek-ai/dsh-app-boot`，也没有 `.dsh-installation-resolution.json`。结果是真实 shell 加载未打补丁的原版，fast path 代码根本没被加载，第一轮优化在真实 shell 里等于没开。

### 实现

1. `scripts/payload-boot-desktop-profile.mjs`（新）：与 `scripts/boot-desktop-profile.mjs` 同构，但 `createRequire` 锚在 `<app>/node_modules/@deepseek-ai/dsh/package.json`，因此解析到 shadow 副本与 cache。`scripts/prepare-payload.mjs` 在写 manifest 之前把它拷到 `<payload>/app/boot-desktop-profile.mjs`。
2. `scripts/payload-contract.mjs`：新增 `assertDesktopBootEntry()`，fail-fast 校验入口存在、锚点正则与两个 specifier（`@deepseek-ai/dsh/profile-boot`、`@deepseek-ai/dsh-app-boot`）；`collectFacts` 记录 `desktopBootEntry`；`verifyPayloadContract` 增加 staging 后被改动的比对。
3. `scripts/verify-payload.mjs`：新增 `smokeDesktopBootEntry()`，用隔离 DSH_HOME 加最小 desktop profile（bundles 只有 base 与 web-app，patch 与 cordis 配置为空）实跑一次入口，遥测指向 `127.0.0.1:9`。
4. `rune/apps/dsh-shell/src/net.rs`：新增 `payload_app_dir()`（`DSH_PAYLOAD_APP_DIR` → exe 同级 `app/`，即 `pack-rune.mjs` 的发布布局）与 `payload_dsh_bin`、`payload_desktop_boot_js`、`payload_node_exe`、`resolve_desktop_boot_js_with`。

解析顺序：

| 项 | 顺序 |
|---|---|
| dsh bin | `DSH_BIN_JS` → 产物 `app/node_modules/@deepseek-ai/dsh/lib/bin.js` → repo 开发树 → 全局 npm → repo 常量兜底 |
| desktop boot 入口 | `DSH_DESKTOP_BOOT_JS` → 产物 `app/boot-desktop-profile.mjs` → repo `scripts/boot-desktop-profile.mjs` |
| node | `DSH_NODE_EXE` → 产物 `<payload>/node/node.exe` → exe 同级 `node/` → PATH `node` |

本机没有 bundled `app/` 且不设环境变量时，行为与改动前完全一致（repo 开发树），dev 流程不受影响。

### 真实 shell 端到端验证

用重建后的 `rune/target/release/dsh-shell.exe`（固定工具链 1.97.1）跑真实启动。探针经 `NODE_OPTIONS=--import` 注入，只旁路观察，不改任何 boot 入口。计时臂不注册任何 hook；事实臂才注册 ESM resolve hook，直接看实际加载的 app-boot 文件。

计时臂（3 轮交错加 1 轮预热，单位 ms，括号内为区间）：

| 臂 | endpoint | ready | wall |
|---|---:|---:|---:|
| 默认（repo 树） | 4284 (4231–4323) | 6185 (6107–6227) | 6335 (6253–6387) |
| 产物优先（只设 `DSH_PAYLOAD_APP_DIR`） | 2324 (2312–2332) | 3926 (3919–3939) | 4057 (4052–4068) |
| delta | -1960 (-45.8%) | -2259 (-36.5%) | -2278 (-36.0%) |

三个口径的区间都不重叠。

解析证据（进程内 `argv` 与 `execPath`，加 resolve hook 直接观察）：

| 臂 | `argv[1]` | node | 实际加载的 `dsh-app-boot` |
|---|---|---|---|
| 默认 | repo `scripts/boot-desktop-profile.mjs` | `C:/Program Files/nodejs/node.exe` v24.18.0 | 原版，无 fast path，无 cache 文件 |
| 产物优先 | `<payload>/app/boot-desktop-profile.mjs` | `<payload>/node/node.exe` v24.23.0 | shadow 副本，含 fast path，cache 在场 |
| 显式覆盖（`DSH_PAYLOAD_APP_DIR` 加 `DSH_DESKTOP_BOOT_JS`） | repo 脚本 | 产物 node | 原版 |

产物优先臂 9 次 app-boot 导入全部落在 `<payload>/app/node_modules/@deepseek-ai/node_modules/@deepseek-ai/dsh-app-boot/lib/index.js`，`skippedBundles` 为空。三臂窗口都起来（`MainWindowHandle` 非 0），无残留 node 进程，启动前没有其它 dsh-shell。

口径与注意：

- `ready` 是 banner URL 的首个 HTTP 响应。真实 desktop profile 下裸 GET 返回 401（shell 自己走 `dsh_wire::authenticate`），不等于前端可用；两臂同口径。
- 事实臂注册 resolve hook 本身会拖慢 boot（repo 臂 ready 8317ms，计时臂 6185ms），所以计时只用无 hook 的臂。
- 产物臂同时换掉了 node（v24.23.0 对 PATH v24.18.0），delta 里包含这部分。
- 验证全程把遥测指向 `127.0.0.1:9`，只按自己拉起的 PID 杀进程。

### 本轮验证结果

- `cargo test -p dsh-session -p dsh-shell`：dsh-shell 103 passed / 0 failed（原 101，新增 `resolve_desktop_boot_js_with_prefers_override_then_payload_then_repo` 与 `payload_paths_match_pack_rune_layout`，`resolve_dsh_bin_with_*` 改名并覆盖产物顺序）。
- `npm test`：4/4。
- `node scripts/prepare-payload.mjs win .work/payload-win`：staged `app/boot-desktop-profile.mjs`，14931 files / 477.2 MiB，resolution cache 586 rows（198.3ms fresh → 8.1ms cached）。
- `node scripts/verify-payload.mjs win .work/payload-win`：contract、bundled Node v24.23.0、`dsh --version`、node-pty smoke、web smoke、desktop boot entry smoke 全部通过。
- rustfmt：本次改动的行段已 `--edition 2024 --check` 干净。`net.rs` 仍有大量既有格式漂移（与 HEAD 逐字相同），没有做整文件 `cargo fmt`，以免改动他人未提交代码。

## 复现命令

生成 staged payload：

```powershell
node scripts/prepare-payload.mjs win .work/payload-win
```

验证 payload：

```powershell
node scripts/verify-payload.mjs win .work/payload-win
```

运行一组 benchmark：

```bash
BENCH_NODE_EXE='C:/sensorsdata/main/program/DSH-Desktop/.work/payload-win/node/node.exe' \
BENCH_DSH_BIN='C:/sensorsdata/main/program/DSH-Desktop/.work/payload-win/app/node_modules/@deepseek-ai/dsh/lib/bin.js' \
./payload/node/node.exe .work/bench-dsh-startup.mjs 1 --expose-internals
```

禁用 cache 做对照：

```bash
DSH_RESOLUTION_CACHE_DISABLE=1 ./payload/node/node.exe .work/bench-dsh-startup.mjs 1 --expose-internals
```

真实 shell 的产物优先验证（探针 `.work/real-shell-probe.mjs` 与 `.work/real-shell-probe-hook.mjs`，驱动 `.work/real-shell-payload-first.mjs`）：

```powershell
node .work/real-shell-payload-first.mjs 3 warmup   # 计时臂 3 轮交错，加事实臂
node .work/real-shell-payload-first.mjs 0           # 只跑事实臂
```
