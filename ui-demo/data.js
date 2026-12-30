'use strict';

/* ==========================================================================
   Demo data. All values here are fictional and exist only to make the
   prototype clickable. No real user sessions are included.
   ========================================================================== */

const SOURCES = {
  claude: { name: 'Claude Code', short: 'Cl', filter: 'Claude', color: '#f0b36a', note: 'CLI · VS Code', count: 38, status: 'ok', statusLabel: '已连接' },
  codex: { name: 'Codex', short: 'Cx', filter: 'Codex', color: '#7bd8c7', note: 'CLI · 桌面', count: 31, status: 'ok', statusLabel: '已连接' },
  dsh: { name: 'DeepSeek Harness', short: 'DS', filter: 'DSH', color: '#85cf92', note: '桥接就绪', count: 22, status: 'warn', statusLabel: '桥接就绪' },
  pi: { name: 'Pi', short: 'Pi', filter: 'Pi', color: '#8ea9ff', note: 'CLI', count: 17, status: 'ok', statusLabel: '已连接' },
  hermes: { name: 'Hermes Agent', short: 'H', filter: 'Hermes', color: '#e5c568', note: 'state.db', count: 14, status: 'ok', statusLabel: '已连接' },
  workbuddy: { name: 'WorkBuddy', short: 'W', filter: 'WorkBuddy', color: '#7fb9ff', note: '只读', count: 11, status: 'muted', statusLabel: '只读' },
  zcode: { name: 'ZCode', short: 'Zc', filter: 'ZCode', color: '#d79ce0', note: '只读', count: 5, status: 'muted', statusLabel: '只读' },
  vscode: { name: 'VS Code Copilot', short: 'VS', filter: 'VS Code', color: '#8cd6ff', note: 'chatSessions', count: 4, status: 'ok', statusLabel: '已连接' }
};
const SOURCE_ORDER = ['claude', 'codex', 'dsh', 'pi', 'hermes', 'workbuddy', 'zcode', 'vscode'];

const TARGETS = {
  codex: {
    id: 'codex', name: 'Codex', short: 'Cx', color: '#7bd8c7', ver: 'CLI 0.145.x · 桌面',
    newId: '019b3e7c-7a30-7c21-9f1e-5c2f0b8a1d6f',
    model: '沿用 Codex 当前模型',
    registration: '写入 rollout，并注册 session_index.jsonl / state_5.sqlite',
    backup: 'rollout 索引与 state_5.sqlite 在线备份',
    stateLabel: '未运行（已检查）',
    note: 'Codex 需要 SQLite 索引注册；写入前会校验兼容 schema。',
    bridge: false
  },
  claude: {
    id: 'claude', name: 'Claude Code', short: 'Cl', color: '#f0b36a', ver: 'CLI 2.1.x · VS Code',
    newId: '0c2f8a1e-4b7d-4e95-a3c8-2d6f9a0c91b2',
    model: '沿用 Claude Code 当前模型',
    registration: '写入对应项目目录；重启目标即可发现新会话',
    backup: '目标 JSONL 文件（如已存在）',
    stateLabel: 'VS Code / CLI 均已关闭',
    note: 'Claude 只需写入与 cwd 对应的 JSONL 项目目录，不修改中央索引。',
    bridge: false
  },
  dsh: {
    id: 'dsh', name: 'DeepSeek Harness', short: 'DS', color: '#85cf92', ver: '0.2.2-rc.5 · JSONL',
    newId: 'session-7e4c9a21',
    model: '沿用 DSH 当前模型',
    registration: '通过 DSH 桥接插件（sessionPersistence）分配会话目录',
    backup: 'DSH 会话目录（由桥接插件备份）',
    stateLabel: '桥接就绪 · 会话锁可用',
    note: 'DSH 的写入通过桥接插件完成；Rust 核心不会直接改写压缩帧或事件代际。',
    bridge: true
  },
  hermes: {
    id: 'hermes', name: 'Hermes Agent', short: 'H', color: '#e5c568', ver: 'state.db · WAL',
    newId: '20261225_094200_sr',
    model: '选择 Hermes 中可路由的当前模型',
    registration: '在单个事务中写入 sessions + messages 行',
    backup: 'state.db 在线备份',
    stateLabel: 'Hermes 未运行',
    note: 'Hermes 会话写入一个 SQLite 事务；目标模型必须在 Hermes 中可路由。',
    bridge: false
  }
};
const TARGET_ORDER = ['codex', 'claude', 'dsh', 'hermes'];

