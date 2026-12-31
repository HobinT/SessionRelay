# SessionRelay 实现状态（v0.1 垂直切片）

> 2026-12-25 · Windows 优先验证  
> 目标设计见 [product-design.md](product-design.md)；本文只记录**已经写进代码并能验证**的部分。

## 1. 当前能运行的形态

| 形态 | 入口 | 状态 |
|---|---|---|
| 桌面程序 | [`scripts/dev.ps1`](../scripts/dev.ps1) / [`scripts/build.ps1`](../scripts/build.ps1) | Tauri 2 壳、自定义标题栏、本地实时数据、导出可用 |
| 独立 CLI | `cargo build --bin sessionrelay` 后的 `sessionrelay.exe` | scan / export / handoff / inspect / verify / import / agent-host projects/tree/export/verify/import 可用 |
| 浏览器设计稿 | [ui-demo/SessionRelay-UI-Demo.html](../ui-demo/SessionRelay-UI-Demo.html) | 保持独立可点击演示；不读写真实会话 |

实际运行的 Tauri 界面（合成夹具、未读取真实会话）：

![Tauri 实际运行界面：概览](screenshots/tauri-live-dashboard-after-export.png)

![Tauri 实际运行界面：会话详情](screenshots/tauri-live-session.png)

![Tauri 实际运行界面：VS Code Agent Host 项目树与导入预演](screenshots/tauri-live-agent-host.png)

## 2. 代码结构

```text
crates/
  relay-core/        AgentId、会话摘要、源配置、发现上下文
  relay-ir/          规范化 IR、块类型、交接 Markdown 渲染
  relay-archive/     .relaypack 写入/读取/校验（ZIP + SHA-256 manifest）
  relay-adapters/    Claude Code、Pi、Codex 与 DeepSeek Harness（当前 v4）的只读解析器；从原生 JSONL 构建 IR
  relay-agent-host/  VS Code Agent Host 项目/session/peer-chat 发现、项目级 .relaypack（agent-host/1）与导入
  relay-engine/      扫描、捕获、导出、交接、导入计划与写入事务
  relay-cli/         sessionrelay 命令行
src-tauri/           Tauri 2 桌面壳、IPC 命令、窗口控制
ui-demo/             设计稿前端；同一套界面在 Tauri 中进入 live 模式
scripts/             dev/build/test 脚本、图标生成
```

当前前端沿用设计稿的**原生 HTML/CSS/JS**（无框架、无外部依赖、无构建器），Tauri 以 `withGlobalTauri` 注入 IPC，`ui-demo/native-bridge.js` 在桌面环境中把 IPC 接到界面。这样可以先验证设计与真实数据，而不把时间消耗在前端工具链迁移上；后续仍可将同一套组件迁移到 React/TS。

### VS Code Agent Host（项目导出、导入核心、桌面端与隔离 Agents 窗口会话树验证已实现）

VS Code 智能体窗口中的 Agent Host 会话树由 Agent Host 自己的数据库管理，不在 Claude JSONL 中。已新增 `relay-agent-host` crate 和 CLI：

```powershell
sessionrelay agent-host projects
sessionrelay agent-host tree --project "<项目路径或唯一标题>"
sessionrelay agent-host export --project "<项目路径或唯一标题>" --output ".\project.agent-host.relaypack"
sessionrelay agent-host verify ".\project.agent-host.relaypack"
sessionrelay agent-host import ".\project.agent-host.relaypack" --target-project "<目标项目路径>"
sessionrelay agent-host import ".\project.agent-host.relaypack" --target-project "<目标项目路径>" --apply
```

项目导出会按选中项目过滤 `agent-host.db`，收集顶层 session、逐 chat、peer backing、SDK 数据目录、Claude 原生转录/子代理文件及 `localAgentHost.cachedSessions.v5` 缓存，并以 SQLite 一致快照 + 流式 ZIP 写入。当前默认只导出非 external 会话，`--include-external` 可切换。

