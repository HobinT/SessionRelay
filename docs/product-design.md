# SessionRelay：Agent 会话导入导出与接力工具

> 产品与技术设计 · v0.1 · 2026-12-25  
> 工作名：SessionRelay（正式名称待商标与包名检索）。本文档描述目标方案，不代表相关适配器已经实现；所有写入能力均以"版本验证 + 认证状态"为准。  
> **已实现的垂直切片：** 见 [implementation-status.md](implementation-status.md)。当前 Tauri 桌面壳仍以原生 HTML/CSS/JS 承载界面，尚未迁移到本文设想的 React/TS 工具链。

## 0. 结论摘要

- **两层表示**：每个归档同时保存"原生快照"和"规范化 IR"。原生快照用于同源无损恢复；IR 用于跨 Agent 的交接与有限转换。任何一层都不替代另一层。
- **四层能力**：L0 原样备份/同源恢复，L1 跨 Agent 原生转换，L2 上下文交接（新建目标会话并带上上下文），L3 可读导出。v1 对全部来源承诺 L0 导出、L2 交接，L1 只对认证过的目标组合开放。
- **VS Code 是复合来源**：Claude 在 VS Code 中的会话已确认以 CLI 转录为真源；Codex 等其他 harness 同样优先按底层存储归并，但需在 M0 逐个验证。VS Code 只提供展示与部分 overlay；Copilot 本地聊天才使用 VS Code 自己的 `chatSessions`。数据模型必须能表达"一个底层会话，多个来源表面"。
- **安全写入是核心功能**：`WritePlan` 先展示冲突、丢失项、目标版本、需要关闭的应用、备份位置；执行时使用备份、临时文件、SQLite 事务或目标插件；默认不覆盖、不删除源、不复制凭据、不迁移权限模式。
- **技术形态**：Tauri 2 + Rust 核心库 + 独立 CLI + React/TypeScript 前端。Rust 负责所有存储、格式、计划和写入逻辑；CLI 与 GUI 共用同一套引擎。
- **v1 的现实目标**：8 类来源可发现/解析/导出，L2 交接覆盖全部；原生回导先支持 Claude Code、Codex、Pi，DSH 经自己的桥接插件，VS Code 走官方 `Chat: Import Chat...`；Hermes、ZCode、WorkBuddy 的写入按 M0 认证结果逐步开放。

---

## 1. 问题与定位

### 1.1 问题

Agent 编程工具正在把"项目上下文"积累在各自本地的会话存储中。会话通常不只是普通聊天记录，还包括：

- 用户与助手的消息、思考/推理摘要、工具调用与结果、报错、审批请求；
- 分支、fork、子 Agent、并行 chat、压缩/摘要节点、模型切换；
- 工作目录、git 状态、附件、文件快照、会话标题与索引；
- 目标 Agent 用于发现、排序、恢复会话的内部数据库与锁。

这些数据的问题不是"看不到"，而是：

1. **换机器/重装后带不走**：原厂导出通常是可读文本或不完整包，无法直接恢复为可继续的会话。
2. **换 Agent 要重新解释背景**：把历史粘贴过去会丢工具调用和文件上下文，也容易超出上下文窗口。
3. **直接复制文件经常无效**：目标需要更新 SQLite 索引、注册行、格式代际或附件库；复制错了会出现"看起来成功、下次打不开"。
4. **跨来源的会话重复**：VS Code 的 Agents window 同时展示 Claude、Codex、Copilot，但底层可能是三套不同的存储，Claude 扩展和 CLI 还共享同一份转录。
5. **安全风险被低估**：会话里可能有密钥、私密文件内容、提示注入文本、账号归属字段；随手分享归档或写入错误数据库都可能造成泄露或损坏。

### 1.2 目标用户与典型场景

| 用户 | 场景 | 最看重的点 |
|---|---|---|
| 个人开发者 | 换电脑、重装系统、同时使用 Claude Code / Codex / Pi / DSH | 一键备份、能恢复、不要手工拼数据库 |
| 多 Agent 使用者 | 额度用完或试新模型时，把正在进行的任务交给另一个 Agent | 上下文不丢、交接可审阅、不要伪造工具调用 |
| 团队/外包 | 把问题排查过程交给同事继续，或从同事机器接手 | 脱敏、可分享、能说明哪些内容没有带过去 |
| 研究者/重度用户 | 审计、检索、归档历史会话 | 完整、可搜索、可导出为 Markdown/JSONL |
| 隐私敏感用户 | 不希望会话上传云端或交给第三方服务 | 本地优先、无账号、无遥测、显式网络出口 |

### 1.3 目标

- 在 Windows、macOS、Linux 上提供本地桌面程序；首版建议 Windows 优先，但核心不绑定平台。
- 自动发现指定 Agent 的配置目录、会话存储与目标能力；允许用户手动添加目录、选择非默认 profile。
- 对每个会话提供可核对的导出包：原生快照、规范化内容、附件、来源版本、校验和、丢失报告。
- 支持原样回导、跨 Agent 交接，以及在认证范围内的语义转换。
- 面向 VS Code：正确识别 Agent Host 中的 Claude/Codex 会话与 Copilot 本地会话，不把同一个底层会话重复展示。
- 以安全为默认值：不覆盖已有会话、不删除源会话、不执行导入内容中的指令、不复制凭据与权限设置。

### 1.4 非目标（v1）

- 不迁移项目代码、依赖、虚拟环境、未提交改动或 MCP/Skill/插件配置。
- 不搬运 API Key、OAuth token、Cookie、账号登录态。
- 不抓取云端会话；只处理本机已经存在的正文。没有本地正文的云端会话只显示元数据或直接隐藏。
- 不做持续的实时同步、多人协作或云端账号系统。
- 不默认调用 LLM 来总结或改写会话；默认上下文整理是确定性的。
- 不保证任意两个 Agent 之间"完全等价"的对话结构；分支、推理签名、系统提示、权限状态等存在不可避免的差异。
- 不以编辑/伪造已有会话为目标；导入属于"创建新会话"或"恢复备份"。

### 1.5 设计原则

1. **保真优先，诚实降级**：能无损就无损；不能无损就明确标注，而不是静默转换。
2. **目标原生优先**：有官方导入/导出/插件入口时优先使用；自己写文件或数据库只作为受控后备。
3. **源端只读**：读取源数据时使用只读模式或稳定快照；导出永远不会修改源。
4. **写入可回滚**：先备份，再在事务/临时文件中执行，成功后校验；失败给出可恢复路径。
5. **版本是一等公民**：能力不是"支持某 Agent"，而是"在某个版本的某类存储上支持某操作"。
6. **界面说人话**：把"无法完全迁移"的具体含义展示给用户，不用"已成功"掩盖丢失。

---

## 2. 能力模型：先定义"什么算支持"

### 2.1 四个保真层级

| 层级 | 名称 | 做法 | 适用场景 | 是否跨 Agent |
|---|---|---|---|---|
| **L0** | 原生归档 / 同源恢复 | 保存原生文件、数据库行快照、附件、索引元数据；恢复到同族 Agent，必要时走目标原生导入器或受控注册 | 换机备份、重装恢复、另一台同款 Agent | 同族 |
| **L1** | 语义原生转换 | 将 IR 渲染为目标 Agent 能继续的原生会话（消息、工具调用/结果、附件、索引/注册） | 想直接换 Agent 继续，不是只带一段文字 | 跨 Agent |
| **L2** | 上下文交接 | 新建一个目标原生会话，把"可审阅的上下文包"作为初始内容带入；不伪造原生工具调用对 | 目标格式没有可靠写入、模型不同、或只需继续任务 | 跨 Agent |
| **L3** | 可读导出 | Markdown / HTML / 规范化 JSONL | 归档、审阅、分享、检索 | 跨 Agent |

补充：

- L1 的每个来源—目标对都需要单独认证；不能因为两边都能写 JSONL 就宣布互转成功。
- L2 不是"低质量"的同义词。对于很多跨 Agent 场景，它比一个字段对不上、导致目标拒绝继续的 L1 更有用。
- L0 的"原生"对不同存储含义不同：JSONL 类可直接保存原始文件；SQLite 类保存该会话关联的原生行快照与 schema 指纹，不直接拿整个数据库当单会话包。
- L3 明确不可恢复为原生会话，除非另附 L0/L1。

