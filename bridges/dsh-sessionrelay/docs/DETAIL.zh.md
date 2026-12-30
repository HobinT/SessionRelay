# SessionRelay DSH 桥接

这个 Host 插件让 SessionRelay 把 DSH 项目包导入当前 DSH。SessionRelay 会在
`DSH_HOME/sessionrelay-bridge/inbox` 下写入任务文件；桥接会通过 DSH 原生的会话持久化、
工作区注册表、投影缓存和附件服务校验并恢复会话，不会自行编辑或拼装 zstd/JSONL 会话日志。

## 使用条件

- DSH 0.2.2-rc.5 或兼容版本，且已组合 Session、JSONL 持久化、工作区、投影缓存和本地附件服务。
- SessionRelay 需生成解包后的项目包与任务文件。项目包必须是
  `sessionrelay.archive/1`，`project.agent` 为 `deepseek-harness`。

## 任务目录

- 收件箱：`DSH_HOME/sessionrelay-bridge/inbox`
- 结果：`DSH_HOME/sessionrelay-bridge/outbox`
- 心跳：`DSH_HOME/sessionrelay-bridge/heartbeat.json`

任务文件名为 `<id>.job.json`，包含 `version`、`id`、`mode`（`plan` 或 `apply`）、
`packDir`、`targetProject`，可选 `workspaceTitle`。`apply` 任务还必须设置
`apply: true`。桥接写入 `<id>.result.json` 并在结果持久化后移除任务文件。

## 限制

- 只导入当前 DSH v4 会话格式。
- seeded/forked 会话和任意文件附件会被拒绝，不会做局部改写。
- 导入仅做新增：已有 session id 会报告冲突，不会覆盖。DSH API 不提供跨会话事务，
  部分写入无法自动回滚。
- 图片附件通过目标附件服务恢复，并要求附件 id 保持不变。
- 桥接必须安装在持有目标会话的 DSH profile 中；装到另一个 profile 不会移动会话。