导入默认只预演，要求目标项目目录已存在、目标机 Agent Host 已初始化（`agent-host.db` 的 schema 为 22），并检测冲突：目标 session identity/缓存已有、中央库主键冲突、目标文件/目录已存在。`--apply` 前默认要求 VS Code 及 copilot-runtime 已关闭；`--allow-running` 只用于明确知情的高级场景。写入前备份目标 `agent-host.db`、`state.vscdb` 及相关 sidecar，写入中失败会清理本次新文件并恢复数据库。实现包含：目标项目路径映射，payload/chat metadata 的 JSON 路径改写，中央库与 session.db 路径字段改写，Claude 转录 JSONL 每行顶层 `cwd` 按目标项目路径改写，`payload_hash`、`sessionStorageCatalogHash`、chat `metadata_hash`、snapshot `acknowledged_hash` 重算，Agents 缓存 `workingDirectoryKeys`/`workingDirectoryScopeIds` 重建后合并，以及导入后哈希/计数/数据库完整性验证。

导入预演还会检查 Claude 对话正文：若包内有 Claude chat 却完全没有 `claude_transcript` 文件，判定为冲突并拒绝导入；部分 chat 缺少转录时列出警告，并在导出结果中明确提示，避免“导入成功但 chat 为空”。

桌面端统一的 **导入** 页（`ui-demo/views.js` + `ui-demo/app.js`，数据通过 `src-tauri` 的 `native_pick_import_pack`、`native_pick_folder`、`native_import_pack_info`、`native_claude_import_plan/apply`、`native_pi_import_plan/apply`、`native_agent_host_import_plan/apply` 命令）：使用原生文件选择器选择 `.relaypack` 后自动识别 Claude Code / Pi 会话包或 Agent Host 项目包；Claude Code 与 Pi 共用同一套预演→确认→写入流程（Pi 写入按钮与提示按 Pi 文案显示，冲突时同样要求勾选「先备份再覆盖」后重新预演）；Agent Host 用原生文件夹选择器选择已存在的目标项目，先做只读预演，展示冲突/警告/计数，预演通过并勾选确认后才会显示写入按钮。桌面写入命令会再次检测 `Code.exe` / `Code - Insiders.exe` / `copilot-runtime.exe`，仍在运行时拒绝写入。Agent Host 项目浏览/会话树/项目导出入口移到“导出包”页（`native_agent_host_*` 命令），不再作为单独的侧栏分类。

当前限制：Claude 原生转录在导入时会重写每行顶层 `cwd`，但消息正文、附件和历史工具输出中的路径文本保持原样；file-history/session-recovery/session-env 不在包内；工作区级 `chat.ChatSessionStore.index`/`agentSessions.model.cache` 未登记；已在未登录的隔离 VS Code 目标 profile 中验证 Agents 窗口会话树和 peer chat 层级，但继续对话/模型调用尚未验证。详细存储结构、安全边界、算法和设计见 [VS Code Agent Host 方案](vscode-agent-host.md)。

### DeepSeek Harness（v4 只读读取已实现）

- 发现：`DSH_HOME`（默认 `%USERPROFILE%\.dsh`）的 `sessions` 下按工作区/会话目录找出当前代际 `session[.vN].jsonl[.zstd]`；同一会话目录只取最高版本。
- 解析：读取 v4 的多帧 zstd 流，解析标题、工作区、`user/message`、`assistant/message`、`tool/result`、推理/工具调用和图像块；尾部截断或损坏的帧只保留完整前缀并产生诊断。
- 捕获：原生快照写入原始 session 文件及被引用的 `attachments/v1/objects/<prefix>/<sha256>` 文件；规范化 IR 保留用户/助手/工具节点、推理、工具调用、工具结果和附件引用。`system/message`/`developer/message` 作为设置类消息跳过，原始日志仍完整保留。
- 入口：桌面会话库的 DSH 来源、`sessionrelay scan --agent dsh`、`export --agent dsh` 和 `handoff --agent dsh` 共用该 adapter；`--dsh-home` 可覆盖根目录供隔离验证使用。
- 限制：v0–v3 历史格式尚未在 Rust 中迁移，扫描时产生 `dsh_unsupported_format` 诊断；DSH 原生写入/桥接插件尚未接入；子会话目前按独立 session 发现，父会话捕获不递归合并子会话。
- 桌面验证时还修正了 `AgentId` 的 serde 名称与 `as_str()` 不一致（例如旧输出 `deep-seek-harness`、`vs-code-copilot`）导致 Tauri 来源映射错误；现在 serde 使用稳定名称，旧的 hyphen 形式仍可作为别名反序列化。