/* Handoff notes are fixture summaries for the prototype. The goal and recent
   messages are always derived from the selected session in render.js. */
const HANDOFF_NOTES = {
  s1: {
    constraints: ['不改变同步任务对外接口；先保证重复消息场景正确。', '保留现有监控字段与日志格式。'],
    next: ['复核并发场景下的锁竞争与事务边界。', '评估历史重复订单的补偿方案。', '更新运行手册中的幂等说明。']
  },
  s2: {
    goal: '修复登录回调偶发 401 的问题，优先处理 state cookie。',
    constraints: ['本次只修 state cookie；token 校验时钟偏差单独记录。'],
    next: ['发布修复并观察回调错误率。', '另开任务处理 token 校验时钟偏差。']
  }
};

const SESSIONS = [
  {
    id: 's1',
    slug: 'inventory-sync',
    nativeId: '0c2f8a1e-4b7d-4e95-a3c8-2d6f9a0c91b2',
    title: '重构库存同步任务',
    source: 'claude',
    workspace: 'D:\\work\\inventory',
    updated: '今天 09:42',
    time: '2026-12-25T09:42:00',
    sizeMB: 4.8,
    size: '4.8 MB',
    turns: 42,
    tools: 12,
    branches: 3,
    branch: 'main',
    subagents: 2,
    attachments: 3,
    secrets: 2,
    model: 'Claude Sonnet',
    surfaces: ['Claude Code CLI', 'VS Code · Agent Host'],
    path: '~/.claude/projects/D--work-inventory/0c2f8a1e-4b7d-4e95-a3c8-2d6f9a0c91b2.jsonl',
    messages: [
      {
        role: 'user', time: '09:31',
        text: '帮我把库存同步任务改成幂等的，避免消息重复消费导致重复扣减。先看一下现在的入口和测试。'
      },
      {
        role: 'assistant', time: '09:32',
        thinking: '先定位同步任务入口，确认当前去重逻辑与测试覆盖，再决定改动范围。',
        lead: '我先定位同步入口和现有测试，确认重复消费时的状态变化。',
        tools: [
          {
            name: 'rg', args: '"InventorySync" src tests -n', state: '成功',
            output: 'src/sync/inventory.ts:42:export class InventorySyncTask\nsrc/sync/inventory.ts:118:  async process(message)\ntests/inventory_sync.test.ts:18:describe("InventorySync", () => {'
          },
          {
            name: 'read_file', args: 'tests/inventory_sync.test.ts', state: '成功',
            output: '6 describe blocks · 18 tests\n覆盖：正常消费、重复消息（顺序）、库存不足\n未覆盖：并发重复、重试、事务回滚'
          }
        ],
        tail: '入口在 `src/sync/inventory.ts`。当前按 `orderId` 去重，但去重记录是在扣减之后写入的，所以重复消息仍可能再次扣减。测试只覆盖了顺序消费，没有覆盖并发重复。'
      },
      {
        role: 'user', time: '09:38',
        text: '按这个方案改，先补一个重复消息的测试，再跑相关测试。'
      },
      {
        role: 'assistant', time: '09:41',
        thinking: '用事务内的幂等键做原子去重，先把失败场景写成回归测试。',
        lead: '我先补一个并发重复消息的回归测试，再把去重写入移到扣减之前，并和扣减放进同一事务。',
        tools: [
          {
            name: 'apply_patch', args: 'src/sync/inventory.ts · tests/inventory_sync.test.ts', state: '成功',
            output: 'src/sync/inventory.ts    | 38 ++++++++++++++++++++++++--------------\ntests/inventory_sync.test.ts | 24 ++++++++++++++++++++++++\n2 files changed, 42 insertions(+), 20 deletions(-)'
          },
          {
            name: 'npm test', args: '-- inventory-sync', state: '成功',
            output: 'PASS tests/inventory_sync.test.ts\n  InventorySync\n    ✓ handles duplicate messages in order\n    ✓ handles concurrent duplicate messages\n    ✓ returns the existing result on replay\n\nTests: 12 passed, 12 total'
          }
        ],
        tail: '测试已通过。幂等键现在是 `(tenantId, orderId)`，去重记录与库存扣减在同一事务中；重复消息第二次会直接返回已有结果。'
      }
    ]
  },
  {
    id: 's2',
    slug: 'portal-auth',
    nativeId: '019b0f4a-2b77-7001-8f03-3d6b5c4a9012',
    title: '排查登录回调 401',
    source: 'codex',
    workspace: 'D:\\work\\portal',
    updated: '昨天 21:10',
    time: '2026-12-24T21:10:00',
    sizeMB: 2.1,
    size: '2.1 MB',
    turns: 26,
    tools: 7,
    branches: 1,
    branch: 'main',
    subagents: 0,
    attachments: 0,
    secrets: 0,
    model: 'GPT-5 Codex',
    surfaces: ['Codex CLI'],
    path: '~/.codex/sessions/2026/12/24/rollout-2026-12-24T21-04-00-019b0f4a-2b77-7001-8f03-3d6b5c4a9012.jsonl',
    messages: [
      { role: 'user', time: '21:04', text: '登录回调偶发 401，帮我查一下网关日志和令牌校验，优先看 state cookie。' },
      {
        role: 'assistant', time: '21:06',
        thinking: '先对时间线：回调请求可能没带 state cookie；再检查 token 校验的时钟偏差。',
        lead: '我对比了网关日志和令牌校验记录。',
        tools: [{
          name: 'psql', args: 'select ... from gateway_logs where path = /auth/callback', state: '成功',
          output: '21:04:11 401 state_cookie=missing\n21:04:11 token_check clock_skew_ms=780\n21:04:12 retry 401 state_cookie=missing'
        }],
        tail: '发现两个问题：state cookie 的 `SameSite=Strict` 导致跨站 POST 回调不带 cookie；另外 token 校验有约 1 秒时钟偏差。建议将 cookie 改为 `Lax`，并把校验容差调到 2 秒。'
      },
      { role: 'user', time: '21:08', text: '先修 cookie，再补一个跨站回调的回归测试；时钟偏差单独记一下。' },
      {
        role: 'assistant', time: '21:10',
        thinking: '只改 cookie 策略，不动时钟校验；先把跨站回调写成测试。',
        lead: '我只改 cookie 策略，token 时钟偏差保持原样。',
        tools: [
          {
            name: 'apply_patch', args: 'web/auth/callback.ts', state: '成功',
            output: '- res.cookie("state", value, { sameSite: "strict" })\n+ res.cookie("state", value, { sameSite: "lax" })\n+ test: POST /auth/callback keeps state across sites'
          },
          {
            name: 'npm test', args: '-- auth/callback', state: '成功',
            output: 'PASS tests/auth/callback.test.ts\nTests: 9 passed, 9 total'
          }
        ],
        tail: '已把 state cookie 改为 `SameSite=Lax`，并新增跨站 POST 回调测试。相关测试 9 个通过；时钟偏差已记录在待办里。'
      }
    ]
  },
  {
    id: 's3',
    slug: 'release-script',
    nativeId: '7d19f0c3-6a42-4db8-9c2f-1f8b0ea2c311',
    title: '迁移发布脚本到 Windows',
    source: 'pi',
    workspace: 'D:\\work\\ops',
    updated: '12月23日 16:05',
    time: '2026-12-23T16:05:00',
    sizeMB: 3.4,
    size: '3.4 MB',
    turns: 18,
    tools: 9,
    branches: 2,
    branch: 'main',
    subagents: 0,
    attachments: 1,
    secrets: 0,
    model: 'Pi · 多模型',
    surfaces: ['Pi CLI'],
    path: '~/.pi/agent/sessions/D--work-ops/2026-12-23_16-02-11_7d19f0c3.jsonl',
    messages: [
      { role: 'user', time: '16:02', text: '把 release.sh 迁移成 PowerShell，参数和退出码保持兼容。' },
      {
        role: 'assistant', time: '16:03',
        thinking: '先看脚本使用了哪些 bash 特性和外部命令。',
        lead: '我先读原脚本，确认参数、退出码和依赖。',
        tools: [{
          name: 'read_file', args: 'scripts/release.sh', state: '成功',
          output: 'args: --version --dry-run --skip-tests\nuses: set -euo pipefail, rsync, tar, sha256sum'
        }],
        tail: '脚本依赖 `set -euo pipefail`、`rsync` 和 `sha256sum`。迁移时保持参数不变，产物校验改为 `Get-FileHash`。'
      },
      { role: 'user', time: '16:04', text: '先兼容 PowerShell 5.1，别引入新依赖。' },
      {
        role: 'assistant', time: '16:05',
        thinking: '确认 PowerShell 5.1 的可用语法，避免引入模块。',
        lead: '已改为 PowerShell 5.1 可用的写法，不引入额外模块。',
        tools: [
          {
            name: 'apply_patch', args: 'scripts/release.ps1', state: '成功',
            output: '+ param([switch]$Version, [switch]$DryRun, [switch]$SkipTests)\n+ Get-FileHash -Algorithm SHA256'
          },
          { name: 'pwsh', args: '-File scripts/release.ps1 -DryRun', state: '成功', output: 'Dry run complete: 3 artifacts\nExitCode: 0' }
        ],
        tail: '已完成 `scripts/release.ps1`，参数与退出码与原脚本一致，产物校验使用 `Get-FileHash`。'
      }
    ]
  },
  {
    id: 's4',
    slug: 'dsh-import',
    nativeId: 'session-32fd9c17',
    title: '整理 DSH 插件导入报错',
    source: 'dsh',
    workspace: 'D:\\work\\dsh-plugins',
    updated: '12月23日 11:32',
    time: '2026-12-23T11:32:00',
    sizeMB: 1.1,
    size: '1.1 MB',
    turns: 12,
    tools: 4,
    branches: 1,
    branch: 'main',
    subagents: 1,
    attachments: 0,
    secrets: 0,
    model: 'DeepSeek',
    surfaces: ['DeepSeek Harness'],
    path: '~/.dsh/sessions/--D-work-dsh-plugins--/session-32fd9c17/session.v4.jsonl.zstd',
    messages: [
      { role: 'user', time: '11:28', text: 'DSH 插件导入 ZCode 会话时报 schema mismatch，帮我整理一下定位结果。' },
      {
        role: 'assistant', time: '11:32',
        thinking: '先确认 ZCode 的 schema 版本与插件承诺的支持范围。',
        lead: '我检查了导入日志和 ZCode 的本地数据库结构。',
        tools: [{
          name: 'sqlite_schema', args: '~/.zcode/cli/db/db.sqlite', state: '成功',
          output: 'message.part columns: changed\npart.data keys: part_type, part_status\nobserved zcode version: 0.17.x'
        }],
        tail: '确认是 ZCode 0.17 的 `message.part` 结构与插件绑定的 0.16.x schema 不一致。当前适配器只识别旧字段。建议先做 schema 指纹校验，明确拒绝未知版本。'
      }
    ]
  },
  {
    id: 's5',
    slug: 'order-idempotency',
    nativeId: '20261222_182000_ow',
    title: '为订单服务补充幂等测试',
    source: 'hermes',
    workspace: 'D:\\work\\order-api',
    updated: '12月22日 18:20',
    time: '2026-12-22T18:20:00',
    sizeMB: 6.2,
    size: '6.2 MB',
    turns: 31,
    tools: 14,
    branches: 1,
    branch: 'main',
    subagents: 0,
    attachments: 0,
    secrets: 0,
    model: 'Hermes 当前模型',
    surfaces: ['Hermes CLI'],
    path: '~/.hermes/state.db',
    messages: [
      { role: 'user', time: '18:12', text: '给订单扣减接口补一组并发幂等测试。' },
      {
        role: 'assistant', time: '18:16',
        thinking: '先找订单扣减和库存表的事务边界。',
        lead: '我定位到扣减入口在 `OrderService.decrement`，并发场景目前没有测试。',
        tools: [
          { name: 'rg', args: '"decrementOrder" src tests -n', state: '成功', output: 'services/order_service.py:88:def decrement_order(...)\ntests/order/test_idempotency.py:1:...' },
          { name: 'pytest', args: 'tests/order/test_idempotency.py -q', state: '成功', output: '7 passed in 1.84s' }
        ],
        tail: '并发用例里发现两个问题：重复请求的幂等键只在应用层检查；库存重试窗口里还有一次可重复扣减。建议先修第一个。'
      },
      { role: 'user', time: '18:18', text: '先做最小修复，第二个单独记 issue。' },
      {
        role: 'assistant', time: '18:20',
        thinking: '先修复订单表的幂等键；库存重试窗口单独记录。',
        lead: '最小修复已完成：幂等键改为 `(orderId, requestId)` 并落到订单表唯一索引。',
        tools: [
          { name: 'apply_patch', args: 'services/order_service.py · migrations/2026_12_22_idempotency.sql', state: '成功', output: '2 files changed, 31 insertions(+), 6 deletions(-)' },
          { name: 'pytest', args: 'tests/order/test_idempotency.py -q', state: '成功', output: '7 passed in 1.79s' }
        ],
        tail: '订单扣减的并发幂等测试已通过；库存服务重试窗口的竞态暂未改动，已单独标记。'
      }
    ]
  },
  {
    id: 's6',
    slug: 'workbuddy-export',
    nativeId: 'wb-8b1a9c42',
    title: 'WorkBuddy 历史导出验证',
    source: 'workbuddy',
    workspace: 'D:\\work\\wb-export',
    updated: '12月22日 10:12',
    time: '2026-12-22T10:12:00',
    sizeMB: 0.8,
    size: '0.8 MB',
    turns: 9,
    tools: 2,
    branches: 1,
    branch: 'main',
    subagents: 0,
    attachments: 2,
    secrets: 0,
    model: 'WorkBuddy 默认模型',
    surfaces: ['WorkBuddy'],
    path: '~/.workbuddy/projects/D-work-wb-export/wb-8b1a9c42.jsonl',
    messages: [
      { role: 'user', time: '10:08', text: '验证一下 WorkBuddy 的本地历史能不能完整导出到另一个账号。' },
      {
        role: 'assistant', time: '10:12',
        thinking: '先区分本地正文和云端元数据，再确认账号字段。',
        lead: '我检查了本地数据目录和数据库。',
        tools: [{
          name: 'sql', args: 'select transport, count(*) from sessions group by transport', state: '成功',
          output: 'local | 5\ncloud | 2'
        }],
        tail: '`projects` 下有 5 个本地会话正文；`workbuddy.db` 的 `sessions` 表里还有 2 个云端会话，本机没有正文。测试导出包保留了本地 5 个会话，`user_id` 需要在目标账号重写，否则会出现归属错误。'
      }
    ]
  },
  {
    id: 's7',
    slug: 'release-notes',
    nativeId: 'chat-4f1e9a02',
    title: '生成发布说明草稿',
    source: 'vscode',
    workspace: 'D:\\work\\portal',
    updated: '12月21日 17:50',
    time: '2026-12-21T17:50:00',
    sizeMB: 0.5,
    size: '0.5 MB',
    turns: 7,
    tools: 3,
    branches: 1,
    branch: 'main',
    subagents: 0,
    attachments: 0,
    secrets: 0,
    model: 'Copilot 默认模型',
    surfaces: ['VS Code · Copilot'],
    path: '%APPDATA%\\Code\\User\\workspaceStorage\\...\\chatSessions\\chat-4f1e9a02.json',
    messages: [
      { role: 'user', time: '17:46', text: '根据这周的提交生成发布说明草稿，分成功能、修复、升级提醒。' },
      {
        role: 'assistant', time: '17:50',
        thinking: '先按类型汇总提交，再单独检查是否有 schema 或配置升级。',
        lead: '我按 conventional commits 汇总了这周的 14 条变更。',
        tools: [{ name: 'git log', args: '--since="7 days ago" --oneline', state: '成功', output: '6 feat · 7 fix · 1 chore(db)' }],
        tail: '草稿已生成到 `.release-notes/2026-12-21.md`：功能 6 条、修复 7 条、升级提醒 1 条（数据库 schema 变更）。其中 schema 变更需要在发布说明中明确提醒。'
      }
    ]
  }
];

