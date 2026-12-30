# SessionRelay（暂定名）· Agent 会话导入导出与接力工具

> 本地优先的 Rust 桌面程序，目标是发现、备份、导出、迁移并继续 Claude Code、Codex、Pi、ZCode、DeepSeek Harness、Hermes Agent、WorkBuddy，以及 VS Code 中的 Agent 会话。

**状态：** 产品与技术设计 v0.1 + 可点击 UI 原型 v0.1 + **可运行垂直切片 v0.1** · 2026-12-25  
**工作名：** SessionRelay（仅项目代号，正式名称需做商标与包名检索）

> **UI Demo：** 直接打开 [ui-demo/SessionRelay-UI-Demo.html](ui-demo/SessionRelay-UI-Demo.html)（单文件、离线、可点击）。按 **1280×800 桌面窗口**设计，并从 760 到 1440+ 宽度自适应；源码、截图和自适应规则在 [ui-demo/](ui-demo/README.md)。
>
> **桌面程序：** 同一套界面已嵌入 Tauri 2，并在桌面环境中接入 Rust 实时数据、会话详情、导出、VS Code Agent Host 项目树/导入预演与窗口控制。当前实际实现范围、限制和复现命令见 [实现状态](docs/implementation-status.md)。

![SessionRelay Tauri 实际界面：概览](docs/screenshots/tauri-live-dashboard-after-export.png)

![SessionRelay Tauri 实际界面：VS Code Agent Host 项目树、聊天结构和导入预演](docs/screenshots/tauri-live-agent-host.png)

## 当前实现（v0.1 垂直切片）

已落地一条真实可运行的链路：

- Rust 工作区：`relay-core`、`relay-ir`、`relay-archive`、`relay-adapters`、`relay-agent-host`、`relay-engine`、`relay-cli`。
- 只读扫描与 `.relaypack` 导出：**Claude Code**、**Pi**、**DeepSeek Harness（当前 v4 JSONL/zstd）**；归档包含 manifest、规范化 IR、原生文件和 SHA-256 校验。
- **DeepSeek Harness 读取**：从 `DSH_HOME`（默认 `%USERPROFILE%\.dsh`）的 `sessions` 下发现当前 v4 会话，解析标题、工作区、用户/助手/工具消息和图像附件；桌面会话库的 DSH 来源可直接浏览，CLI 可用 `--dsh-home` 和 `scan --agent dsh`。DSH 原生写入/桥接仍未接入。
- 上下文交接：CLI 与桌面弹窗都能从真实会话生成可编辑 Markdown。
- **Claude Code L0 原生回导**：计划 → 冲突检查 → 备份 → 写入 → 重新解析验证；CLI 与桌面端“导入”页均可用，桌面端支持原生文件选择器与冲突时备份覆盖选项。
- Tauri 2 桌面壳：自定义标题栏、窗口控制、实时会话库/会话详情、本机导出、诊断页；浏览器中的 UI Demo 仍可独立打开，继续使用虚构数据。
- **VS Code Agent Host（CLI 与桌面端页面均已可用）**：`relay-agent-host` 支持按项目发现 session → default/peer chat 树，导出 Agent Host 中央库、逐 chat 数据、Claude 原生转录和 Agents 窗口缓存；`agent-host import` 默认先预演，校验目标 schema/冲突后，可关闭 VS Code 带 `--apply` 写入。导入支持目标项目路径映射、中央库/payload/chat metadata 改写、catalog/acknowledged/metadata 哈希重算、Agents 缓存合并、目标数据库备份和失败回滚。桌面端统一的 **导入** 页使用原生文件选择器选择 `.relaypack` 后自动识别 Claude Code 会话包或 Agent Host 项目包；Agent Host 项目浏览、会话树与项目导出入口移到“导出包”页，导入页用原生文件夹选择器选择目标项目并预演/确认写入；写入前默认检测并拒绝仍在运行的 VS Code。已在隔离的 VS Code 1.151.1 目标 profile 中验证 Agents 窗口的会话列表与默认/peer chat 层级恢复；目标 profile 未登录时不会验证模型继续对话。
- 其余 5 类来源目前只保留设计/原型展示，读取适配器尚未实现；桌面端不会把它们显示为已连接。

本地启动：

```powershell
npm.cmd install
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\dev.ps1
```

生产构建当前只生成可执行文件，不生成安装包（`bundle.active=false`）：

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\build.ps1
```

本工作区当前已生成便携目录 `release/`：双击其中的 `sessionrelay-desktop.exe` 即可运行（必须保留同目录的 `WebView2Loader.dll`）。该目录同时包含独立 CLI `sessionrelay.exe` 和 `README.txt`。

本工作区使用用户级 Rust GNU 工具链，路径含中文时需要 ASCII 的 Cargo 目标目录；`scripts\dev.ps1`、`scripts\build.ps1` 和 `src-tauri/build.rs` 已处理这一点。测试命令：

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\test.ps1
```