### Codex（只读读取已实现）

- 发现：`CODEX_HOME`（默认 `%USERPROFILE%\.codex`）的 `sessions/` 下的 `rollout-<timestamp>-<uuid>.jsonl[.zst]`；旧版本产生的同级 `archived_sessions/` 以独立来源「Codex 归档」登记。
- 标识：会话 id 取文件名 UUID。`session_meta.session_id` 在 fork / resume / 子代理文件间大量复用（真实存储中 394 个文件只有 39 个不同 id，单个 id 最多重复 148 次），文件名是唯一稳定身份。
- 解析：`.zst` 透明解压，压缩尾损坏时保留完整解码前缀并产生 `codex_truncated_zstd_tail` 诊断；单个文件解析失败降级为 `codex_scan_failed` 诊断，不影响其余会话。运行中 Codex 锁定的活动文件也能共享读取。
- 映射：`response_item/message` 按角色映射（含图像内容块 → 附件）；`reasoning` 保留摘要与加密内容标记；`function_call` / `custom_tool_call` 及其输出映射为工具调用/结果；`compacted`、`turn_context` 与 `thread_settings_applied` 的模型更新进入 IR；`token_usage_record` / `world_state` 跳过。`<environment_context>`、`# AGENTS.md instructions`、`>>> RETAINED USER INSTRUCTIONS`、`Host notice:` 等注入上下文不计入用户轮次、不参与标题选择。
- 捕获：原生文件按磁盘原始字节入包（`.zst` 保持压缩并照常校验），规范化 IR 为线性 parent 链；`SourceRef` 记录 `rollout_jsonl`、`history_mode` 与 `cli_version`。
- 入口：桌面会话库的 Codex 来源、`sessionrelay scan --agent codex`、`export --agent codex` 与 `handoff --agent codex` 共用该 adapter。
- 限制：L0 回导未接入（Codex rollout 没有官方写入规范）；桌面导入页识别到 Codex 会话包时明确提示「L0 导入将在后续版本接入」。缺少 `session_meta` 的文件不视为会话；`session_index.jsonl` 存在双重编码乱码，不作为标题来源。

## 3. 能力矩阵（当前实际值）

| 来源 | 读取/扫描 | `.relaypack` 导出 | 交接 Markdown | 原生回导 |
|---|---|---|---|---|
| Claude Code | 已实现 | 已实现 | 已实现 | **L0**（CLI + 桌面端；带计划/冲突/备份/回读验证） |
| Pi | 已实现 | 已实现 | 已实现 | **L0**（CLI + 桌面端；带计划/冲突/备份/回读验证） |
| Codex | 已实现（rollout jsonl / zstd，含归档目录） | 已实现 | 已实现 | 未接入（计划走 L0） |
| DeepSeek Harness | 已实现（当前 v4） | 已实现 | 已实现 | 未接入（计划走桥接） |
| Hermes Agent | 未实现 | — | — | — |
| WorkBuddy | 未实现 | — | — | — |
| ZCode | 未实现 | — | — | — |
| VS Code Copilot | 未实现 | — | — | — |
| VS Code Agent Host（Claude provider 已实测） | 项目/session/chat 树发现（CLI + 桌面端） | `agent-host/1` 项目包（CLI + 桌面端） | — | **CLI + 桌面端项目级导入**（计划/冲突/备份/路径映射/派生哈希/回读校验；隔离 VS Code Agents 窗口会话树验证通过；桌面导入页自动识别项目包并使用原生文件/文件夹选择器） |

