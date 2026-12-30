# VS Code Agent Host 会话树：存储与迁移方案

> 状态：数据模型已确认，**项目发现、导出/校验与安全导入已实现（CLI + 桌面端）**；已在隔离 VS Code 1.151.1 目标 profile 中验证 Agents 窗口会话树恢复。目标 profile 未登录模型，继续对话尚未验证。  
> 适用范围：Windows 上的 VS Code Agent Host（智能体窗口），当前 provider 为 Claude。  
> 目标范围：按项目迁移全部 Agent Host 会话，保留 session → default chat / peer chat 层级，并支持目标项目路径映射。

## 1. 结论

图中的会话树不在 Claude Code 的 JSONL 里，而在 **VS Code Agent Host 自己的数据库和元数据**中。只复制 `~/.claude/projects` 会保住聊天内容，但不会恢复这个树。

需要同时迁移三层数据：

1. **Agent Host 目录与会话状态**：`Agent Host` 的 session/chat 成员、标题、peer 关系、归档/已读状态、工作目录、changes 等；
2. **Agent Host 会话与逐 chat 数据**：顶层 session 数据、每个 chat 的 turns/file edits/drafts，以及 peer chat 的 backing 记录；
3. **Provider 会话数据**：每个 chat 的 `providerData.sdkSessionId` 对应的 Claude 原生会话；
4. **目标工作区登记**：目标设备上的 VS Code 全局/工作区缓存、索引以及用户配置中的可见性设置。

## 2. 已确认的存储位置

以下路径以 Windows 默认安装为例；本项目允许通过参数覆盖。

| 内容 | 位置 | 说明 |
|---|---|---|
| 中央目录 | `%APPDATA%\Code\User\globalStorage\agent-host.db` | `sessions_v2`、`chats_v2`、normalized chat catalog、session state、metadata 等；本机观察到的 `user_version=22` |
| 每会话数据 | `%APPDATA%\Code\agentSessionData\<session-id>\session.db` | 会话级 metadata（标题、peer chats、artifacts、changes 等）；`user_version=20` |
| 逐 chat 数据 | `%APPDATA%\Code\agentSessionData\<chat-id>-<base64>`、`chat-<hash>` 等 | 每个 chat 的 turns、file edits、drafts；目录名不一定能由会话 URI 直接推出，需要读取 `session.db/session_metadata` 关联 |
| Provider 会话状态 | `%APPDATA%\Code\agentSessionData\<sdk-session-id>\session.db` | 某些 sdk session 的 Agent Host 侧状态；Claude 的主对话历史仍在 `.claude` 的 JSONL 中 |
| Claude 原生对话 | `%CLAUDE_CONFIG_DIR%` 或 `~/.claude/projects/<encoded-cwd>/<sdk-session-id>.jsonl` | 每个 chat 的 `providerData` 中有 `sdkSessionId`；同目录还可能有 subagent JSONL |
| Claude 文件历史/环境 | `~/.claude/file-history/<sdk-session-id>/`、`session-env`、`session-recovery` 等 | 与继续、回退、文件查看相关；本版本不打包 |
| VS Code 全局缓存 | `User/globalStorage/state.vscdb` 的 `localAgentHost.cachedSessions.v5` | Sessions/Agents 窗口的会话列表；条目使用 `ahp-session:/<id>`，provider session 的存储 URI 可能为 `claude:/<id>` |
| VS Code 工作区缓存 | `User/workspaceStorage/<hash>/state.vscdb` 的 `chat.ChatSessionStore.index`、`agentSessions.model.cache` | 经典 Chat/Sessions 视图使用；跨设备写入前需要版本与哈希处理 |

一个 Agent Host session 可以包含多个 chat。默认 chat 代表顶层会话，peer chat 在会话下形成子项。peer 关系主要来自 Agent Host 的 catalog/state，而不是 Claude JSONL。

本机样本确认：项目分组来自 session 的 `workingDirectories`；图中的 5 个顶层会话对应 5 个非 external 的 Agent Host 会话，此外同一路径还有 3 个 external（自动发现的 Claude 兼容会话），默认是否显示由 VS Code 设置决定。

## 3. 当前已实现：发现、导出、导入与校验

新增 crate：`crates/relay-agent-host`。

CLI：

