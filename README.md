# SessionRelay

把 Claude Code、VS Code Copilot Agent Host、DeepSeek Harness、Pi、Codex 里攒了几个月的 AI 对话，完整搬到下一台电脑，或者交接给下一个 Agent。

![SessionRelay 概览：本机发现的全部会话](docs/screenshots/tauri-live-dashboard-after-export.png)

## 为什么做这个

换电脑、重装系统、从 Claude Code 换到 Copilot 的时候，真正丢东西的从来不是代码，而是和 Agent 攒下的对话上下文：踩过哪些坑、定过哪些方案、哪个模块讨论到一半。这些数据散在各家的私有存储里——SQLite、JSONL、zstd 压缩帧——格式互不兼容，直接手改目标数据库又很容易把对方的 Agent 弄坏。

SessionRelay 只做三件事，每件都做扎实：

1. **读** — 从各 Agent 的本地存储里发现并解析会话。只读，永远不碰源数据。
2. **打包** — 导出成 `.relaypack` 归档：原生文件 + 规范化副本 + SHA-256 校验和，可 `verify`。
3. **写回** — 先预演（列出全部冲突和将写入的内容），确认后备份目标、写入、重新解析验证；失败自动回滚。

## 现在就能做什么

- **VS Code Agent Host**：按「项目 → session → chat」树浏览；整项目导出（中央库、逐 chat 数据、Claude 原生转录、Agents 窗口缓存）；导入时选目标项目文件夹，预演通过后才写入。已在隔离的 VS Code profile 里验证过会话树恢复。
- **Claude Code**：扫描、导出、L0 原生回导（计划 → 冲突检查 → 备份 → 写入 → 验证）。
- **DeepSeek Harness**：v4 会话只读解析与导出，含图像附件。
- **Pi**：扫描、导出、L0 原生回导（按归档内的原路径写回会话根目录；CLI 与桌面端导入页均可用）。
- **Codex**：扫描、导出（`sessions/` 与 `archived_sessions/` 的 rollout JSONL 及 `.zst` 透明解码，含被运行中 Codex 锁定的活动文件）；L0 回导未接入。
- **上下文交接（handoff）**：从任意真实会话生成可编辑的 Markdown 交接文档，粘进新会话接着聊——不伪造工具调用，不假装是原会话。

桌面端（Tauri 2）和 CLI 共用同一套 Rust 引擎。不想编译的话，直接用浏览器打开 [ui-demo/SessionRelay-UI-Demo.html](ui-demo/SessionRelay-UI-Demo.html) 就能点完整交互流程（单文件、离线、演示数据）。

![会话详情：消息流与工具调用](docs/screenshots/tauri-live-session.png)

![VS Code Agent Host：项目树、chat 结构与导入预演](docs/screenshots/tauri-live-agent-host.png)

## 支持情况

| 来源 | 读取/浏览 | 导出 .relaypack | 原生写回 |
|---|---|---|---|
| Claude Code | ✓ | ✓ | ✓（L0） |
| VS Code Agent Host | ✓ | ✓（项目级） | ✓（项目级，需关闭 VS Code） |
| DeepSeek Harness | ✓（v4） | ✓ | 未接入，走桥接方案 |
| Pi | ✓ | ✓ | ✓（L0） |
| Codex | ✓（jsonl / zstd） | ✓ | 未接入（L0 计划中） |
| Hermes / WorkBuddy / ZCode | 规划中 | 规划中 | 未开始 |

「导出」指生成无损归档；「写回」指目标 Agent 认识这个会话、能打开继续用。两者不是一回事，表里分开列。

参考数字：169 个本机会话（约 1.3 GB）全量扫描约 4 秒。

## 上手