桌面界面目前会列出全部 8 类来源，但除 Claude Code、Pi、Codex 与 DeepSeek Harness 外都会标记为“未接入”。这不是能力宣称；界面中的来源状态来自 Rust 引擎返回的 `supportedAgents` 与发现结果。

### 已实现的安全行为

- 源会话始终只读；导出和回导不改写来源文件。
- `.relaypack` 包含 `manifest.json`、规范化 JSON 与原生文件；每个内容文件记录 SHA-256 与大小，读取/校验时重新计算。
- Claude / Pi L0 回导先生成计划，计算目标目录与目标文件；默认遇到已有文件拒绝写入。
- `force` 路径会在覆盖前把已有文件复制为 `*.sessionrelay-backup-<timestamp>`，写入后重新解析目标文件验证会话可读。
- Pi L0 回导把会话 JSONL 写回目标会话根（`--pi-home` 或 `PI_CODING_AGENT_SESSION_DIR`，默认 `~/.pi/agent/sessions`）下的归档原相对路径；归档路径按组件校验，拒绝 `..` 与绝对路径逃逸；若目标根内另有同会话 id 的文件会给出重复告警。
- 写入用同目录临时文件加 rename；写入中途失败会尽力恢复已备份的目标。
- 包中不写入账号、API Key 或系统凭据；测试只使用合成夹具与隔离目录。

## 4. CLI 常用命令

CLI 使用 `--claude-home` / `--pi-home` / `--dsh-home` 覆盖默认存储根目录，便于隔离验证。完整命令可通过 `sessionrelay --help` 查看。在本工作区也可以用 `powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\cli.ps1 ...` 直接编译并运行同一组参数。

```powershell
# 发现来源
sessionrelay --claude-home D:\fixtures\claude --pi-home D:\fixtures\pi doctor
sessionrelay --claude-home D:\fixtures\claude --pi-home D:\fixtures\pi scan
sessionrelay --claude-home D:\fixtures\claude --pi-home D:\fixtures\pi scan --json

# DeepSeek Harness 只读：当前 v4 JSONL/zstd 会话
sessionrelay --dsh-home C:\Users\<you>\.dsh scan --agent dsh

# 导出一个会话
sessionrelay --claude-home D:\fixtures\claude export `
  --agent claude-code --id claude-fixture-0001 `
  --output D:\fixtures\out\demo.relaypack

# 校验、查看 manifest
sessionrelay verify D:\fixtures\out\demo.relaypack
sessionrelay inspect D:\fixtures\out\demo.relaypack

# 生成交接内容
sessionrelay --claude-home D:\fixtures\claude handoff `
  --agent claude-code --id claude-fixture-0001 --to Codex --full

# Claude Code L0：先计划，再应用
sessionrelay --claude-home D:\fixtures\claude-target import `
  --to claude-code D:\fixtures\out\demo.relaypack
sessionrelay --claude-home D:\fixtures\claude-target import `
  --to claude-code D:\fixtures\out\demo.relaypack --apply

# Pi L0：同样先计划再应用，目标根用 --pi-home 覆盖
sessionrelay --pi-home D:\fixtures\pi-target import `
  --to pi D:\fixtures\out\pi-demo.relaypack
sessionrelay --pi-home D:\fixtures\pi-target import `
  --to pi D:\fixtures\out\pi-demo.relaypack --apply