CLI 可以直接从源码运行：

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\cli.ps1 doctor
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\cli.ps1 scan
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\cli.ps1 agent-host projects
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\cli.ps1 agent-host export --project "<项目>" --output ".\project.agent-host.relaypack"
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\cli.ps1 agent-host import ".\project.agent-host.relaypack" --target-project "<目标项目路径>"
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\cli.ps1 agent-host import ".\project.agent-host.relaypack" --target-project "<目标项目路径>" --apply
```

详见 [实现状态](docs/implementation-status.md)。

## 结论先行

1. **不要把所有需求都做成"格式转换"。** 每个 Agent 的会话都有原厂私有的不变量（ID、分支、索引、审批状态、工具调用配对、模型路由），强行互转最容易产生"文件写进去了，但目标 Agent 不认、下次一打开就坏掉"的结果。本方案把能力拆成四层：原样备份（L0）、语义原生转换（L1）、上下文交接（L2）、可读导出（L3）。
2. **先保证"拿得回来"，再追求"无缝续聊"。** L0 和 L2 可以覆盖全部来源；L1 只对经过真实目标版本验证的组合开放，并且在界面中明确显示丢失项。这样既有可靠的日常价值，也不会承诺一个无法兑现的"万能转换"。
3. **VS Code 不是一个独立格式，而是多个会话来源的展示面。** Agent Host 的会话树由 Agent Host 自己的数据库/状态决定，对话正文则可能落在 Claude 等 provider 的原生转录里；Codex 等其他 harness 优先按各自底层存储归并，并在 M0 中按版本验证；Copilot 本地聊天使用自己的 `chatSessions` 存储。工具需要按"来源表面 + 底层存储"关联，而不是把 VS Code 当成一个 Agent。
4. **Rust 负责引擎，不把安全写入写进 UI。** Tauri 2 + Rust 核心库 + 独立 CLI。所有导入先生成 `WritePlan` 和丢失清单，用户确认后才执行；默认备份目标，支持回滚，源会话永不被修改或删除。
5. **现有生态已经能提供不少现成能力，但缺口清楚存在。** 最接近的通用工具有 Python 的 SessionFS、agent-session-bridge、coding-agent-session-manager，Go 的 codex-claude-transfer，以及 Tauri 2/Rust 的 MasamiYui/agent-session-bridge；DeepSeek Harness 内部还有支持 25+ Agent 导入的插件。**但在"覆盖你列出的全部来源 + 独立 Rust 桌面 + 原生保真归档 + 版本门禁/验证"这个组合上，我没有找到一个已经成熟的现成产品。** 详见 [现有工具与竞品清单](docs/competitive-landscape.md)。

## 设计目标：v1 边界

> 下表是 v1 产品目标，不代表当前垂直切片已经全部实现；当前实际能力见上文与 [实现状态](docs/implementation-status.md)。

| 能力 | 建议的 v1 | 说明 |
|---|---|---|
| 发现与浏览 | 8 类来源全部支持 | Claude Code、Codex、Pi、ZCode、DSH、Hermes、WorkBuddy、VS Code Copilot；VS Code Agent Host 单独建模为项目 → session → chat 树 |
| 无损备份导出 | 全部支持 | 原生快照 + 校验和 + 规范化副本；大型会话流式处理，不整文件读入内存 |
| 原生回导 | Claude Code、Codex、Pi 先行；DSH 经桥接；VS Code Copilot 走 Import Chat，Agent Host 走项目级安全导入；Hermes、WorkBuddy、ZCode 按 M0 认证结果逐步开放 | 目标 Agent 的启动/索引/数据库注册必须按版本校验；Agent Host 没有稳定的官方离线导入接口，需要关闭 VS Code 后按版本门禁写入 |
| 跨 Agent 原生转换 | 只开放"已认证"的目标对 | 先做内测；不以"支持所有方向"作为 v1 卖点 |
| 上下文交接 | 全部目标 | 生成可编辑、可审阅的交接包；目标是新建会话时，把交接内容作为初始上下文，而不是伪造工具调用 |
| 可读导出 | Markdown / HTML / 规范化 JSONL | 用于归档、审阅与分享 |
| 加密与脱敏 | 可选 | 本地备份可保真；对外分享默认脱敏模式，并提醒脱敏后不能做无损回导 |
| 云端/团队同步 | 不做 | v1 无账号、无遥测、默认不联网 |

> "全部支持"指发现、只读解析与导出；**不代表**每个目标都能直接写入原生会话。写入能力以 [主设计文档中的能力矩阵](docs/product-design.md#23-能力矩阵设计目标) 和软件内显示的认证状态为准。

## 为什么值得做

- 换电脑、换 Agent、试新模型时，真正有价值的是几个月积累下来的上下文，而不是单个文件。
- 原厂导出各不一样：Claude Code 的 `/export` 偏可读文本；Pi 有较完整的 JSONL 导入/导出；Hermes 的 `sessions import` 更偏向"把上下文带过去"，并不等同于完整结构化还原；WorkBuddy 的对话由 SQLite 元数据 + 每会话 JSONL 共同组成；DSH 使用包含"多代格式 + zstd 压缩帧 + 子会话 + 附件"的追加日志。
- 直接改目标数据库或文件很危险：Codex 要注册 `state_5.sqlite` 的线程行，Hermes 要写 `state.db`，DSH 要遵守单写者锁与格式代际，WorkBuddy 有账号归属字段。只有在目标版本上验证过的写入，才应该被产品暴露。
- 市场上"能读 50 个 Agent"的工具不少，"能安全写回 8 个 Agent 并验证"的工具很少；同时覆盖中国开发者常用的 ZCode、WorkBuddy、DSH、Hermes 的更少。

## 文档导航

| 文档 | 内容 |
|---|---|
| [产品与技术主设计](docs/product-design.md) | 用户场景、能力模型、产品流程、架构、IR、归档格式、适配器契约、安全、路线图 |
| [实现状态](docs/implementation-status.md) | v0.1 垂直切片的实际能力、CLI 用法、Tauri 桌面端范围、测试与构建备注 |
| [VS Code Agent Host 方案](docs/vscode-agent-host.md) | 智能体窗口中的项目/session/peer-chat 树存储位置、当前发现、项目导出/导入、桌面端入口与跨设备迁移设计 |
| [现有工具与竞品清单](docs/competitive-landscape.md) | 官方能力、通用工具、Agent 专用插件、Rust/Tauri 同类项目及各自局限 |
| [UI Demo 说明](ui-demo/README.md) | 打开方式、建议点击路径、截图索引、交互冒烟测试 |
| [UI Demo 单文件版](ui-demo/SessionRelay-UI-Demo.html) | 无需构建，浏览器直接打开体验 |
| 本 README | 项目总览、当前实现与下一步 |

## 当前阶段与下一步

1. **继续补齐桌面端导入**：Claude Code L0 与 Agent Host 项目包已统一接入“导入”页并支持自动识别；后续补充更多来源的单会话 L0、批量导入任务回执和更完整的回滚入口。
2. **在已登录的隔离 VS Code profile 中验证继续对话**：Agents 窗口的会话树恢复已在隔离 profile 中验证；下一步验证实际打开会话、发送消息和模型调用，并按结果补齐工作区级缓存等兼容项。
3. **Pi L0 原生回导**：按同一套计划/备份/验证契约扩展，再评估 Codex。
4. **安全选项**：敏感信息扫描、脱敏、age 加密；在此之前界面显式标注“未扫描/未加密”。
5. **性能与流式 IO**：当前会话捕获会单文件读入内存，超大 JSONL 需要改为流式哈希和增量加载。
6. **其余来源读取器**：Codex、Hermes Agent、WorkBuddy、ZCode、VS Code；先读取再评估写入。DSH 的 v4 只读读取已接入，写入仍按桥接方案推进。
7. **版本与真实样本**：需要可脱敏的真实会话样本与目标软件版本，才能继续扩展原生写入认证。

仍未确认、但不阻塞当前切片的问题：

1. 第一版的平台范围：当前按 Windows 优先验证；Tauri 壳与归档/CLI 代码结构并未锁死 Windows。
2. 许可证：尚未确定，因此当前没有复制或链接 GPL/FSL 项目代码。
3. **当前实现按“先无损备份与上下文交接、L1 按认证逐个开放”的顺序推进；跨 Agent 继续聊仍是 v1 目标，而不是本切片的承诺。**
4. 真实样本与目标软件版本：自动化测试与桌面端 Agent Host 端到端验证使用合成夹具；DSH v4 读取、导出和桌面展示也使用本机真实会话做了只读验证，未写入 DSH 数据。另有真实项目的只读导出并导入隔离 VS Code 1.151.1 profile 的人工验证（写入仅发生在隔离环境，未修改真实 Agent Host/Claude 会话数据）。该隔离 profile 未登录模型，因此只验证到 Agents 窗口的会话/peer chat 层级恢复，继续发送消息仍未验证。

> 调研日期：2026-12-25。外部工具与 Agent 存储格式变化很快，文档中的"支持"均应理解为"有公开证据的设计依据"，上线前需按版本重新验证。
