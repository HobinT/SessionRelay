# SessionRelay UI Demo

这是一个**可以直接打开、点击体验**的前端原型，用来确认产品方向、界面风格和关键交互；在浏览器中它不连接 Rust 引擎，也不会读写真实会话或发起网络请求。

同一套界面也被 Tauri 桌面壳复用：桌面环境中 `native-bridge.js` 通过 Tauri IPC 进入 **live 模式**，使用 Rust 引擎扫描出的真实会话、按需加载详情，并实际生成 `.relaypack`。桌面端当前接入范围、限制与验证记录见 [实现状态](../docs/implementation-status.md)；在普通浏览器标签页中仍保持这里的虚构演示数据。

## 打开方式

- 推荐直接双击 [`SessionRelay-UI-Demo.html`](SessionRelay-UI-Demo.html)（单文件，离线可用）。
- 开发时打开 [`index.html`](index.html)，修改 `styles.css` / `data.js` / `views.js` / `dialogs.js` / `app.js` 后刷新即可。
- 重新生成单文件：`node ui-demo/build-standalone.mjs`

## 自适应布局

这版不再按“浏览器最大化”设计。默认形态按 **1280×800 的桌面窗口**规划，建议正式 Tauri 窗口以 1280×800 启动、最小支持约 960×640，用户可以自由拉伸。

| 可用宽度 | 布局行为 |
|---|---|
| > 1400px | 宽屏形态：完整侧栏 + 主内容 + 右侧信息栏 |
| 1241–1400px | 紧凑桌面：间距、字号、卡片和右栏宽度收紧 |
| ≤ 1240px | 右侧信息栏、会话详情信息栏、导入摘要栏改为下方堆叠卡片 |
| ≤ 1080px | 侧栏切换为图标导航，悬停可看名称；来源/快捷操作卡片堆叠 |
| ≤ 1000px | 页面标题与操作按钮上下排列；表格隐藏次要的“大小”列 |
| ≤ 900px | 导入目标卡片改为 2 列；弹窗内边距收窄 |
| ≤ 760px | 导出用途、导入方式卡片改为单列；路由卡片单列 |
| ≤ 700px | 统计卡片单列；会话表格进一步隐藏工作区/更新时间列 |
| ≤ 520px | 侧栏进一步缩小，弹窗底部操作改为纵向排列 |

窗口比例变化时，主内容区独立滚动；弹窗和侧栏不随内容撑破窗口。可以在浏览器里拖动窗口，或直接查看下方不同宽度的截图。

## 在 Tauri 桌面端

桌面端不再使用演示数据：启动时由 Rust 扫描本机来源，目前 Claude Code / Pi / DeepSeek Harness 的读取适配器已接入；不支持或未发现存储目录的来源会标记为“未接入/未发现”。扫描完成后，**会话** 页还会自动并入 VS Code Agent Host 中可见、未归档的 chat（以 VS Code 来源显示，可搜索、可筛选、可跳转；这类行是只读索引，导出与迁移走「导出包 → Agent Host」按项目进行）。会话详情、真实导出与真实交接可用；**导入** 页支持原生文件选择器，选择 `.relaypack` 后自动识别 Claude Code / Pi 会话包与 VS Code Agent Host 项目包，Claude Code 与 Pi 共用同一套预演→确认→写入流程，并使用原生文件夹选择器选择 Agent Host 目标项目。**导出包** 页提供 Agent Host 项目浏览/会话树/导出入口，Agent Host 项目包导入也统一在导入页完成（写入前要求关闭 VS Code）。

导入页和 Agent Host 导出页使用真实的 Tauri IPC 命令：`native_pick_import_pack`、`native_pick_folder`、`native_import_pack_info`、`native_claude_import_plan`、`native_claude_import_apply`、`native_pi_import_plan`、`native_pi_import_apply`、`native_agent_host_projects`、`native_agent_host_tree`、`native_agent_host_export`、`native_agent_host_import_plan`、`native_agent_host_import_apply`。真实 Tauri 的 Agent Host 端到端验证记录见 [实现状态](../docs/implementation-status.md)。

桌面端会自动应用同一套响应式布局，并在 Tauri 中启用自定义标题栏、真实窗口控制和按需加载会话详情。相关验证脚本：

- `ui-demo/tests/native-smoke.mjs`：用 mock IPC 在浏览器中验证 live 模式，包括 DSH 来源筛选与映射、Agent Host chat 并入会话页与跳转、Agent Host 项目树、Claude / Pi 导入与导出、导入预演/确认流程；
- 实际 Tauri 窗口使用 WebView2 远程调试手动验证，截图位于 `docs/screenshots/tauri-live-*.png`；Agent Host 页面见 [tauri-live-agent-host.png](../docs/screenshots/tauri-live-agent-host.png)。