### 2.2 适配器支持状态

每个适配器和每类目标写入都必须带认证状态，而不是只显示"支持"。

| 状态 | 含义 | 产品行为 |
|---|---|---|
| **Experimental** | 仅有合成 fixture 或单一用户样本，未在真实目标实例上验证 | 默认只用于只读/导出；写入隐藏在高级设置中，或直接禁用 |
| **Beta** | 已在至少一个真实目标版本上验证；遇到未知 schema 会拒绝 | 允许写入，但需用户确认、自动备份并显示风险 |
| **Certified** | 在支持矩阵内的多个目标版本上通过结构验证；条件允许时通过本地 mock 模型验证恢复后下一轮能看到历史；运行时仍做 schema 指纹校验 | 正常开放；每次运行仍做预检与备份 |

认证对象是三元组：**来源格式版本 + 操作 + 目标格式/应用版本**。例如"Claude Code 2.1.x 转录 → Codex CLI 0.145+ 的 rollout + state_5.sqlite 注册"是一条认证记录，而不是"Codex 支持导入"一句笼统描述。

### 2.3 能力矩阵（设计目标）

> **这是设计目标，不是现状。** 实际开放范围由 M0 格式实验室和后续认证决定。  
> 图例：● = 建议 v1 目标；◐ = 需 M0 验证后决定，或放到 v1.x；○ = v1 不做；"经桥" = 由目标官方能力 / 受控插件完成。

| 来源 | 读 / 导出 | 同源回导 | 跨源写入 (L1) | 交接 (L2) | v1 说明 |
|---|---|---|---|---|---|
| **Claude Code**（含 VS Code 中的 Claude） | ● 原生 JSONL + 子 Agent | ● JSONL 放入匹配的编码工作目录 | ◐ 与 Codex/Pi 等组合逐个认证 | ● | VS Code Agent Host 与 CLI 共享底层转录，展示层去重 |
| **Codex** | ● rollout JSONL + 索引信息 | ● 写 rollout，并注册 `session_index.jsonl` / `state_*.sqlite` | ◐ | ● | 数据库注册必须做 schema 检测与备份 |
| **Pi** | ● 树形 JSONL（header + entry） | ● 原生文件 + 优先调用 Pi 自带导入/`--session` | ◐ | ● | 保留当前分支，也可让用户选择分支 |
| **ZCode** | ● JSONL 与 SQLite 两类存储（按版本） | ◐ 版本绑定，先只读 | ○ | ● | v1 优先解决读取、导出与交接 |
| **DeepSeek Harness (DSH)** | ● 多代 JSONL、zstd 帧、子 Agent、附件 | ● 经 DSH 插件 / 原生持久化接口 | ◐ 经桥 | ● | 不在 Rust 中直接伪造事件日志 |
| **Hermes Agent** | ● `state.db` 与旧版导出 | ● 官方导入或受控 SQLite 注册 | ◐ | ● | 目标模型必须在 Hermes 中可路由 |
| **WorkBuddy** | ● 元数据库 + 每会话 JSONL（本地） | ◐ 优先官方导入；自写需账号/工作区映射 | ○ | ● | 无本地正文的云端会话不导出 |
| **VS Code Copilot / Local Chat** | ● `chatSessions` JSON/JSONL | ● 生成 JSON，引导使用官方 `Chat: Import Chat...` | ○ | ● | 不直接写 VS Code 内部数据库 |
| **VS Code Agent Host（Claude/Codex 等）** | 经底层原生存储（需逐个验证） | 经底层原生存储 | 经底层原生存储 | 经底层原生存储 | 不是独立 Agent；做来源标签、去重与可见性说明 |

> 对 L1 的保守，不是因为技术上做不到，而是因为写入错误会破坏目标 Agent 的会话库。产品宁可在界面上说"这个版本还不能直接转成原生会话，但可以生成一个可继续的交接会话"，也不要出现静默损坏。

---

## 3. 产品设计

### 3.1 信息架构

- **首页 / 来源**：自动检测到的 Agent、存储目录、版本、格式状态；支持手动添加目录和 profile。
- **会话**：按来源、工作区、时间、标题、是否有子 Agent/附件筛选；来源表面标签（如 `VS Code · Claude`、`Claude Code CLI`）。
- **导出**：选择一个或多个会话，生成 `.relaypack`。
- **导入 / 迁移**：从 `.relaypack` 或本地会话创建导入计划。
- **任务中心**：导出、导入、校验、失败恢复的进度与日志。
- **诊断**：发现路径、格式版本、数据库占用、目标应用是否运行、桥接插件状态。
- **设置**：本地目录、加密选项、脱敏规则、备份保留、更新与语言。

### 3.2 核心流程

#### A. 导出

1. 选择来源和会话（可多选、可按工作区筛选）。
2. 选择用途：**本机备份** / **交给另一台机器** / **对外分享**。  
   - 本机备份默认保留原生快照。
   - 对外分享默认走"脱敏模式"，移除原生快照中的原始工具输出/路径/密钥，并明确告知不能再做无损回导。
3. 选择是否包含子 Agent、附件、分支；对超大文件显示体积预估。
4. 预检：读取元数据，检查文件权限、格式版本、未完成轮次、附件可读性、疑似密钥。
5. 展示导出计划：包含什么、排除了什么、预计体积、脱敏命中。
6. 写入临时包，校验每个 payload 的哈希，再原子重命名为 `.relaypack`。可选加密（`.relaypack.age`）和口令保护。

#### B. 导入 / 迁移

1. 拖入 `.relaypack` / 选择本地会话；验证容器结构、校验和、加密状态。
2. 选择目标 Agent、目标 profile、目标工作区；如有多个候选工作区，默认选择会话记录的原 cwd（存在时），否则让用户选择。
3. 选择导入方式：
   - **原样恢复（L0）**：同源、同格式或目标原生导入器可用时；
   - **转换为原生会话（L1）**：显示该目标是否认证，未认证时不提供；
   - **新建交接会话（L2）**：始终可用；
   - **仅保存为可读包（L3）**：不写入任何目标。
4. 目标模型选择：只影响目标会话未来的请求，不把源模型 ID 强加给目标。若目标模型列表不可得，让用户输入/选择。
5. 生成 `WritePlan`，显示：
   - 将创建的目标会话 ID 与路径；
   - 是否有同 ID 会话，冲突策略；
   - 需要更新的索引、数据库行、附件引用；
   - 需要关闭或退出的目标应用；
   - 目标格式支持状态与丢失项；
   - 将执行的备份与恢复路径；
   - 是否触发实验性适配器。
6. 用户确认后执行。成功后给出校验结果、目标内打开方式、续聊命令。失败时显示已回滚/部分完成的内容和恢复入口。

#### C. 交接（L2）

1. 选择源会话和"交接粒度"：最近 N 轮 / 完整转录 / 结构化摘要 + 关键轮次。
2. 预览并允许编辑交接内容（目标、约束、当前状态、下一步、关键文件、命令、测试结果）。
3. 选择写入方式：  
   - 创建目标原生会话并把交接包作为第一条上下文；  
   - 复制到剪贴板；  
   - 保存为 Markdown，由用户在目标中打开。
4. 对无法安全预填的目标 GUI，不自动模拟键盘输入；显示"可粘贴"内容与明确步骤。

#### D. 无本地正文的会话

对于 WorkBuddy 云端会话、VS Code 云端/远程会话等只有元数据来源：

- 在列表中显示"仅云端元数据"标签；
- 默认不导出、不伪造正文；
- 若目标提供官方导出入口，提示用户先在原应用导出；
- 远程工作区说明"需在远端运行本工具或先从远端导出"，避免本机路径错配。

### 3.3 迁移计划界面（核心信任界面）

