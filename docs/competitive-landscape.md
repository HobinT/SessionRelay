# 现有工具与竞品清单

> 调研日期：2026-12-25。目标 Agent 的私有存储格式和第三方工具迭代都很快，下面的能力描述以公开 README / 文档为依据；真正接入前必须按具体版本做实测。本文只做产品与技术选型参考，不构成代码授权或许可证意见。

## 1. 结论

- **没有一个现成工具同时满足：Rust 桌面程序、覆盖 Claude Code / Codex / Pi / ZCode / DSH / Hermes / WorkBuddy、并统一处理 VS Code Agent 会话。**
- 最接近的"通用会话搬运"工具主要是 Python/Go 实现，覆盖 2–10 个来源，其中能"读"的远多于能"安全写回并恢复"的。
- 最接近的"Rust 桌面 + 会话复制"项目是 [MasamiYui/agent-session-bridge](https://github.com/MasamiYui/agent-session-bridge)，公开描述支持 Codex、Claude Code、Antigravity，使用 Tauri 2 + Rust。
- 覆盖 Agent 数量最多的是面向 DSH 的插件，例如 [dsh-chat-import](https://github.com/Nwflower/dsh-chat-import) 宣称支持 20+ 来源，并可反向导出；但它们是 DSH 生态内的插件，不是跨应用的独立桌面工具。
- 因此，**独立桌面工具 + 全部指定来源 + L0 原生保真 + L2 上下文交接 + 只对认证组合开放 L1 写入**，是一个真实存在且值得做的产品空位。

## 2. 通用会话搬运 / 管理工具

| 项目 | 形态与实现 | 覆盖范围 | 值得借鉴 | 主要局限 |
|---|---|---|---|---|
| [SessionFS](https://github.com/SessionFS/sessionfs) | Python CLI、守护进程、Web Dashboard；自述 v0.34.x Public Beta | 捕获 10 类工具：Claude Code、Codex、Gemini、Copilot CLI、Cursor、Amp、Cline、Roo、Kilo、Antigravity；可恢复 Claude/Codex/Gemini/Copilot | `.sfs` 便携格式；监控原生存储；脱敏与 DLP；恢复流程；大规模测试 | 覆盖列表不含 Pi、ZCode、DSH、Hermes、WorkBuddy、VS Code Copilot；功能重心是"捕获 + 团队/云服务"；不是轻量 Rust 桌面 |
| [agent-session-bridge](https://github.com/connectwithprakash/agent-session-bridge) | Python CLI + TUI，MIT | Claude Code、Codex、Hermes；六个方向两两转换，已做 live resume 验证 | **本方案最重要的参考**：统一 IR、逐项丢失报告、备份后写 SQLite、schema 校验、handshake 处理未完成的工具调用 | 只有 3 个来源；没有桌面 GUI；新增 Agent 仍需要写适配器 |
| [coding-agent-session-manager](https://github.com/yhf98/agent-session-manager) | Python CLI + PyQt-Fluent GUI，GPLv3 | Codex、Claude Code、OpenCode | 已实现桌面 GUI、批量迁移、备份、冲突策略 `skip/overwrite/fork`；只写用户/助手可见文本，不伪装工具记录 | 覆盖 3 个来源；Python 桌面打包；GPLv3 不适合直接并入闭源产品 |
| [codex-claude-transfer (cct)](https://github.com/ahmojo/codex-claude-transfer) | Go CLI、TUI、本地浏览器界面 | Codex ↔ Claude Code；较新版本增加跨 Agent 交接 | `.codexbundle` 带 manifest 和 SHA-256 校验；离线、无账号、无后台服务 | Agent 范围窄；不同版本的原生格式兼容仍是风险点 |
| [deja-vu](https://github.com/vshulcz/deja-vu) | Go 单二进制；TUI / CLI / MCP | 宣称索引 50+ 编码 Agent，包括 Claude、Codex、Cursor、OpenCode、Gemini、Hermes 等 | 原地位索引、SQLite FTS5、跨 Agent handoff、加密 SSH 同步 | 重点是"搜索与记忆"，不是原生会话写回；不是桌面 GUI |
| [catchup](https://github.com/wilbeibi/catchup) | Go CLI | 从多个 Agent 读取会话，`fork` 到同/异 Agent | 以 Markdown 作为可靠交接媒介，不假装能无损迁移内部状态 | 交接包会丢失工具调用、分支等原生结构 |
| [Magpie](https://github.com/yetone/magpie) | 开源会话查看/网关工具 | 多个编码 Agent 的会话列表与继续聊能力 | 会话列表与多种 Agent 的统一呈现、继续聊的产品形态 | 不等于完整的原生导入/导出；需按版本核实 |
| [NetCodex Agent Conversation Exporter](https://pypi.org/project/netcodex-agent-exporter/) | 桌面应用、本地 Web 与 CLI | 导出 Codex、Claude Code、Copilot、Cline、Cursor、Gemini、OpenCode 等为 Markdown/PDF/HTML | 多来源发现、可读导出、脱敏与模板 | 主要解决"读/导出"；不负责把会话写回目标 Agent |

## 3. Rust / Tauri 同类项目

| 项目 | 形态 | 覆盖范围 | 评价 |
|---|---|---|---|
| [MasamiYui/agent-session-bridge](https://github.com/MasamiYui/agent-session-bridge) | Tauri 2 + React + TypeScript + Rust | Codex、Claude Code、Antigravity | 与本项目形态最接近。公开描述强调本地工作区、配置源目录与 CLI 路径、复制会话；实测主要在 macOS。未覆盖 Pi/ZCode/DSH/Hermes/WorkBuddy/VS Code Copilot |
| [JinSooo/agent-sync](https://github.com/JinSooo/agent-sync) | Tauri-first 跨平台可视同步工具 + Rust crates（preflight / journal / apply / backup） | 目前以 Codex、Claude Code 为主 | 架构方法值得参考：预检、操作日志、安全 payload、备份、默认不覆盖；项目仍处于早期 |
| [memory-forge-rs](https://github.com/voidcraft-dev/memory-forge-rs) | Tauri / Rust 多 Agent 会话管理工具 | Claude Code、Codex、OpenCode、Cursor、Gemini、ZCode、CodeBuddy 等 | 有公开的 WorkBuddy 适配器实现规划，说明 Tauri + Rust 方案可行；它是会话浏览/记忆工具，不是完整的跨 Agent 导入导出产品 |
| [augustakit/ai-appdata-toolkit](https://github.com/Augustakit/ai-appdata-toolkit) | Agent Skills 工具包 | ZCode、WorkBuddy、DSH 的 Markdown 导出与数据目录迁移 | 对这三个平台的数据路径、子 Agent 关联和路径脱敏做了梳理，适合作为格式调研材料；非原生回导 |

## 4. 各 Agent 的原生 / 专用能力

这部分决定了我们是"自己写适配器"还是"调用原生导入能力"。原则是：**有官方导入导出就先走官方，没有才做版本受控的适配器。**

| Agent | 现成能力 | 对设计和产品的影响 |
|---|---|---|
| **Claude Code / VS Code Claude** | Claude Code 有 `/export`、`--resume`；转录保存在 `~/.claude/projects/<编码项目>/<session>.jsonl`。VS Code Claude Code 扩展和 Agent Host 的 Claude harness 都使用这一套 CLI 转录（扩展另有 VS Code 侧隐藏会话列表）。[官方目录说明](https://code.claude.com/docs/en/claude-directory) | 写入原生 JSONL 是最可控的路径；VS Code 只需做展示层去重与可见性标记，不必发明新格式 |
| **Codex** | rollout JSONL：`~/.codex/sessions/YYYY/MM/DD/rollout-*.jsonl`；同时有 `session_index.jsonl` 和 `state_*.sqlite` 索引。Claude/Codex 之间的第三方注册工具已在实际版本上验证过 `state_5.sqlite` 写入 | 只写 JSONL 不够，目标要能列出/恢复，必须同步注册索引；必须做 schema 检测与数据库备份 |
| **Pi** | 原生 `/export <path.jsonl>`、`/import <path.jsonl>`；也可以 `pi --session <path>`；会话为 header + 树形 entry，支持 `parentId` 分支 | Pi 原生导入能力较完整，应优先利用；树/分支应保留而不是默认压平 |
| **ZCode** | 桌面应用，无公开的会话导出 API；本地存在 `~/.zcode/projects/.../*.jsonl` 与 CLI 的 SQLite（OpenCode 风格 schema）；初次启动的迁移向导是"导入到 ZCode"，不是导出 | 读取可行；写入必须按版本认证。不要把"能在 SQLite 里看到表"当成可安全写入 |
| **DeepSeek Harness (DSH)** | 原生 `/export` 会生成单个 `dsh-session-<id>.zip`，包含会话、子 Agent 与附件；当前代际使用 JSONL、每批一个独立 zstd 帧，支持历史的 v0–v4 代际迁移；写入有单写者锁。官方 ZIP 不包含所有普通 fork / 旁路会话，需按版本处理 | 读取要支持多帧 zstd 与代际；导入优先使用 DSH 自己的持久化 API / 插件，不要在 Rust 里手拼事件流。可参考字节兼容的 [dsh-session-port](https://www.npmjs.com/package/dsh-session-port) |
| **Hermes Agent** | `~/.hermes/state.db` 是 SQLite，会话与消息都在表里，JSONL 只是导出产物；有 `hermes sessions export/import`；第三方工具已实现对 `state.db` 的注册并在真实 `hermes --resume` 中验证 | 官方导入更偏"带上下文继续"，可能压缩成一条用户消息 + 一条助手消息；要完整还原需受控写入 `sessions`/`messages`，并确保模型在 Hermes 中可路由 |
| **WorkBuddy** | 官方 UI 已内置历史记录导入/导出（[官方文档](https://www.workbuddy.ai/docs/zh/ide/User-guide/History)）；本地结构是 SQLite 元数据（`~/.workbuddy/workbuddy.db`） + 每会话 JSONL（`~/.workbuddy/projects/...`），存在账号归属 `user_id`；云端会话可能没有本地正文 | 官方导入优先；若要跨账号/跨机器自己写，必须处理账号归属、workspace 映射、数据库占用和 JSONL 一致性；不搬运云端正文 |
| **VS Code Copilot / Local Chat** | 内置 `Chat: Export Chat...` 导出 JSON，`Chat: Import Chat...` 导入 JSON；本地存储在 `workspaceStorage/*/chatSessions/*.json`、`*.jsonl` 与 `emptyWindowChatSessions`；Chat JSON 是 `version: 3` 的 `requests[]` 结构 | 导入可直接生成官方 Import Chat 的 JSON，再由用户执行命令；不要直接改 VS Code 的内部数据库。需要"引导式导入"，后续可做 VS Code 扩展桥 |
| **VS Code Agent Host（Claude/Codex 等）** | Agent Host 负责会话执行与列表，但 Claude 的转录仍落在 Claude 原生存储；VS Code 还维护隐藏会话、工作区归属、多 chat 分组等 overlay 数据 | 不能当作独立 Agent 重复计数；需要"底层会话 + 来源表面标签"的数据模型。多 chat 分组在首个版本可标记为"待验证/只读组装" |

### 相关专用插件与实现（可作为桥或格式参考）

- [Nwflower/dsh-chat-import](https://github.com/Nwflower/dsh-chat-import)：把 20+ 来源的会话导入为 DSH 可继续的会话，保留工具调用、推理和结果；支持反向导出与同步。适合作为 DSH 目标的集成桥。
- [OverNaive/dsh-session-manager](https://github.com/OverNaive/dsh-session-manager)：DSH 会话导出/导入/删除/转移；导入只接受 DSH 内置单会话日志 ZIP，保留 Session ID、标题、历史与子 Agent，目标冲突时拒绝覆盖。其"校验 + 预览 + 拒绝覆盖"的规则值得直接借鉴。
- [dsh-agent-bridge](https://github.com/wfz2006/dsh-agent-bridge)：把其他 Agent 的对话、项目记忆和 Skills 带进 DSH。
- [dsh-session-port](https://www.npmjs.com/package/dsh-session-port)：与 DSH 内置导出字节兼容的归档插件，可帮助验证 DSH ZIP 的格式边界。
- [wb-tool](https://github.com/0031400/wb-tool)、[workbuddy-chat-exporter](https://github.com/ming-14/workbuddy-chat-exporter)、[backup-workbuddy](https://github.com/iroha3/backup-workbuddy)：WorkBuddy 会话包、单会话导入/备份、SQLite + JSONL 还原的实践案例。
- [zcode-chat-exporter](https://github.com/ming-14/zcode-chat-exporter)：ZCode 本地历史浏览/导出/跨目录导入；说明 ZCode 写入的可行性与复杂度。
- [Pi session format](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/session-format.md) 与 [Pi 0.61 release notes](https://pi.dev/changelog/releases/0.61.0)：原生会话树与 `/export` / `/import`。
- [Hermes session storage](https://hermes-agent.nousresearch.com/docs/developer-guide/session-storage)：SQLite schema 与消息存储；具体写入仍需检查当前版本。
- [VS Code session history 文档](https://code.visualstudio.com/docs/agents/run/sessions/session-history)：Chat Export / Import JSON；[VS Code Agent Host 架构](https://code.visualstudio.com/docs/agents/concepts/agent-host)。
- [VS Code Copilot on-disk format 说明](https://github.com/specstoryai/getspecstory/blob/main/specstory-cli/pkg/providers/copilotide/COPILOTIDE-FORMAT.md)（第三方整理）与 [VS Code 社区讨论 issue #3061](https://github.com/vshulcz/deja-vu/issues/3061)：`chatSessions` 的 JSON/JSONL 结构与 `requests[]` 形态。

## 5. 可复用的设计经验

1. **双表示**：[agent-session-bridge](https://github.com/connectwithprakash/agent-session-bridge) 用统一 IR 做转换，用逐项丢失报告披露不对称；[SessionFS](https://github.com/SessionFS/sessionfs) 把会话保存为可扩展的目录格式。这支持我们的"原生快照 + 规范化 IR"。</br>
2. **目标注册不是复制文件**：Codex 的 SQLite 索引、Hermes 的 state.db、DSH 的持久化代际说明，复制文件通常不够。
3. **写入必须先备份并校验 schema**：现有工具普遍在写 SQLite 前做在线备份、事务和结构版本校验；遇到未知结构应 fail closed。
4. **用真实目标做恢复验证**：可用本地 mock 模型或 sentinel 文本验证目标下一轮请求确实带上了历史，避免只做"JSON 能解析"的假验证。
5. **未完成的工具调用必须显式处理**：Claude Code/Codex 等对工具调用与结果的配对有要求；转换时补占位结果或让用户选择是必要的。（agent-session-bridge 的 handshake / stub 思路）
6. **全量迁移不是唯一产品形态**：可靠的上下文交接（L2）往往比支离破碎的原生转换更能解决"换 Agent 继续工作"的问题。

## 6. 许可证与合规提醒

- [coding-agent-session-manager](https://github.com/yhf98/agent-session-manager) 使用 GPLv3；若本项目要闭源或使用不兼容许可证，不应直接复制其代码，只能参考接口与产品行为。
- [SessionFS](https://github.com/SessionFS/sessionfs) 的 README 自述采用 FSL 许可并含企业扩展；复用前需核对具体文件级许可。
- [agent-session-bridge](https://github.com/connectwithprakash/agent-session-bridge) 使用 MIT，参考其 IR 与注册思路时的合规成本相对低，但仍需保留许可证声明。
- 其余项目的许可证需逐一确认；**"公开仓库可读"不等于"可以复制代码"**。
- 对未公开数据库的写入可能涉及目标产品 ToS 与版本兼容风险；优先官方导入/导出/插件入口，并明确告知用户写入前需退出目标应用。