```

当前导出只支持**一次一个会话**；`.relaypack` 格式本身可以容纳多个会话。多选导出在桌面端会只保留第一个并提示。

## 5. 桌面端（当前范围）

已接通：

- 启动时扫描本机 Claude Code、Pi 与 DeepSeek Harness（DSH 当前 v4）；扫描按会话文件并行，DSH 列表扫描只提取摘要字段而不构建完整消息树；CLI 与桌面端使用 mimalloc 降低大量 JSON 解析时的分配器竞争。本机 169 个会话（约 1.3GB）实测全量扫描从约 21 秒降至约 4 秒（首次运行可能约 6 秒），标题/轮次/工具/附件/诊断摘要与优化前一致；
- 概览统计、来源状态、会话库、会话详情；
- 会话详情按需读取，不把全部历史预加载到列表；
- 导出向导（仅“本机备份”，实际生成未加密 `.relaypack`）；
- 交接弹窗：由已加载的真实消息生成可编辑 Markdown，可复制/下载；
- 窗口最小化/最大化/关闭/拖动；
- 导出结果写入 `文档\SessionRelay\exports\`，并在界面中显示实际文件路径与大小；
- 诊断页展示真实读取适配器与能力范围；不能写入的路径明确显示“未接入”；
- **导入页**：原生文件选择器选择 `.relaypack`，自动识别 Claude Code 会话包与 Agent Host 项目包；Claude Code L0 支持预演、冲突检查、备份覆盖、确认写入和写入后验证；Agent Host 项目包用原生文件夹选择器选择目标项目，预演通过并确认后写入（写入前检测 VS Code 进程）。
- Codex 会话包在选择后会被明确识别，并提示当前仅支持扫描与导出、L0 导入将在后续版本接入。
- **导出包页的 Agent Host 项目入口**：项目列表、按需展开的 session → default/peer chat 树、导出项目包；项目包导入统一在导入页完成。
- **会话页的 VS Code 来源**：live 扫描完成后自动读取 Agent Host 项目与 tree，把可见、未归档且非 external 的 chat 以 VS Code 来源的只读行并入会话列表（可搜索、可按来源筛选、计入总数与侧栏计数）；详情页展示项目 / session / chat 位置与可迁移性说明，并提供一键跳转到「导出包 → Agent Host」并自动展开所属项目。这类行是只读索引，不支持单会话导出与交接（会提示改走项目级导出）。

尚未接入桌面端：

- Agent Host 与 Claude Code 的导入已统一接入导入页；尚未支持其他来源单会话包的 L0 导入与批量导入；
- 加密、脱敏、密钥扫描、对外分享模式；
- 常规来源的多会话导出与批量操作（Agent Host 项目包已支持项目级导出）；
- 其余 4 类来源的读取；
- 除 Claude Code 与 Agent Host 外的桌面端原生写入；
- L1 跨 Agent 原生转换；
- DSH 桥接插件；
- Hermes、WorkBuddy、ZCode、VS Code 原生 Chat/Copilot 的读取器；Codex 已接入只读扫描/导出/交接（L0 回导未接入）；VS Code Agent Host 只读发现、项目导出和项目导入已通过 CLI 与桌面端页面提供。

## 6. 测试与验证记录

- Rust：`cargo test --workspace`，36 个测试通过；覆盖 AgentId（含稳定 serde 名称与旧 hyphen 别名）、IR、归档往返与冲突、Claude/Pi/Codex/DSH 解析、引擎扫描/导出/交接/L0 回导（Claude 与 Pi 各一条往返：计划、冲突拒绝、force 备份、回读验证）、Agent Host 项目/session/peer-chat 发现与项目导出（中央库过滤、session/chat 数据目录关联、Claude 转录、缓存和包校验），以及 Agent Host 导入（只读预演、路径映射、Claude 转录顶层 cwd 改写、catalog/metadata/acknowledged 哈希、缓存键重建、session.db 改写与备份、导入后校验、冲突拒绝与目标不存在拒绝）。DSH 覆盖多帧 zstd、当前代际选择、标题/消息/工具/附件捕获、空会话、历史格式诊断和截断尾帧恢复。Codex 覆盖 rollout 摘要、消息/工具/附件映射、`.zst` 与截断尾容错、非 rollout 文件忽略、以及 `session_meta.session_id` 复用时按文件名区分会话。
- 浏览器交互：30 项断言通过，覆盖会话、导出、交接、导入演示、Agent Host 项目/会话树演示与主题。
- 自适应布局：72 项断言通过；覆盖 9 个路由（含 Agent Host）在 1440、1280、1180、1024、900、760 宽度下无横向溢出、导出弹窗在 1024/760 下不裁切，以及 1280 宽度下超长中文会话标题的省略与“不得压住来源徽章/时间”回归检查。
- Tauri live 模式前端：50 项 mock IPC 断言通过，覆盖实时扫描映射、DSH 来源筛选与映射、Agent Host chat 并入会话页（数量、来源筛选、详情与跳转）、按需加载、真实归档结构的预检、CLI 回退说明、Claude Code / Pi 导入包的自动识别、预演与写入命令分发、Agent Host 项目/树/导出/导入预演与确认、以及窗口控制。
- 实际 Tauri 2 窗口（WebView2 远程调试 + 合成 Agent Host 夹具）Agent Host 链路通过：源 profile 读取项目与默认/peer chat 树、从桌面导出项目包并由 CLI `agent-host verify` 校验；空目标 profile 的桌面预演返回 ready；随后 CLI 将同一包写入隔离目标（使用 `--allow-running`，因为本次验证不能关闭本机 VS Code），桌面刷新后在目标项目路径下显示同一会话与默认/peer chat 树，`agentSessionData` 文件也已落盘。验证过程中没有修改本机真实 VS Code 数据。
- **真实项目隔离 VS Code 1.151.1 profile 验证通过**：只读导出真实项目（含 external 范围 8 个 session、12 个可见 chat / 18 个全部 chat、16 个 session.db、87 个 Claude 转录/子代理文件），导入到新初始化的完整 schema 隔离 profile；预演、写入和校验通过。打开 Agents 窗口后，5 个导入的 internal session 及其 peer chat 显示在目标项目路径下，external session 按目标默认 `showExternalSessions` 设置隐藏但数据已导入。第一次验证发现 Claude-backed internal session 的 workspace 回到源路径（原因是 JSONL 顶层 `cwd` 未映射），修复后重新导入第二个隔离 target profile 复验，全部导入 session 保持在目标路径下。目标 profile 未登录模型，未验证继续对话。
- 实际 Tauri 2 窗口（WebView2 远程调试 + 合成夹具）验证通过：扫描 2 个夹具、会话详情、导出文件写入并从界面返回真实路径、导出包由 CLI 再次校验通过。
- **真实 DSH 只读验证**：本机 `%USERPROFILE%\.dsh\sessions` 的 5 个当前 v4 会话被 CLI `scan --agent dsh` 列出（包括活动会话）；标题、轮次和工具调用数来自会话事件。对其中一个真实会话执行 `export --agent dsh` 生成 `.relaypack` 并通过 `verify`。验证只读取 DSH sessions/attachments，没有写入 DSH 数据。
- **真实 Pi L0 回导隔离验证**：只读导出本机 `~/.pi/agent/sessions` 中的一个真实会话（共 40 个），随后把包写回 `--pi-home` 指定的临时目录：预演路径与归档内原相对路径一致、写入文件与源文件 SHA-256 相同、目标能被 `scan --agent pi` 发现；重复 `--apply` 因冲突被拒，`--force` 生成备份并回读验证通过；在目标根内复制一份同 id 文件后，计划出现「Pi may list the session twice」告警。全程未修改真实 Pi 目录（前后均为 40 个文件）。
- **真实 Tauri 桌面端 DSH 读取验证**：启动新 release 后，来源状态为 Claude 21 个、DSH 5 个（DSH 已连接），总计 26 个会话；DSH 筛选列出 5 个真实会话，打开其中一个会话成功显示 18 条用户消息和 183 个工具调用。验证只读，没有修改 DSH 数据。
- **真实 Codex 只读验证**：`scan --agent codex` 列出本机 `~/.codex/sessions` 与 `archived_sessions` 的 394 个会话（约 520 MB），id 全部唯一、0 诊断，含被运行中 Codex 锁定的 88 MB 活动文件与多个 `.zst` 历史归档；标题与轮次统计过滤了注入上下文。导出两个真实会话并通过 `verify`：115 MB 的 `.jsonl` 大会话，以及 161 KB 的 `.zst` 会话（原生文件保持压缩入包）。验证全程只读，没有写入 Codex 数据。
- 自动化测试、Tauri/UI mock 和合成 Agent Host 端到端验证使用合成夹具（含 DSH 多帧 zstd 夹具）；真实项目的只读导出和隔离 VS Code 验证不修改真实 Agent Host/Claude/DSH 会话数据，临时包、隔离 profile 和目标目录在验证后清理。
- 真实项目只读导出验证：默认 internal 范围覆盖 5 个 internal session、15 个 chat、16 个 session.db 和 85 个 Claude 转录/子代理文件；使用 `--include-external` 时覆盖 8 个 session、18 个 chat、16 个 session.db 和 87 个 Claude 转录/子代理文件。包校验通过；该验证只读取源数据并写入临时包，未修改真实会话。

可重复执行的命令：

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\test.ps1
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\test.ps1 -RustOnly
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\test.ps1 -UiOnly
```