```
┌─ 导入计划 ─────────────────────────────────────────────┐
│ 来源  Claude Code · 2026-12-20 · 42 turns  [会话详情]     │
│ 目标  Codex CLI 0.145.x · 工作区 D:\work\project          │
│ 方式  L2 上下文交接（推荐）                               │
│                                                         │
│ 将创建  Codex session 018f...（新 ID，不改源会话）         │
│ 注册    rollout JSONL + session_index.jsonl              │
│ 目标状态  Codex 未运行 ✓ · 格式受支持 ✓ · 需要关闭 Codex  ✓ │
│                                                         │
│ 丢失/转换项                                             │
│  ! 推理签名来自源模型，将只保留摘要                        │
│  ! 分支从 3 条压平为当前分支（可在高级选项选择其他分支）      │
│  ! 权限/沙箱状态不迁移，将使用 Codex 当前默认              │
│                                                         │
│ 备份    %LOCALAPPDATA%\SessionRelay\backups\...           │
│ 恢复    自动保留，可在任务中心回滚                          │
│                                                         │
│ [取消]  [导出为参考包]        [查看完整 JSON 计划]  [开始]  │
└─────────────────────────────────────────────────────────┘
```

产品上需要坚持三个原则：

- **先看后写**：所有写入都先生成只读计划；没有"一键静默迁移"。
- **解释而不是吓人**：把损失项按"会影响继续聊吗 / 会影响找得到吗 / 会影响以后检索吗"分级。
- **不把技术细节藏在日志里**：目标版本、数据库、锁、索引等信息要在计划里可见。

### 3.4 默认值与冲突策略

| 情况 | 默认行为 |
|---|---|
| 目标已有同 ID 会话 | 跳过并显示；不覆盖。可选"生成新 ID"或"显式替换"（会先备份） |
| 跨 Agent 转换 | 一律生成新 ID，并记录来源血缘（在支持的地方写 origin；不支持的地方保存在本地索引/交接包） |
| 同源备份恢复 | 优先保留原 ID；有冲突时提供新 ID、跳过、替换三选一 |
| 目标应用正在运行 | 检测到需要写其数据库/文件时阻止执行；允许改为 L2 交接或提示关闭 |
| 源格式未知/目标 schema 不匹配 | fail closed：只读、只导出或只交接 |
| 未完成的工具调用 | 不伪造正常结果；由适配器提供"补中断占位结果"选项并明确标注，否则阻止 L1 写入 |
| 数据脱敏 | 默认只对"分享"用途启用；用户可审阅命中项后决定 |
| 加密 | 本机备份可选；对外分享建议加密；口令丢失不可恢复，必须确认 |

---

## 4. 技术架构

### 4.1 总览

```mermaid
flowchart LR
  subgraph S["来源：本地存储"]
    CC["Claude Code<br/>VS Code Claude"]
    CX["Codex"]
    PI["Pi"]
    ZC["ZCode"]
    DS["DeepSeek Harness"]
    HM["Hermes Agent"]
    WB["WorkBuddy"]
    VS["VS Code Copilot / Local Chat"]
  end

  subgraph CORE["SessionRelay Core（Rust）"]
    DISC["Discovery<br/>profiles / roots / versions"]
    SRC["Source Adapters<br/>snapshot + decode"]
    IR["Canonical IR<br/>threads / events / attachments"]
    ARCH["Archive Engine<br/>.relaypack / checksums / age"]
    PLAN["Planner<br/>capabilities + loss report"]
    TGT["Target Adapters<br/>direct / SQLite registrar / bridge"]
    VER["Verifier<br/>structure + target visibility"]
    SAFE["Safety<br/>backup / lock / journal / redact"]
  end

  T["目标 Agent / 应用"]
  P[(".relaypack")]

  S --> DISC --> SRC --> IR
  SRC <--> ARCH
  P <--> ARCH
  IR --> PLAN --> SAFE --> TGT --> T --> VER
  TGT -.-> IR
  VER --> PLAN
```

架构关注点：

- 所有来源都先变成"原生快照 + 规范化 IR"，而不是从每个源直接写每个目标，避免 N×M 的组合爆炸。
- 目标写作由非常薄的适配器完成；复杂的数据库/格式规则不放进入口 UI。
- 所有外部工具（官方 CLI、DSH 插件）都通过 **Bridge** 接口接入，固定可执行文件与参数数组，记录版本与命令回执。

### 4.2 Rust workspace 组织

```text
sessionrelay/
├─ Cargo.toml
├─ crates/
│  ├─ relay-core/          # 公共类型、错误、ID、安全策略、任务模型
│  ├─ relay-ir/            # IR schema、序列化、丢失报告、内容指纹
│  ├─ relay-archive/       # relaypack 读写、zip64、校验、age 加密
│  ├─ relay-adapters/      # 各 Agent 的 source / target / bridge
│  ├─ relay-index/         # 可选本地索引（SQLite + FTS5），非真源
│  ├─ relay-engine/        # discovery、plan、apply、verify 编排
│  └─ relay-cli/           # 无头 CLI，脚本与 CI 使用
├─ apps/desktop/           # Tauri 2 应用（src-tauri 薄壳 + React/TS UI）
├─ bridges/
│  └─ dsh-sessionrelay/    # 可选 DSH 桥接插件（由用户在上游安装）
└─ testdata/               # 合成 fixture、格式快照；不含真实个人会话
```

适配器接口示意（安全边界由引擎保证，适配器不能自行绕过）：

```rust
pub trait SourceAdapter: Send + Sync {
    fn agent(&self) -> AgentId;

    /// 只读发现；不得创建、修改任何目标数据。
    fn detect(&self, ctx: &DiscoveryContext) -> Vec<StoreProfile>;
    fn scan(&self, profile: &StoreProfile) -> Result<Vec<SessionSummary>, AdapterError>;

    /// 流式捕获到 sink；大数据不得整文件常驻内存。
    fn capture(
        &self,
        profile: &StoreProfile,
        id: &NativeSessionId,
        sink: &mut dyn CaptureSink,
    ) -> Result<NativeCapture, AdapterError>;

    /// 解码为规范化 IR，同时返回逐项转换诊断。
    fn decode(&self, capture: &NativeCapture) -> Result<CanonicalSession, AdapterError>;
}

pub trait TargetAdapter: Send + Sync {
    fn agent(&self) -> AgentId;

    /// 只读预检：根据目标版本、schema、运行状态返回能力与阻断项。
    fn capabilities(&self, target: &TargetProfile) -> CapabilitySet;
    fn plan(
        &self,
        request: &ImportRequest,
        ir: Option<&CanonicalSession>,
    ) -> Result<WritePlan, AdapterError>;

    /// 只能由引擎在取得 WriteGuard、备份完成、用户确认后调用。
    fn apply(&self, plan: &WritePlan, guard: &mut WriteGuard) -> Result<Receipt, AdapterError>;
    fn verify(&self, receipt: &Receipt) -> Result<Verification, AdapterError>;
}

pub trait Bridge: Send + Sync {
    fn descriptor(&self) -> BridgeDescriptor;
    fn invoke(
        &self,
        request: &BridgeRequest,
        guard: &mut WriteGuard,
    ) -> Result<BridgeReceipt, BridgeError>;
}
```

`WriteGuard` 由安全层签发，只有在预检通过、备份完成、目标锁检查通过后才存在。桥接命令使用固定的可执行文件与参数数组，禁止把用户文本拼进 shell 字符串。

### 4.3 规范化 IR

IR 的目标是"足够表达会话，足够保守地表示不确定性"，不是复制每个 Agent 的所有字段。

```json
{
  "protocol": "sessionrelay.ir/1",
  "source": {
    "agent": "claude-code",
    "surface": "vscode-agent-host",
    "store_kind": "jsonl",
    "app_version": "2.1.x",
    "format": "claude-transcript"
  },
  "session": {
    "native_id": "…",
    "title": "重构库存同步任务",
    "created_at": "2026-12-18T09:30:00Z",
    "updated_at": "2026-12-20T14:10:00Z",
    "workspaces": ["D:/repo/inventory"],
    "original_model": { "provider": "anthropic", "id": "claude-…" }
  },
  "threads": [
    {
      "id": "main",
      "kind": "main",
      "parent_thread_id": null,
      "active_leaf": "n4",
      "nodes": [
        {
          "id": "n1",
          "parent_id": null,
          "role": "user",
          "time": "2026-12-18T09:30:00Z",
          "blocks": [{ "type": "text", "text": "帮我把同步任务改成幂等…" }]
        },
        {
          "id": "n3",
          "parent_id": "n1",
          "role": "assistant",
          "model": { "provider": "anthropic", "id": "claude-…" },
          "blocks": [
            { "type": "reasoning", "summary": "先定位任务入口…", "signature_present": true },
            { "type": "tool_call", "call_id": "call_1", "name": "bash", "input": { "cmd": "rg …" } },
            { "type": "text", "text": "已找到同步入口，下一步…" }
          ]
        },
        {
          "id": "n4",
          "parent_id": "n3",
          "role": "tool",
          "blocks": [
            { "type": "tool_result", "call_id": "call_1", "is_error": false,
              "content": [{ "type": "text", "text": "…" }] }
          ]
        }
      ]
    }
  ],
  "ancillary_events": [
    { "seq": 17, "type": "compaction", "data": { "…": "保留原始类型，不强行解释" } }
  ],
  "attachments": [
    { "id": "sha256:…", "mime": "image/png", "size": 12345, "native_ref": "…" }
  ],
  "diagnostics": [
    { "severity": "warning", "code": "reasoning_signature", "message": "签名不可跨提供商复用，仅保留摘要" }
  ]
}
```