**下载**：[Releases](https://github.com/HobinT/SessionRelay/releases/tag/v0.1.0) 提供 Windows 便携包（CLI 与桌面版），解压即用。

**零安装体验**：浏览器打开 `ui-demo/SessionRelay-UI-Demo.html`。

**源码运行**（Windows，需要 Rust GNU 工具链 + Node.js）：

```powershell
npm.cmd install
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\dev.ps1    # 桌面端
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\cli.ps1 scan  # CLI
```

**构建**（产物在 `release\`，便携目录，不生成安装包）：

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\build.ps1
```

**CLI 常用命令**（以构建出的 `release\sessionrelay.exe` 为例）：

```powershell
sessionrelay doctor                                        # 本机存储根与可用适配器
sessionrelay scan                                          # 列出全部本地会话
sessionrelay scan --agent dsh --json                       # 只扫 DSH，JSON 输出

sessionrelay agent-host projects                           # Agent Host 项目列表
sessionrelay agent-host export --project "我的项目" -o myproject.agent-host.relaypack
sessionrelay agent-host import myproject.agent-host.relaypack --target-project "D:\我的项目"          # 预演
sessionrelay agent-host import myproject.agent-host.relaypack --target-project "D:\我的项目" --apply  # 写入

sessionrelay export --agent claude-code --id <会话id> -o session.relaypack   # 单会话导出
sessionrelay verify myproject.agent-host.relaypack                            # 校验归档
sessionrelay handoff --agent claude-code --id <会话id> --to codex --full -o handoff.md  # 交接文档
sessionrelay import --to claude-code session.relaypack --apply                # Claude L0 回导
sessionrelay import --to pi session.relaypack --apply                         # Pi L0 回导
```

Agent Host 导入默认就是预演：有冲突（相同会话身份、主键冲突、目标文件已存在、包内缺 Claude 转录导致对话正文无法恢复）会列出全部原因并拒绝写入。`--apply` 要求目标机 VS Code 已关闭；`--allow-running` 可强行继续，后果自负。

## 安全模型

- 源会话**永不修改、永不删除**，所有写入都发生在目标侧。
- 写入前自动备份目标 `agent-host.db`、`state.vscdb` 及相关文件；写入中途失败会清理本次新增文件并恢复数据库。
- 预演报告支持 `--json`，可脚本化接入 CI 或批量任务。
- 不联网、无账号、无遥测，数据全程留在本地。

## 文档

| 文档 | 内容 |
|---|---|
| [实现状态](docs/implementation-status.md) | 当前版本的真实能力边界、复现命令、测试备注 |
| [产品与技术设计](docs/product-design.md) | L0 备份 / L1 转换 / L2 交接 / L3 导出四层能力模型、架构、IR 与归档格式 |
| [VS Code Agent Host 方案](docs/vscode-agent-host.md) | 存储位置、发现逻辑、导出/导入实现细节与验证记录 |
| [竞品与现有工具](docs/competitive-landscape.md) | 同类工具清单及各自局限 |
| [UI Demo 说明](ui-demo/README.md) | 演示点击路径、截图索引、响应式规则 |

## 当前边界

**设计取舍：不做跨 Agent 格式转换。** 各家的私有不变量（ID、分支、索引、审批状态、工具调用配对）太多，强行互转的结果通常是「文件写进去了，目标 Agent 不认」。SessionRelay 的边界是原样保存、安全迁移、上下文交接，不伪造「什么都能转」的假象。

**已知限制：**

- 只在 Windows 上验证过；macOS / Linux 未测试。
- 导出是明文的；敏感信息扫描、脱敏和 age 加密在路线图上，当前界面会如实标注「未扫描/未加密」。

## 路线

1. Agent Host 在已登录隔离 profile 中验证「打开会话继续对话」
2. Codex L0 回导（读取器与导出已接入）
3. 敏感信息扫描、脱敏、age 加密
4. 超大会话的流式 IO

## 交流与反馈

遇到问题、有导入导出失败的具体案例、或者希望支持新的 Agent 会话格式，欢迎提 [Issue](https://github.com/HobinT/SessionRelay/issues)。各 Agent 的存储格式变化很快，真实案例是逆向和验证的唯一依据。

<!-- 引流位：QQ 群号 / 群二维码图片，待确认后填入。建议放群而不是个人号，个人微信二维码在公开仓库里会被广告脚本扫爆。 -->

## 赞赏

如果 SessionRelay 帮你找回过丢了的对话，或者替你省下一个跟数据库死磕的通宵，方便的话，请作者喝杯咖啡。当然，不请也完全没关系——工具能用顺手，就是最好的支持。

<img src="docs/sponsor/wechat-qr.jpg" width="200" alt="微信赞赏码"> <img src="docs/sponsor/alipay-qr.jpg" width="200" alt="支付宝赞赏码">

微信（左）· 支付宝（右）

打赏全凭自愿：功能照常免费，Issue 不插队。

## 许可

基于 [MIT 许可证](LICENSE) 开源，© 2026 HobinT。