```powershell
# 列出 Agent Host 项目、内部/external 会话数、可见/全部 chat 数
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\cli.ps1 agent-host projects

# 按项目查看 session → default/peer chat 树
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\cli.ps1 agent-host tree --project "<项目路径、file URI 或唯一标题>"

# 导出整个项目（默认只包含非 external 会话）
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\cli.ps1 agent-host export --project "<项目>" --output ".\project.agent-host.relaypack"

# 校验包内每个文件的 SHA-256 和大小
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\cli.ps1 agent-host verify ".\project.agent-host.relaypack"

# 在另一台机器上：默认先只预演（不写任何文件）
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\cli.ps1 agent-host import ".\project.agent-host.relaypack" --target-project "<目标项目路径>"

# 关闭 VS Code 后，确认预演通过再写回
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\cli.ps1 agent-host import ".\project.agent-host.relaypack" --target-project "<目标项目路径>" --apply

# 或直接使用已构建的 CLI
sessionrelay.exe agent-host tree --project "E:\path\to\project" --json
```

覆盖参数：

- `--code-user-dir`：默认源/目标机的 `%APPDATA%\Code\User`；`import` 时它代表目标机
- 顶层 `--claude-home`：如需要覆盖 Claude 数据根；`import` 时它代表目标机
- `--backup-root`：导入备份根目录；默认 `<Code root>\SessionRelay\backups`
- `--allow-running`：`import --apply` 时允许继续（不推荐；默认检测到 Code.exe/Insiders/copilot-runtime 会拒绝）
- `agent-host projects/tree` 只读打开 SQLite；`export` 只读取源数据并写出新包；`import` 默认只预演，只有加 `--apply` 才写目标

### 3.1 桌面端入口

Tauri 桌面端提供 Agent Host 项目导出页，并与统一的“导入”页共用 `relay-agent-host`：

- 启动后只读打开本机 `%APPDATA%\Code\User\globalStorage\agent-host.db`，列出项目；展开项目时按需读取 session → default/peer chat 树。
- 项目卡片支持“导出时包含外部会话”开关，默认仅内部会话；导出写入默认导出目录并返回真实文件路径、大小和文件数。
- “导出包”页提供 Agent Host 项目浏览、会话树和项目导出入口，不再单独占用侧栏分类。
- 统一的“导入”页使用原生文件选择器选择 `.relaypack`，自动识别 Claude Code 会话包或 Agent Host 项目包；识别为 Agent Host 后用原生文件夹选择器选择已存在的目标项目，先“预演导入”，预演通过且勾选确认后才能“写入 Agent Host”。写入前会再次检测 `Code.exe` / `Code - Insiders.exe` / `copilot-runtime.exe`，仍在运行时不会写入。
- 命令行 `--code-user-dir` / `--claude-home` 仍可用于非默认数据根。

实际 Tauri 界面（合成 Agent Host 夹具）：

![Agent Host 页面：项目树、会话结构和导入预演](screenshots/tauri-live-agent-host.png)

当前方法读取：

- `sessions_v2`：provider、external、时间、payload；
- `chats_v2`：providerData、排序、working directories、已读/归档、storage resource；
- `session_chat_state`：标题、默认 chat、working directories；
- `session_state_values`：工作目录等回退来源；
- payload `data.chats`：当前可见的 default/peer chat 树；
- `agentSessionData`：顶层 session、逐 chat（含无法从 URI 推导、仅能通过 `session_metadata` 关联的 `chat-<hash>` 目录）和 SDK session 数据；SQLite 文件通过 SQLite backup API 做一致快照；
- `claude/projects/<encoded-cwd>/` 下与选中 SDK 会话匹配的 JSONL 和 subagent 文件；
- `localAgentHost.cachedSessions.v5`：Sessions/Agents 窗口的会话缓存（按 session identity 匹配 `ahp-session:/<id>` 与 `claude:/<id>`）。

不把消息正文复制到项目仓库；测试只使用合成 SQLite schema 与合成 session。

## 4. 为什么不能直接用现有 .relaypack 的会话模型

现有归档模型是“**一个会话 = 一个原生快照 + 一个 CanonicalSession**”。Agent Host 项目是“**一个项目 = 多个 sessions = 每个 session 多个 chats**”，并且树由宿主元数据决定。强行塞进单会话模型会丢失：