/* Export package library. The first one is also the "sample" file in the
   Import screen. */
const PACKAGES = [
  {
    id: 'p1', name: 'claude-inventory-sync-2026-12-20.relaypack', source: 'claude',
    title: '重构库存同步任务', slug: 'inventory-sync', nativeId: '0c2f8a1e-4b7d-4e95-a3c8-2d6f9a0c91b2',
    workspace: 'D:\\work\\inventory', turns: 42, sizeMB: 4.8, size: '4.8 MB',
    sessions: 1, mode: '本机备份', date: '12月20日 18:22', encrypted: false, native: true,
    attachments: 3, hash: '9f3c…a1d2'
  },
  {
    id: 'p2', name: 'codex-portal-auth-2026-12-22.relaypack.age', source: 'codex',
    title: '排查登录回调 401', slug: 'portal-auth', nativeId: '019b0f4a-2b77-7001-8f03-3d6b5c4a9012',
    workspace: 'D:\\work\\portal', turns: 26, sizeMB: 2.1, size: '2.1 MB',
    sessions: 1, mode: '加密携带', date: '12月22日 09:10', encrypted: true, native: true,
    attachments: 0, hash: 'e0b7…44c9'
  },
  {
    id: 'p3', name: 'dsh-import-2026-12-18.relaypack', source: 'dsh',
    title: '整理 DSH 插件导入报错', slug: 'dsh-import', nativeId: 'session-32fd9c17',
    workspace: 'D:\\work\\dsh-plugins', turns: 12, sizeMB: 1.1, size: '1.1 MB',
    sessions: 1, mode: '本机备份', date: '12月18日 16:40', encrypted: false, native: true,
    attachments: 0, hash: '5a1d…7f03'
  }
];

const TASKS = [
  { id: 't1', icon: 'clock', tone: 'warn', title: '导入会话 · Codex', sub: '重构库存同步任务 · 等待确认', status: 'waiting', label: '等待确认', time: '刚刚', action: '继续', actionView: 'import-plan' },
  { id: 't2', icon: 'download', tone: 'ok', title: '导出会话 · 本机备份', sub: 'claude-inventory-sync-2026-12-20.relaypack', status: 'done', label: '已完成', time: '18 分钟前', action: '查看', actionView: 'packages' },
  { id: 't3', icon: 'activity', tone: 'warn', title: '来源格式检查 · DSH', sub: 'v0–v4 代际可读 · 桥接 0.2.0', status: 'warn', label: '需注意', time: '1 小时前', action: '诊断', actionView: 'diagnostics' },
  { id: 't4', icon: 'alert', tone: 'danger', title: '导入会话 · Hermes', sub: '已回滚：目标模型 provider 不匹配', status: 'error', label: '失败', time: '昨天', action: '查看', actionView: 'diagnostics' }
];