## 建议体验路径

1. **概览 → 最近会话 → 重构库存同步任务**  
   查看 Claude 与 VS Code 同源会话如何被去重；展开思考摘要和工具输出。
2. **会话详情 → 导出备份**  
   依次体验「本机备份 / 加密携带 / 对外分享」、敏感信息提示、口令校验、包结构预检和导出完成。
3. **会话详情 → 交接给 Agent**  
   切换目标、范围（摘要 / 完整转录）和工具输出选项；交接内容可直接编辑，并支持下载 `.md`。
4. **侧栏 → 导入 → 预览导入计划**  
   切换导入到 Codex 或 Claude Code，观察 L2 上下文交接与 L0 原样恢复的差异；勾选确认后执行模拟导入。
5. **侧栏 → 导出包 → Agent Host 项目**  
   查看演示项目，展开 session → default/peer chat 树；观察“包含外部会话”开关和安全的导入表单/预演区域。
6. **其他页面**  
   会话列表的搜索、筛选与多选导出；导出包、任务、诊断；顶部 `Ctrl K` 聚焦搜索；右上角切换深浅主题。

## 视觉稿

`screenshots/` 保存了主要页面与弹窗的渲染截图。**主视觉稿统一为 1280×800 窗口**；另外保留了 1024×700、760×640 和 1440×900 的验证截图。

### 标准窗口：1280×800

| 文件 | 页面 |
|---|---|
| `dashboard.png` | 概览 |
| `sessions.png` | 会话库 |
| `session.png`、`session-light.png` | 会话详情（深色 / 浅色） |
| `imports.png` | 导入入口 |
| `import-plan.png`、`import-plan-l0.png`、`import-plan-bridge.png` | 导入计划（L2 / L0 / DSH 桥接） |
| `import-success.png` | 导入完成 |
| `export-step1.png`、`export-step2.png`、`export-step3.png` | 导出向导 |
| `handoff.png` | 交接弹窗 |
| `packages.png`、`tasks.png`、`diagnostics.png` | 导出包 / 任务 / 诊断 |
| `agent-host.png` | VS Code Agent Host 页面（演示项目） |

### 自适应验证

| 文件 | 宽度 |
|---|---|
| `responsive-1180-dashboard.png` | 1180×760，右栏收起到内容下方 |
| `responsive-1024-dashboard.png`、`responsive-1024-session.png`、`responsive-1024-import-plan.png`、`responsive-1024-export-step1.png` | 1024×700，图标侧栏、右栏堆叠 |
| `responsive-760-dashboard.png`、`responsive-760-session.png`、`responsive-760-import-plan.png`、`responsive-760-export-step1.png` | 760×640，单列卡片与紧凑弹窗 |
| `wide-1440-dashboard.png`、`wide-1440-session.png` | 1440×900，宽屏下自动放宽 |

## 说明

- 页面中的会话、路径、计数和哈希全部是演示数据，不对应任何真实用户会话。
- 模拟的「开始导出」「确认导入」只更新前端状态，不会在磁盘上生成 `.relaypack`。
- 原型没有账号系统、遥测、云端请求或外部 CDN 依赖。
- 不要用 `file://` 之外的部署方式替代 Tauri；正式产品会把同样的界面接在 Rust 引擎和 Tauri 2 上。
- 交互冒烟测试见 [`tests/interaction-smoke.mjs`](tests/interaction-smoke.mjs)，需要本机已安装 Edge；它会启动无头浏览器并点击关键流程。运行：`node ui-demo/tests/interaction-smoke.mjs`。
- 自适应布局测试见 [`tests/layout-smoke.mjs`](tests/layout-smoke.mjs)，会在 1440、1280、1180、1024、900、760 六种宽度下检查 9 个页面（含 Agent Host）没有横向溢出，并验证右栏折叠、侧栏图标化与弹窗不超出窗口。运行：`node ui-demo/tests/layout-smoke.mjs`。

## 设计取舍

- 深色作为桌面默认，浅色作为可切换主题。
- 界面不追求「聊天框」的视觉中心，而是把**写入计划与丢失项**放到视觉重心：用户先确认目标、方式和后果，再执行。
- L1 跨 Agent 原生转换始终以「未认证」禁用出现，避免让人误以为所有方向都互通。