- 项目 → 多会话关系；
- session 的默认 chat 与 peer chats 的成员关系；
- 标题、已读、归档、changes、working directories；
- providerData 的 sdkSessionId 映射；
- 逐 chat 的 turns/file edits 与 VS Code 会话缓存登记信息。

因此本项目新增了独立的项目级包格式（同用 `.relaypack` 扩展名，manifest `format = "sessionrelay.agent-host/1"`），没有改动原有单会话 L0/L1/L2 `.relaypack` 的格式。初步验证中，Agent Host 的 `sessionStorageIdentity` 会把 provider 会话 URI（`claude:/<id>`）规范成 `ahp-session:/<id>`，Sessions/Agents 窗口缓存也使用该身份；因此缓存不能按字符串完全相等匹配，必须按 session identity 关联。

## 5. 当前实现与后续设计

### 5.1 导出（已实现）

一个 `.relaypack` 项目包，`manifest.format = "sessionrelay.agent-host/1"`：

```text
manifest.json
agent-host/central.db                        过滤后的中央目录（仅选中项目/会话/chat 相关行）
agent-session-data/<session-id>/...           顶层 session 数据
agent-session-data/<chat-id>-<base64>/...     逐 chat 数据（如存在）
agent-session-data/chat-<hash>/...           逐 chat 数据（目录名需从 session_metadata 关联）
agent-session-data/<sdk-session-id>/...       peer/provider SDK 数据
claude/projects/<encoded-cwd>/<sdk>.jsonl     Claude 原生转录
claude/projects/<encoded-cwd>/<sdk>/...       subagent/附件
vscode/agent-host-cached-sessions.json        选中的 Agents 窗口缓存条目
```

当前不包含：

- `~/.claude/file-history`、`session-recovery`、`session-env`（导出时会给出警告）；
- 被 sessionArtifacts/绝对路径引用的项目文件；
- 工作区级 `chat.ChatSessionStore.index` 和 `agentSessions.model.cache` 登记（Agents 窗口使用全局 `localAgentHost.cachedSessions.v5`；这两项目前留给后续或目标侧重投影）。

导出规则：

- 中央库 `agent-host.db`、`user_version=22` 是硬门禁；未知版本直接拒绝；
- session data 目录通过“session ID / chat 存储 URI / SDK ID / origin”候选名，以及 `session.db/session_metadata` 中的 chatProviderData/peerChatBacking 关联来发现，避免漏掉 hash 命名的聊天目录和只读取顶层 session 的朴素做法；
- `sessions_v2.payload`、metadata、state/folder 表等行按选中会话/chat/SDK/token 过滤；
- SQLite 一律用 SQLite backup API 做一致快照；
- 大文件按流式方式写入 zip，文件不超过 64MB 且扩展名可压缩时使用 Deflate，超大 JSONL 使用 Stored；
- 包内每个文件记录大小、SHA-256、SQLite user_version；`agent-host verify` 会逐文件校验。

验证过的一个真实项目包含 5 个 internal session、15 个 chat，导出包包含 16 个 session.db（顶层 session、peer backing、逐 chat 数据）、85 个 Claude 转录/子代理文件、中央库和缓存；包内文件校验通过。另有一个命中无对应 Claude 原生转录的隐藏 chat，会被记录为警告而不是伪造内容。

### 5.2 导入（已实现，CLI + 桌面端；隔离 VS Code 树恢复已验证）

`agent-host import` 默认是只读预演，输出计划（目标路径、session/chat 数量、文件数、冲突和警告），只有加 `--apply` 才写回。前置条件：

- 目标项目目录已经存在（路径可以与源设备不同）；
- 目标机已经让 VS Code 初始化过 Agent Host：`User/globalStorage/agent-host.db` 存在且 `user_version=22`；
- 目标 `agent-host.db` 的表/列兼容；目标 `state.vscdb` 存在并有 `ItemTable`；
- 目标机完全关闭 VS Code（默认检测到 `Code.exe` / `Code - Insiders.exe` / `copilot-runtime.exe` 会拒绝，除非显式 `--allow-running`）。

冲突检查覆盖：