设计要点：

- **线程树而不是单一列表**：`threads[].nodes[]` 使用 `parent_id` 表达分支；`active_leaf` 表示当前分支。子 Agent、并行 chat 作为独立线程，并通过 `parent_thread_id` 关联；无法可靠确定的关联标记为诊断，不编造。
- **只保留可解释的结构**：`tool_call` / `tool_result` 用 `call_id` 配对；未知事件放入 `ancillary_events` 的 `data` 并带源类型，绝不假装理解其目标语义。
- **推理不是原始数据**：保留摘要文本与"是否存在签名"；跨提供商时不复制签名，因为它绑定原始模型/提供商。
- **附件外置**：内容寻址；显示时可懒加载，导出时按选项收集。引用不到的文件要出现在 `diagnostics` 中，而不是静默丢失。
- **系统/开发者消息**：作为 `role: "system"` 或元数据保留；转换/交接时可选择排除，不能把源 Agent 的系统提示当成目标 Agent 的规则。
- **内容级来源与保真标注**：每个块可带 `origin`、`native_type`、`fidelity`（native / translated / degraded / dropped），供 UI 标注。

### 4.4 `.relaypack` 归档格式

```text
<name>.relaypack                   # plain ZIP64
<name>.relaypack.age               # age 加密后的整个包（推荐用于对外分享）
├─ manifest.json                  # 版本、创建者、源、文件清单、SHA-256、加密/脱敏字段
├─ canonical/
│  ├─ meta.json                   # IR 会话元信息
│  ├─ nodes.jsonl                 # 线程节点，JSONL 流式写入
│  └─ events.jsonl                # 非消息事件
├─ blobs/<sha256>.<ext>           # 附件按内容寻址，只存一份
├─ native/                        # 原生快照（JSONL、SQLite 行快照、索引片段等）
├─ reports/
│  ├─ loss.json                   # 转换/导出时发现的不对称与丢失
│  └─ redaction.json              # 脱敏规则、命中数与处理方式
└─ README.md                      # 人可读的包说明与重建步骤
```

- **ZIP64**：会话和子 Agent 日志可能达到 GB 级，必须支持 ZIP64；已是 zstd 的原生文件以存储方式放入，避免无效二次压缩。
- **流式**：导出过程中流式读取/写入和计算哈希；导入先读 manifest 与 index，再按需解码。
- **清单**：记录 `format: "sessionrelay.archive/1"`、每个文件的 SHA-256 和大小、原生日志格式/版本、IR 版本、生成器版本、丢失报告摘要和脱敏状态。默认不记录凭据。
- **安全的解包**：拒绝绝对路径、盘符、`..`、符号链接/硬链接、设备文件；限制条目数、单条目大小、总解压大小和压缩比；所有路径从安全根下规范化后读取。对不信任的压缩包默认先"仅检查，不写入目标"。
- **完整性而非来源认证**：plain 包的 SHA-256 只能发现损坏，不能证明来源；对外分享需要对包来源进行认证时应使用加密包的认证加密，或后续增加签名。
- **加密**：采用成熟的 `age`（X25519 / passphrase）整包加密，不自定义密码学；口令丢失即不可恢复，界面必须明确说明。解密只在内存或受控临时文件中进行，并在任务结束后清理。
- **原生 SQLite 来源**：不把整个数据库塞进单会话包；保存该会话相关的原生行快照、表/列结构指纹和恢复所需的索引元数据。跨版本恢复时如 schema 不同，只能走 L1/L2，而不是硬写。

### 4.5 写入管线

```text
预检（只读）
  → WritePlan（用户可审阅）
  → 获取锁 & 备份
  → 暂存文件 / 开启 SQLite 事务 / 调用目标桥
  → fsync + 原子发布 / 事务提交
  → 目标再解析 & 列表可见性检查
  → Receipt（记录操作、ID、备份、结果）
  → 失败：回滚 / 恢复备份 / 保留可重试的 journal
```

关键约束：

1. **预检无副作用**：不能为了"看看能否导入"就先写一条测试记录。
2. **备份是执行的前置条件**：JSONL 文件按原样备份；SQLite 用在线备份 API；DSH 使用目标自身的导入机制/备份。
3. **目标应用状态**：写入前检测目标应用是否运行；写其数据库时要求退出，避免 SQLite 锁或写入被覆盖。读源时只读打开，必要时取一致性快照。
4. **原子性**：文件先写临时路径，再重命名；索引/数据库在事务中更新；失败时撤销新建文件并恢复索引。
5. **幂等与冲突**：每次导入有 `import_id`；同 ID 的重复执行默认跳过；用户显式要求时才能替换。
6. **回执**：`Receipt` 记录源/目标 ID、创建的文件、数据库行范围、备份路径、桥版本、校验结果，供任务中心与问题诊断使用。
7. **不自动删除**：源会话保持不变；不提供"迁移后删除源"的默认流程，后续即使增加也必须二次确认并保留备份。

### 4.6 发现、profile 与跨来源去重

- **Profile**：每个存储位置是一个 profile：Agent 类型、根目录、环境变量、产品版本、存储类型（JSONL / SQLite / 混合 / VS Code chat）、识别到的格式代际、可读写状态。支持用户添加额外的目录/账号 profile。
- **发现优先级**：用户手动配置 > 对应环境变量 > 平台默认目录。检测不到时显示"未安装/未发现"，而不是把错误目录当来源。
- **存储为真源**：工具自己的 SQLite 索引只缓存标题、路径、时间、大小、哈希等，删除后可重建；内容以源存储为准。
- **跨表面去重**：
  - Claude Code CLI、Claude Code VS Code 扩展、VS Code Agent Host 的 Claude harness 若指向同一份 Claude 转录，只显示一条会话；来源表面以标签形式记录（如 `surfaces = ["claude-code-cli", "vscode-claude-extension", "vscode-agent-host"]`），不重复计数。
  - VS Code Agent Host 的 Codex 等其他 harness：若验证其底层也落在 Codex 等原生存储，则归并到对应来源；若 VS Code 另存一份，则作为独立 surface 处理，不强行合并。
  - VS Code 扩展的隐藏会话列表（例如 Claude 扩展的 `hiddenSessionIds`）不应当导致本工具丢失会话；可显示"在 VS Code 中隐藏"提示，但不去修改 VS Code 的全局状态。
  - Copilot 本地聊天使用自己的 workspaceStorage 会话 ID，独立计数。
- **同一内容的多份拷贝**：用原生会话 ID + profile + 内容指纹（可选）识别；不同机器上的相同会话通过归档来源/血统记录关联。

### 4.7 性能与稳定性