## 7. 构建环境备注

本次验证使用了本机用户级 Rust GNU 工具链（`stable-x86_64-pc-windows-gnu`）和 WinLibs MinGW，没有修改系统级 PATH。release 构建输出位于 `%USERPROFILE%\AgentSessionBuild\target\release\`（`sessionrelay-desktop.exe` 与 `WebView2Loader.dll`）；运行需要 WebView2 Runtime。GNU 工具链在资源链接阶段会给出 `.rsrc merge failure: multiple non-default manifests` 警告，但本机 release 可执行文件已实际启动并通过 live 检查。

本工作区还提供了一个可直接运行的便携目录：`release/`，内含 `sessionrelay-desktop.exe`、`WebView2Loader.dll`、`sessionrelay.exe` 和 `README.txt`。该目录是本地构建产物（已加入 `.gitignore`），重新构建后需要同步更新。

`scripts\relay-env.ps1` 会自动发现的候选路径：

- `%USERPROFILE%\.cargo\bin`
- `%USERPROFILE%\Tools\mingw64\bin`
- 如存在 `%USERPROFILE%\.cargo-relay\config.toml`，会用该 Cargo 镜像配置

工作区路径含中文时，GNU 工具链对中文路径下的链接/资源处理不可靠。脚本会自动把 `CARGO_TARGET_DIR` 指向 `%USERPROFILE%\AgentSessionBuild\target`（ASCII 路径）；Tauri 的 `src-tauri/build.rs` 也会把 Windows 图标临时复制到 ASCII 的 `OUT_DIR` 再交给 `windres`。如果用户目录本身也含非 ASCII 字符，需要手动设置一个 ASCII 的 `CARGO_TARGET_DIR`。

启动桌面端：

```powershell
npm.cmd install
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\dev.ps1
```

打包当前形态（`bundle.active=false`，只生成桌面可执行文件，不生成安装包）：

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\build.ps1
```

## 8. 下一步建议

1. **更多来源的桌面端 L0 导入**：统一导入页已支持 Claude Code / Pi 单会话包与 Agent Host 项目包；后续为 Codex 等新来源接入相同计划/预演/备份/验证流程，并增加导入历史与回滚入口。
2. **安全选项**：敏感信息扫描、脱敏、age 加密；在此之前 UI 必须保持“未加密/未扫描”的显式标注。
3. **大文件与性能**：当前会话捕获会把单个文件读入内存；后续改为流式哈希/写入，并对超大 JSONL 做增量加载。
4. **其余来源读取器**：Codex 已接入只读扫描、导出与交接；后续从 Hermes 开始逐个接入同一 IR。VS Code Agent Host 现在已支持 Claude 的项目级导出/导入，其他 provider 尚未接入。
5. **Agent Host 后续验证**：在已登录的隔离 VS Code profile 中验证会话打开、继续对话、模型调用，并按结果补齐 workspace-level cache、provider 状态和原生文件/文件夹选择器。
6. **版本与真实样本**：继续需要用户提供可脱敏的真实会话和目标软件版本，才能扩展原生写入认证。