- 相同 session identity（包括 `claude:/<id>` 与 `ahp-session:/<id>` 这种运行时/存储形式差异）；
- 中央库各表的主键冲突；
- 中央库残留行与真实冲突分开判断：`metadata` 中与包内值完全相同的行不阻止导入；`chats_v2` 中已由 VS Code 删除（`tombstoned=1` 且所属会话已不在存活会话表中）的残留行允许由包内行接管。存活会话的 chat 行、不同值的 metadata 和其它主键冲突仍会阻止写入；
- Claude chat 正文完整性：若包内含 Claude chat 但完全没有 `claude_transcript` 文件（导出时 `~/.claude/projects` 不可读或未包含对应 `sdkSessionId` 的 `.jsonl`），预演会直接判为冲突并阻止导入，避免导入后只有会话树、打开 chat 没有对话；部分转录缺失时列为警告，并在导出结果和导入检查中提示。
- 目标 Agents 窗口缓存已有相同 session；
- 目标 `agentSessionData` 同名目录、目标项目 session.db、目标 Claude 转录文件已存在。

写回流程：

1. 校验包 SHA-256/大小和目标 schema；生成计划；
2. 备份目标 `agent-host.db`、`state.vscdb` 及 WAL/SHM/journal 到 `agent-host-import-<timestamp>`（含 `backup-manifest.json`）；
3. 在临时中央库副本上改写路径、payload/metadata 和派生哈希，再按主键合并到目标中央库：`chats_v2` 的已删除会话残留行按主键更新为包内行，`metadata` 只插入缺失键；随后清除包内各会话在目标库中残留的 `sessionTombstone:<session_uri>` 删除标记，使导入会话重新可见；
4. 改写并校验目标 session.db 中的工作目录、file edits 路径、回复 parts、catalog hash 和 snapshot acknowledged hash；
5. 移动/复制 session data 与 Claude 转录；转录 JSONL 每行顶层 `cwd` 按项目路径映射改写；只创建不存在的目标文件；
6. 把选中的 `localAgentHost.cachedSessions.v5` 条目按目标路径重建 `workingDirectory`、`workingDirectoryKeys`、`workingDirectoryScopeIds` 后合并进目标缓存；目标原有条目保留；
7. 做导入后校验：session 与 chat 数量、payload_hash、sessionStorageCatalogHash、缓存条目、文件哈希、session.db integrity_check；
8. 任何步骤失败则删除本次创建的文件并恢复目标数据库备份；成功时保留备份供手动回退。

已确认并实现的哈希/缓存算法（来自 VS Code 1.151.1 源码与本机数据实测）：

- `sessions_v2.payload_hash = sha256(payload)`，payload 为规范 JSON（对象键排序、无多余空白、UTF-8）；
- `sessionStorageCatalogHash` 为 JSON 数组 `[runtimeHash, storageHash]`：`storageHash = payload_hash`；`runtimeHash` 是把 payload 中 chat storage URI 替换为 runtime URI（来自 metadata 的 `chatStorageIdentity:*`）后的 SHA-256；
- session.db 的 `catalog_sync_snapshot.acknowledged_hash` 更新为新的 `storageHash`（`pending_hash` 为空时）；`sessionStorageCatalogHash` 同中央库；
- Agents 缓存 `workingDirectoryScopeIds` 的 key 是规范化 working directory 比较键数组的 JSON，value 是其 SHA-1；比较键按大小写策略处理 URI path 并移除 fragment，`workingDirectoryKeys` 保存原始 URI 到比较键的映射；
- 路径改写覆盖中央 payload、`chats_v2.metadata`/工作目录、`session_chat_state`、`session_state_values` 以及 metadata 中的文本；其余中央库文本列通过通用路径变体扫描改写。session.db 中覆盖 `session_metadata`、`file_edits` 等路径字段，保留 `before_content`/`after_content` 历史快照。

当前限制（需后续验证/补齐）：

- Claude 原生转录会移动到目标项目的编码目录，导入时会重写 JSONL **每行顶层 `cwd`**，避免 VS Code Claude provider 在目标路径重新关联到源项目。消息正文、附件、历史工具输出中的路径文本保持不变；
- file-history/session-recovery/session-env 未打包；
- 工作区级 `chat.ChatSessionStore.index` / `agentSessions.model.cache` 未写入；Agents 窗口的全局缓存已写入，其他 Chat/Sessions 视图可能需要 VS Code 重建索引；
- 只支持已确认的 provider=claude；
- 桌面页面使用路径文本输入，尚未接原生文件/文件夹选择器；
- 隔离 VS Code profile 未登录模型，因此只验证了 Agents 窗口的会话树和 peer chat 层级，没有验证继续发送消息/模型调用。