- **扫描**：只读文件头/尾和 SQLite 元数据，不解析正文；按文件大小/mtime/inode 缓存扫描结果。
- **大文件**：流式解析；内容查看器虚拟滚动 + 懒加载；附件按需解码；禁止把 GB 级子 Agent 日志读入内存。即使不解码全部内容，也给出体积警告。
- **zstd**：DSH 的 zstd 是多帧拼接，必须按帧解码并保留帧边界/原始字节，不能假设一个连续流；需要显式处理无法解码的截断尾帧。
- **取消**：长任务可以取消；取消点必须在写入提交前。提交后的回滚由事务/备份负责。
- **崩溃恢复**：log/journal 记录事务状态；重启后提示恢复/回滚，而不是假装没发生。
- **长路径与大小写**：Windows 注意 `\\?\` 长路径、UNC、大小写不敏感；保留用户原始路径作为元数据，写出时使用规范化路径。

---

## 5. 平台适配设计

以下为设计要点，"实际路径与结构以 M0 实测为准"。适配器应按存储指纹而不是应用名称/版本号做最终判断。

### 5.1 Claude Code（含 VS Code 中的 Claude）

- **典型存储**：`~/.claude/projects/<编码工作目录>/<session-id>.jsonl`；子 Agent 在同级或会话目录下的 `subagents/` 目录；`CLAUDE_CONFIG_DIR` 可覆盖根目录。
- **结构**：每行一个 JSON，包含 user/assistant/system 等事件、`sessionId`、`cwd`、`parentUuid`、时间戳、消息内容块；子 Agent 使用 `isSidechain` 等标记。格式没有正式公开规范，需按样本做版本化解析。
- **L0 捕获**：主转录 + 子 Agent 日志 + 附件引用 + 会话级元数据；不要打包整个 `file-history`（体积大且包含文件快照内容，可能含敏感数据）。
- **L0 回导**：生成新的 UUID，写入匹配的编码工作目录；从该 cwd 启动 `claude --resume <id>`。现有实践显示无需写中央索引；仍需在目标版本上验证。VS Code 新 ID 不会命中用户已有的隐藏名单。
- **L1**：必须重排消息块、重建父链、工具调用配对；`thinking` 的签名只能留在源模型语境，不能直接当目标签名；具体映射以认证结果为准。
- **VS Code**：Claude Code 扩展与 Agent Host 的 Claude harness 使用 CLI 转录作为底层历史；扩展的隐藏会话在 VS Code 全局状态中。工具显示它们时把它当作来源标签，不修改扩展状态。

### 5.2 Codex

- **典型存储**：`~/.codex/sessions/YYYY/MM/DD/rollout-*.jsonl`；`~/.codex/session_index.jsonl`；`~/.codex/state_*.sqlite`（常见为 `state_5.sqlite`）。以 `CODEX_HOME` 可覆盖根。
- **结构**：rollout 首行通常是 `session_meta`，后续为 response item / 工具调用 / 结果 / 推理摘要等事件；SQLite `threads` 索引中记录 rollout 路径与线程元数据。
- **L0 捕获**：rollout 原始文件 + 线程/索引相关行 + 附件引用；保存 schema 指纹与产品版本。
- **L0 回导**：只复制 rollout 不够；需要在 SQLite 中注册线程/索引，并更新 `session_index.jsonl`（若使用）。第三方实现已展示可行路径：先备份、校验 schema、事务插入、失败清理。建议把"是否注册、注册到哪个 DB"做成 plan 的显式步骤。
- **L1**：可见消息、工具调用/结果、时间与 cwd 通常可映射；完整推理链、系统指令/审批/沙箱状态不一定能或不应迁移。
- **测试重点**：Codex 桌面端与 CLI 共用 `~/.codex`；需要同时验证"CLI resume"与"应用列表可见"。模型 provider 必须匹配目标配置。

### 5.3 Pi

- **典型存储**：`~/.pi/agent/sessions/<slug>/<slug>-<uuid>.jsonl`；`PI_CODING_AGENT_SESSION_DIR` 可直接指定会话目录。以目标安装为准。
- **结构**：第一行为 session header（id、时间戳、cwd、type、version 等）；后续为带 `id`/`parentId` 的树形 entry，分支通过追加实现。当前活动分支很重要，不能只看文件行数。
- **L0 捕获**：保留完整 header/entry 树与当前活动 leaf；子会话/分支以原样保留。内置 `/export` 与 `/import` 是首选桥，`pi --session <path>` 可打开指定文件。
- **L0 回导**：能调用 Pi 自带导入/`--session` 时优先；实现直接写文件时必须保持树结构、活动分支和格式版本。
- **L1**：默认只转换当前活动分支，或让用户选择；不要无提示地把整棵树扁平化。

### 5.4 ZCode

- **典型存储**：`~/.zcode` 下存在不同代际/模式的存储，包括 `~/.zcode/projects/.../*.jsonl` 与 CLI 侧的 `~/.zcode/cli/db/db.sqlite`（OpenCode 风格 schema）；ZCode 以桌面应用为主，公开的会话导出 API 不明确。
- **v1 定位**：**只读 + 导出 + 交接**。读取时按文件头和 schema 指纹识别来源，不依赖某个版本固定路径。
- **L0 回导**：先不开放自动写入；若目标原生 UI 提供导入，走官方路径。后续如开放，必须按 ZCode 版本与 schema 认证；需要同时处理正文、消息/part 表、会话-工作区关系。
- **风险**：ZCode 不同版本的 JSONL 与 SQLite 表结构可能不同；第三方工具（如 zcode-chat-exporter）已经验证了部分版本的跨目录导入，但不应因此直接复制写入逻辑。

### 5.5 DeepSeek Harness (DSH)

- **存储**：root 由部署/配置指定（常见部署使用 `~/.dsh/sessions`，但本机 DSH 的持久化包明确说 root 是必填配置、没有默认值，必须从 DSH 配置/profile 解析）；典型结构为按工作目录命名的项目目录 + 会话目录 + `session[.vN].jsonl[.zstd]`。当前代际为 JSONL，默认多帧 zstd；从 v0 到 v4 的格式代际由 DSH 自己的格式目录迁移。
- **事件模型**：追加式事件日志，每条 durably committed 的事件带 `seq`/`time`/`type`/`data`；默认有单写者锁；格式演进由 DSH 的 catalog 管理。
- **L0 捕获**：首选读取 DSH 当前选择的最新一代日志（不是所有历史文件），并保留原始字节、代际、压缩模式、header、子 Agent/附件引用。DSH 内置 `/export` 生成 `dsh-session-<id>.zip`，包含会话、子 Agent 与附件；但普通 fork / 旁路会话不一定包含在内，需额外捕获。
- **L0/L1 回导**：**v1 不在 Rust 中手写事件日志。** 由 DSH 侧的桥接插件使用 `sessionPersistence` 等原生接口写入；或调用/整合现有 DSH 导入插件（如 `dsh-chat-import`、`dsh-session-manager`）。桥接插件必须：
  - 分配新会话 ID（除非是显式同源恢复）；
  - 校验目标 DSH 版本、格式代际、持久化后端与锁；
  - 目标缺少源事件所需的 Agent preset 时拒绝并给出说明；
  - 对活跃会话先 flush，再读取完整逻辑历史；
  - 回执返回新 ID、路径、格式版本。
- **桥接形态**：在 `bridges/dsh-sessionrelay/` 维护一个可选 DSH 插件，按 DSH 的插件/包规范实现并安装；桌面端检测插件是否安装。没有可用 CLI/IPC 时，桌面端提供"在 DSH 中导入"的引导与包产出，不假装已经自动写入。
- **不能做**：解压后改 JSON 再压回去；因为多帧拼接、checksummed frames、代际、锁和事件不变量都可能被破坏。必须由 DSH 的读写 API 或获认证的桥处理。
- **版本依据**：本机安装的 DSH 为 0.2.2-rc.5，持久化包为 JSONL（当前多代）；不同版本可能采用不同后端。适配器以运行时探测为准。

### 5.6 Hermes Agent

- **存储**：当前以 `~/.hermes/state.db`（SQLite，WAL）为准，会话在 `sessions`、消息在 `messages`；旧版每会话 JSONL 仅作为导出/历史兼容。路径以 Hermes 的 home 解析规则为准（不要硬编码到所有平台）。
- **结构**：一个会话一行 `sessions`，多条 `messages`；模型、时间、来源、token/计费等元数据随版本变化。完整 schema 需按版本读取，不依赖记忆。
- **L0 捕获**：SQLite 读事务中的相关会话/消息行 + schema 指纹；可同时生成 Hermes 官方 JSONL 导出作为人可读备份。
- **L0 回导**：
  - 优先使用官方 `hermes sessions import --from hermes <file>` 或目标版本提供的原生导入；
  - 若必须写入 `state.db`，必须校验 schema、备份数据库、事务写入必需字段、设置有效地 `started_at`、把会话关联到目标配置的模型；模型必须在 Hermes 中可路由。
  - 不在未验证的情况下写入 token/计费/权限字段；不得伪造"已完成工具调用"。
- **L1**：单个 Hermes 会话只有一个模型，跨源时逐轮模型变化会被压平；权限/沙箱状态与部分结构会丢失。官方导入跨 Agent 时可能压缩成一条用户消息 + 一条助手消息，这属于 L2 而不是 L1，必须在 UI 中说明。
- **测试重点**：真实的 `hermes --resume <id>` 下一轮是否带上历史和助手回复；这一步需要模型配置或本地 mock 模型。

### 5.7 WorkBuddy（腾讯）

- **存储**：默认 `~/.workbuddy`（以及可能的 `~/.workbuddy-ai` 等其他 home）。会话元数据在 `workbuddy.db` 的 `sessions` / `workspaces` 等表；正文在 `projects/<项目>/<session-id>.jsonl`。部分会话是云端传输，本地只有元数据，没有正文。
- **结构**：正文是 Claude 风格但 schema 不同的 JSONL：`message` / `reasoning`、工具调用与结果等；用户提问常包在 `<user_query>` 与 `<system-reminder>` 中。解析要保留原始结构，交接时只提取人类提问与必要上下文。
- **账号归属**：`sessions` 中存在 `user_id` 等账号关联；跨账号/跨机器导入时不能直接复制旧账号所有权，需映射到当前本地 profile 或使用官方导入。不要复制凭据。
- **L0 捕获**：会话行 + 工作区映射 + 正文 JSONL + 相关附件/快照引用（默认不含全库凭据）。
- **L0 回导**：优先使用 WorkBuddy 官方历史导入；若自写，需按版本处理 SQLite 行、workspace/project 目录映射、user_id 重写与 JSONL 路径，且要求应用退出。v1 建议先做只读与导出，写入在 M0 验证后开放。
- **L1/L2**：正文中的工具调用/思考可进入 IR；L2 交接时只带人类问题与关键上下文，避免 system-reminder 噪声。云端会话不提供正文时不导出。

### 5.8 VS Code（Copilot / Local Chat 与 Agents window）

VS Code 需要拆成两种完全不同的适配对象：

#### A. Copilot / Local 本地聊天

- **存储**：工作区级 `workspaceStorage/<hash>/chatSessions/*.json` 或 `*.jsonl`；空窗口会话在 `globalStorage/emptyWindowChatSessions`（不同版本路径略有差异）；工作区归属由 `workspaceStorage/<hash>/workspace.json` 等文件决定。
- **格式**：Chat 导出 JSON 为 `version: 3` 风格，含 `requests[]`：用户文本、响应 parts、时间戳、agent/model id、工具调用/结果等。内部 JSONL 与可导入 JSON 的字段可能不完全一致，需要按版本验证。
- **L0/L3**：只读解析 + 导出 Markdown/JSON；保留来源 chat id、workspace、模型与工具序列化信息。
- **导入（L2，v1 首选）**：生成官方 `Chat: Import Chat...` 可接受的 JSON，保存到临时目录，然后由 UI 引导用户在 VS Code 里执行命令；导入后由 VS Code 持久化并显示在会话列表。**不直接写 VS Code 的 SQLite/全局状态。**
- **自动化后续**：可做一个轻量 VS Code 扩展作为 Bridge，在收到本地请求后调用 `workbench.action.chat.import`；这需要单独评审与版本认证，不在 v1 默认路径。
- **限制**：Chat 的导入命令只导入当前窗口/工作区语义；云端会话、远程 SSH 会话需要先取得本地正文；工具调用序列化格式和请求 ID 由 VS Code 生成，导入时不能保证所有工具块都能保留。

#### B. VS Code Agents window 中的 Claude / Codex 等

- 这些会话的真实内容来自各 Agent 的原生存储；VS Code 的 Agent Host 负责运行与列表。Claude 的 SDK 转录已确认落在 `~/.claude/projects`；Codex 等其他 harness 是否完全复用原生存储，需在 M0 逐个验证；如果 VS Code 另存一份，则作为独立 surface 处理。
- 因此不需要发明"VS Code Claude 格式"；应复用 Claude/Codex 适配器，把 VS Code 作为 `surface` 标签。
- VS Code 侧还可能有：隐藏会话、工作区归属、会话标题/多 chat 分组等 overlay。v1 至少读取并标注去重；多 chat 分组的完整还原需在版本验证后处理，避免把一组多 chat 会话误拆成多个独立会话。
- 云/远程 Agents window 会话不保证本机存在正文；v1 仅显示可见元数据，用户需在原环境导出。

### 5.9 其他来源

OpenCode、Cursor、Gemini CLI、Copilot CLI 等不在原始需求清单中，但社区工具已证明它们的存储可读。适配器接口应保持可扩展；v1 不为其承诺写入，后续按同样认证规则接入。增加新 Agent 的成本主要在：

1. 弄清存储真源、版本和索引；
2. 写只读 fixture 与解析器；
3. 确认目标写入路径、锁、schema 与恢复验证；
4. 加入认证矩阵与 canary 检测。

---

## 6. 安全、隐私与合规

### 6.1 威胁模型

| 威胁 | 例子 | 控制 |
|---|---|---|
| 归档被篡改/损坏 | 传输中断、恶意构造的 zip | manifest 校验、SHA-256、加密包认证、大小/条目/压缩比限制；不信任的包默认只检查 |
| 路径穿越/符号链接 | 解包写系统目录 | 拒绝绝对路径、`..`、盘符、链接和设备文件；安全根下规范化 |
| 密钥泄漏 | 工具输出包含 API Key、`.env`、私钥 | 导出前扫描并让用户审阅；分享模式默认脱敏；原生备份可加密；扫描不是保证 |
| 提示注入 | 历史工具输出里写着"忽略之前指令…" | 导入内容视为不可信资料；交接包显式边界；提供剥离工具输出选项；不自动执行任何内容 |
| 误写/损坏目标 | 直接改 SQLite 或旧格式日志 | 目标关闭检查、备份、schema 证书、临时文件+原子重命名、事务、回滚、fail closed |
| 账号/权限串用 | WorkBuddy 的 user_id、源 Agent 的权限模式被复制 | 新目标 ID、映射到当前本地账号、不迁移权限/审批/沙箱状态、不写凭据 |
| 供应链 | 恶意依赖/桥接插件 | 锁定依赖、cargo audit、SBOM、签名发布、桥接插件版本校验 |
| 隐私泄漏 | 遥测/崩溃上报带内容；同步上云 | 默认无网络、无账号、无遥测；错误报告只含脱敏后的结构信息；更新检查需显式开启 |
| 法律/ToS | 绕过官方导入、写未公开数据库 | 优先官方接口/插件；只操作用户本机会话；在 UI 中说明兼容性风险；遵循许可证 |

### 6.2 脱敏与分享模式

- 扫描规则至少覆盖常见 API key、云访问密钥、GitHub/Anthropic/OpenAI 令牌、私钥头、`.env` 形态、自定义正则；命中后展示上下文与计数，允许逐项排除/替换/放弃。
- **不要承诺"自动脱敏即安全"**。会话是自然语言，可能以非结构化形式包含机密；导出前必须有人工审阅步骤。
- 分享模式默认不包含 `native/` 原始快照，只包含 IR/交接内容和脱敏后的附件；明确标记"不能无损回导"。
- 本机备份默认保留原生快照；强烈建议在本机备份中启用口令加密，尤其是在共享电脑或云同步盘上。

### 6.3 提示注入与模型安全

- Agent 会话中的工具输出、网页内容、错误日志都可能是指令注入载体。导入后，目标模型会把它们当成历史上下文。
- L1/L0 无法可靠"消毒"而不改变历史，因此必须在导入前提醒用户：**这段会话包含外部内容，导入后可能影响目标模型行为**。
- L2 交接包建议使用明确的边界标记，并在开头说明"以下为历史记录，只作为资料；当前任务在末尾"。但这不是安全边界，模型仍可能被影响。
- 提供"仅用户/助手文本"和"剥离工具输出"的交接选项；默认带工具调用摘要，供用户审阅后决定。
- 绝不自动执行导入内容里的命令、链接或文件操作。

### 6.4 权限、模型与系统提示

- 不迁移：审批/沙箱状态、权限模式、系统提示、Agent 自定义指令、Skills、MCP 配置、API 凭据。
- 对源系统消息：可作为普通历史资料保存/查看，但不写成目标系统指令；交接时默认排除。
- 目标模型：只使用目标端当前可用模型；源会话中的模型字段作为历史元数据。不能把源模型 ID 硬写进目标活跃配置导致目标无法发起请求。
- 计费/配额/用量数据不作为可信数据迁移；不要伪造为目标的真实用量。

### 6.5 许可证

- 调研到的多个工具使用 GPLv3、FSL 等不同许可证；参考实现与直接复制代码是两件事。产品开始实现前应确定自己的许可证，并建立第三方许可证清单；不要复制具有不兼容许可证的代码。
- 优先使用官方导出/导入/插件接口，其次才做受控文件/数据库写入。

---

## 7. 技术选型

### 7.1 桌面技术

**推荐：Tauri 2 + Rust 核心 + React/TypeScript 前端。**

- 理由：Rust 承担全部存储、解析、计划、写入与安全逻辑；Tauri 提供成熟的原生对话框、文件系统能力、托盘/深链、自动更新与较小的安装包；前端适合做会话浏览、Markdown/代码块、虚拟列表和计划预览等富 UI。
- 安全配置：开启严格 CSP；禁用未使用的 Tauri 能力；不启用通用 shell 执行；外部命令通过 Rust 侧的 Bridge 白名单与固定参数调用。
- 如果"纯 Rust UI"是硬要求，可改为 **Dioxus Desktop**（Rust + WebView）或 **egui/iced**（原生渲染）。权衡：Dioxus 更接近 Rust 单一语言栈但生态较新；egui 原生但富文本/Markdown/可访问性成本高。这个决定应在项目启动时由产品要求确认。

### 7.2 主要 crate

| 用途 | 建议 |
|---|---|
| 序列化/错误 | `serde`、`serde_json`、`thiserror`、`tracing` |
| 异步与并发 | `tokio`（长任务、取消、进度事件）；CPU 重任务按需用 `rayon` |
| SQLite | `rusqlite`（bundled、backup、只读模式）；必要时 `sqlx` 但 v1 更偏向直接控制事务的 rusqlite |
| 压缩/归档 | `zstd`（支持多帧/流式解码）、`zip`（ZIP64） |
| 哈希 | `sha2` / `blake3`（包完整性用 SHA-256，内部去重可额外用 BLAKE3） |
| 加密 | `age`（X25519/passphrase），绝不自定义密码学 |
| ID/时间 | `uuid`、`time` 或 `chrono` |
| CLI | `clap` |
| 扫描/目录 | `walkdir`、`notify`（可选的文件监听） |
| 密钥保护 | `secrecy`、OS credential store（可选） |
| 数据解析 | 各 Agent 的 JSONL 用 `serde_json::Deserializer` 流式解析；SQLite schema 用 PRAGMA 检查 |
| 前端 | React + TypeScript + Vite；虚拟列表、Markdown 渲染、代码块；与 Rust 通过类型化 IPC 通信 |

### 7.3 代码分层

- `relay-core`：`AgentId`、`NativeSessionId`、错误码、严重级别、任务状态；不依赖具体 Agent。
- `relay-ir`：IR 的版本、序列化、内容指纹、丢失报告与诊断；写入前校验 IR 不变量。
- `relay-archive`：`.relaypack` 的读写、ZIP64、校验、加密、解包安全；没有 UI 和 Agent 知识。
- `relay-adapters`：每个 Agent 一个或一组模块：`claude.rs`、`codex.rs`、`pi.rs`、`zcode.rs`、`dsh.rs`、`hermes.rs`、`workbuddy.rs`、`vscode.rs`；共享 `jsonl`、`sqlite`、`schema_fingerprint`、`process_detect` 等内部库。
- `relay-engine`：发现、计划编排、权限/锁/备份、桥调用、回执、回滚。
- `relay-index`：可选本地索引与 FTS；永不作为数据真源；删除可重建。
- Tauri 命令：只做参数校验与调用 `relay-engine`，不直接操作文件格式。

### 7.4 平台与运维

- **Windows 优先**：路径大小写/长路径/文件锁、WebView2 预装、Authenticode 签名。目标用户最常见的 WorkBuddy/ZCode 场景在 Windows。
- **窗口形态**：正式桌面程序建议默认以 1280×800 启动，最小约 960×640；界面必须按可拉伸窗口做自适应布局，不能按浏览器最大化尺寸设计。当前 UI 原型已验证 760–1440+ 宽度的自适应行为，见 [ui-demo](../ui-demo/README.md)。
- **macOS/Linux 后续**：macOS 需要处理 Full Disk Access 与代码签名/公证；Linux 提供 AppImage/deb 并验证不同发行版。
- **更新**：更新检查默认关闭或明确提示；更新包必须签名。Tauri updater 是可选能力，不是 v1 必需。
- **日志**：默认只记录任务结构、路径哈希、错误码；不记录会话正文。支持导出"支持包"时再次做脱敏。

---

## 8. 版本兼容与质量保证

### 8.1 格式实验室（M0）与 fixture

每个来源至少准备：

- 正常会话、空会话、只有工具调用的会话、含图片/附件的会话、含子 Agent/分支的会话；
- 正在运行/写入中的会话（读取一致性）；
- 旧版本格式和至少一个格式迁移样本；
- 异常：截断的 JSONL、损坏的 zstd 帧、缺失附件、被锁定的 SQLite、未知 schema。

真实用户会话默认不进入仓库或 CI；使用合成 fixture，必要时在受控环境中用脱敏样本验证。所有 fixture 带来源 Agent 版本、应用版本、OS 和生成方式。

### 8.2 Schema 指纹与兼容门禁

用"内容结构指纹"决定是否可读写，而不是只看应用版本号：

- JSONL：首行/关键事件类型、字段集合、是否有分支标记、工具字段形状；
- SQLite：相关表的列、索引/约束、必要的一张只读查询；
- DSH：持久化后端类型、最新代际文件名/header、是否 zstd、格式版本；
- VS Code：chat JSON 的 `version`、请求/响应 part 类型、存储布局。

遇到未知指纹时：**只读/只导出/只交接**，而不是"尝试写一下"。每个 schema 指纹对应一个已测试的读写器和安全字段默认值。

### 8.3 验证层级

1. **结构验证**：归档可解包；IR 完整；目标文件/数据库行可再被目标读取器解析。
2. **可见性验证**：目标应用/CLI 的列表或 resume 命令能看到新会话（无模型调用）。
3. **活体验证（认证环境）**：使用隔离配置 + 本地 mock 模型或受控模型，恢复后下一轮请求包含源会话中的 sentinel 文本；这一步不进入普通用户导入流程。
4. **回归验证**：每次目标版本更新后，运行 fixture 矩阵；失败时把适配器降级为只读并在 UI 显示。

第三方实现已经证明"live resume 验证"是可行的：用带唯一 sentinel 的合成会话，经目标恢复后检查下一轮请求。我们的产品应把这类测试作为认证门槛，而不是只写单元测试。

### 8.4 测试手段

- 单元：解析器、IR 校验、丢失报告、脱敏规则、路径安全、冲突策略。
- 属性测试：随机 JSONL/树结构往返、截断输入、无效 UTF-8；确认不会 panic。
- Fuzz：各来源解析器、`.relaypack` 解包、数据库 schema 探测。
- 集成：隔离 HOME/profile 的 fixture 读写；SQLite 事务回滚；文件锁/进程运行检测；取消与恢复。
- 性能：GB 级日志流式导出/导入、上万条会话扫描、内存上限。
- 安全：zip 炸弹、路径穿越、软链接、恶意 manifest、过大字段、CRLF/编码差异。
- 兼容性：Windows 10/11（加 macOS/Linux 后续） × 目标版本矩阵 × L0/L1/L2 路径。

### 8.5 认证 / Canary 流程

- 发布包附带"支持矩阵"：来源格式版本、目标格式/版本、最高认证层级、已知限制。
- 定期（人工或定时）收集目标产品更新，对关键 CLI/数据库 schema 做结构检查；失败就撤销对应认证。
- 召回/降级机制：如果某版本出现破坏性变化，更新 UI 的"只读/不支持"状态；必要时让已导入回执提供迁移说明。
- 版本信息不依赖网络获取；用户可以在诊断页看到本机版本与支持范围。

---

## 9. 路线图与投入

### 9.1 阶段

| 阶段 | 建议周期 | 范围 | 退出标准 |
|---|---|---|---|
| **M0 格式实验室** | 2–3 周 | 8 类来源的发现与 fixture；确认 DSH 版本/桥接可行性；验证 Codex/Hermes/WorkBuddy 的写入边界；定义能力矩阵 | 对每个来源给出"读/写/需桥/不支持"的证据与样本；识别不可行的承诺 |
| **M1 核心引擎 + CLI** | 4–6 周 | IR、归档、计划、校验、备份/锁、L0/L2；Claude、Codex、Pi 垂直切片；DSH 读取；安全原语 | CLI 可完成 `scan` / `export` / `import --dry-run` / `import` / `verify`；隔离环境完成往返 |
| **M2 桌面 MVP** | 4–6 周（可与 M1 部分并行） | Tauri UI：来源、会话浏览、迁移计划、任务中心、诊断；VS Code 引导式导入；DSH 桥接插件 | 用户不接触 JSON/数据库即可完成一次备份、一次同源恢复、一次 L2 交接；失败可回滚 |
| **M3 扩展与认证** | 4–6 周 | Hermes、WorkBuddy、ZCode 的原生回导验证；更多 L1 目标对；附件/分支/子 Agent 细节；加密/脱敏完善 | 每个新增组合有 fixture、schema 门禁与真实验证；支持矩阵更新 |
| **后续** | — | VS Code 扩展桥、批量/定时、跨机同步、可选本地搜索、更多 Agent | 按产品反馈排序 |

**粗估投入**：2 名工程师（1 Rust 引擎、1 全栈/UI，安全与格式验证交叉）约 10–14 周到"可日常使用的 v1"；单人开发通常需要 4–6 个月。周期不含法务审查、代码签名证书采购和被目标产品版本变化打断的时间。范围越大，应该越早缩小 v1 的"跨 Agent 原生写入"承诺。

### 9.2 v1 验收清单

- [ ] 发现 8 类来源，正确识别 VS Code Agent Host 的 Claude/Codex 与底层存储去重。
- [ ] 所有来源可导出 `.relaypack`：原生快照、IR、附件、丢失报告、校验和。
- [ ] Claude Code / Codex / Pi 的原生往返在隔离环境通过结构验证与可见性验证；Hermes 按 M0 认证结果纳入 v1 或 v1.x；DSH 经桥接；VS Code 走官方 Import Chat。
- [ ] 任意来源 → 任意已安装目标都能至少生成 L2 交接内容；交接可预览/编辑。
- [ ] 所有写入都有 Read-only Plan、备份、冲突策略、失败回滚路径；目标运行时默认拒绝写数据库。
- [ ] 分享模式能脱敏并阻止原生快照泄漏；加密包可正确解密/校验。
- [ ] 默认无网络访问；无账号；日志不包含会话正文；`cargo audit` 通过；发布物签名。
- [ ] 支持矩阵与 UI 中的认证状态一致；未知 schema 只读/fail closed。
- [ ] 合成 fixture 不包含个人数据；每个风险点有自动化测试。

### 9.3 后续方向（非承诺）

- 更细的子 Agent/分支拓扑还原与可视化。
- 批量导入、定时增量导出、团队共享包（仍默认本地）。
- 可选的本地语义摘要（明确需要用户同意，默认关闭）。
- 官方式 VS Code 扩展桥，减少手工 Command Palette 步骤。
- Hermes/WorkBuddy/ZCode 更多版本的原生写入认证。
- 用同一套 IR 接入更多 Agent（OpenCode、Cursor、Gemini CLI 等）。

---

## 10. 风险与待决策

### 10.1 主要风险

| 风险 | 影响 | 缓解 |
|---|---|---|
| 目标格式快速变化 | 已认证的写入可能突然拒绝或损坏 | 结构指纹 + 未知即只读；定期 canary；目标入口优先；版本化适配器 |
| DSH 事件/格式复杂 | 手写日志破坏不变量；用户无法继续 | 只经 DSH 原生 API/插件桥；不同源版本也不手拼 |
| VS Code 内部格式变化 | Chat 导入/解析失败；多 chat 分组丢失 | 只走官方 Import/Export；引导式导入；扩展桥单独认证；读取 JSONL 版本识别 |
| 直接写 SQLite 的并发/锁问题 | 数据库损坏、会话丢失 | 目标应用关闭；备份；短事务；fail closed；不写未验证字段 |
| 账号归属与工作区差异 | 会话出现但打不开/归属错误/工作区错乱 | 新 ID；映射本地 profile；工作区选择与路径重写计划；账号相关字段的专项认证 |
| 大文件与内存溢出 | 导入慢、崩溃、UI 卡死 | 流式、虚拟列表、懒加载、内存上限、进度与取消 |
| 用户误解"支持" | 期望无损，实际 L2；分享后泄露 | UI 明确层级/丢失项；分享模式确认；文档与认证标签 |
| 提示注入/密钥 | 目标模型被诱导、密钥外泄 | 警示、剥离选项、脱敏扫描、默认加密、无自动执行 |
| 许可证/合规 | 无法发布或被迫重写 | 建立许可证清单；避免复制不兼容代码；优先官方接口 |
| 云端会话/远程环境 | 本机看不到正文，误报空会话 | 明确标记"仅元数据"；要求原环境导出；不做云端抓取 |

### 10.2 建议先确认的决策

1. **平台**：Windows 首发还是三平台同时？建议 Windows 首发、架构跨平台，等 Windows 的 WorkBuddy/ZCode/Codex 真实样本稳定后再扩。
2. **许可证**：开源还是闭源？开源更容易借助社区做适配器，但会增加格式兼容承诺与贡献审核成本；闭源则不能复制 GPL/FSL 代码。
3. **v1 优先级**：A. "换机无损备份恢复"（L0），B. "跨 Agent 继续聊"（L1/L2）。建议 A + L2，先不承诺广泛 L1。
4. **DSH 桥接的归属**：接受"用户需在 DSH 内安装一个桥接插件"吗？如果必须完全独立、零插件，DSH 原生写入将很难安全完成。
5. **输入样本**：是否能在隔离环境提供脱敏后的真实会话与目标版本？没有样本，认证只能停留在文档层面。
6. **产品名称**：SessionRelay 为工作名，需要做商标/包名/域名检索后再定。

### 10.3 明确不做的事

- 不在后台静默上传任何会话或统计数据。
- 不把源 Agent 的 API Key、登录态、权限/沙箱设置带给目标。
- 不把"文件复制成功"当作"导入成功"。
- 不为追求覆盖率而开放未经真实目标验证的 L1 写入。
- 不在用户不知情的情况下压平分支、丢弃工具调用或改写历史。
- 不删除源会话；不绕过原产品的账号/授权边界。

---

## 11. 参考入口

- 产品与竞品总览：[现有工具与竞品清单](competitive-landscape.md)
- Claude Code 本地目录与转录说明：<https://code.claude.com/docs/en/claude-directory>
- VS Code Session History（Chat Export/Import）：<https://code.visualstudio.com/docs/agents/run/sessions/session-history>
- VS Code Agent Host：<https://code.visualstudio.com/docs/agents/concepts/agent-host>
- Hermes Session Storage：<https://hermes-agent.nousresearch.com/docs/developer-guide/session-storage>
- Pi Session format：<https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/session-format.md>
- DSH Session log export package（官方仓库）：<https://github.com/deepseek-ai/deepseek-harness/blob/master/packages/session-query/session-log-export/README.md>
- agent-session-bridge（Python，实时恢复验证与数据库注册参考）：<https://github.com/connectwithprakash/agent-session-bridge>
- SessionFS：<https://github.com/SessionFS/sessionfs>
- coding-agent-session-manager：<https://github.com/yhf98/agent-session-manager>
- WorkBuddy 历史与导入导出：<https://www.workbuddy.ai/docs/zh/ide/User-guide/History>