### 5.3 隔离 VS Code 验证记录（真实项目，写入隔离环境）

2026-12-25 使用 VS Code 1.151.1 做了一次端到端验证：

- 源数据：真实项目只读导出，包内包括 8 个 session（5 个 internal、3 个 external）、12 个可见 chat / 18 个全部 chat、16 个 session.db、87 个 Claude 转录/子代理文件；导出包 233 个文件，约 741 MB。
- 目标环境：隔离的 `--user-data-dir`，并隔离 `USERPROFILE`、`CLAUDE_CONFIG_DIR`，让 Agent Host 和 Claude provider 只看到隔离数据；目标 Agent Host 先用 VS Code 初始化到 schema 22，再把项目映射到全新的目标项目路径。
- 导入：预演无冲突；写入后校验通过（8 session、18 chat、16 session.db、87 转录）。目标中央库中 `claude:/...` 与 `ahp-session:/...` 的会话、`session.db`、Claude 转录和全局 Agents 缓存都按目标路径重写。
- Agents 窗口：通过 titlebar 的 “Open in Agents” 打开目标 profile 的 Agents 窗口，窗口把导入项目显示为一个项目组；5 个 internal session 及其 peer chat 均在目标项目路径下，external session 按目标默认的 `showExternalSessions` 设置隐藏但数据已导入。源项目路径组不再出现。
- 发现的真实问题：第一次导入后，一个 Claude-backed internal session 的 workspace 在目标 Agents 窗口中又回到了源项目路径。原因是 Claude JSONL 的顶层 `cwd` 仍指向源路径。
- 修复与复验：导入时改为重写 JSONL 每行顶层 `cwd`；消息正文/附件/工具输出不重写。重新导入到第二个全新的隔离目标 profile 后，Agents 窗口的所有导入 session（包括该 Claude-backed session）都保持在目标项目路径下，源路径组没有出现。
- 说明：目标 profile 未登录模型；Agents 窗口只显示会话/聊天结构，没有验证继续对话。VS Code 在打开 Agents 窗口时会自行创建/发现 Copilot CLI session（验证目标库中出现过不在导入包内的 `copilotcli:/...` session）；这些是 VS Code 自身行为，不属于导入内容。

验证中所有写入都发生在隔离 profile 和临时目标目录，真实 `%APPDATA%\Code` 与真实 Claude 会话数据没有被写入；临时包、隔离 profile 和目标目录在验证后清理。

### 5.4 默认范围

- 第一版默认迁移项目下的 **非 external** Agent Host 会话，以匹配截图中的树；
- 提供 `--include-external`，可把同一项目路径下自动发现的 external Claude 会话也打包；
- 默认只迁移项目本身的会话；session artifact 指向的项目文件和发布 zip 不自动打包（在丢失清单中提示），除非用户显式选择。

## 6. 与外部现状的关系

- Microsoft VS Code 的 Agent Host 多 chat 规范见 `src/vs/platform/agentHost/AGENTS.md`；它确认了 session/chat/SDK conversation 三层模型。
- VS Code 的公开 issue 仍指出缺少稳定的离线维护/导出导入路径（见 [vscode#354369](https://github.com/microsoft/vscode/issues/354369)）。
- 有第三方工具采用“关闭 VS Code → 预演 → 备份 → SQLite 事务 → 校验 → 可回滚”的方式做 Agent Host/Copilot CLI 的跨工作区迁移（[vscode-session-migration](https://github.com/gqxastg/vscode-session-migration)）；本项目的导入也会沿用这套安全边界，但从“跨工作区”扩展为“跨设备项目包 + 路径映射”。

## 7. 下一步

1. 在已登录的隔离 VS Code user-data-dir 中验证 session 打开、继续对话和模型调用；Agents 窗口的会话树/peer chat 层级已在未登录的隔离 profile 中验证；
2. 按后续真实回归补齐 workspace-level cache 登记、session 打开/继续对话所需的 provider 状态和任何未覆盖的派生哈希/投影；
3. 完成备份恢复入口与事务失败回滚的端到端演练；
4. 在真实关闭 VS Code 的桌面环境中补做统一导入页（文件/文件夹选择器、Agent Host 与 Claude Code 自动识别）的写入回归；
5. 视需要补齐 file-history/session-recovery、外部路径映射和 provider 扩展，并同步重新打包 release。
