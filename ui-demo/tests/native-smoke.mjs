import { spawn } from 'node:child_process';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

/* This test uses a mocked Tauri IPC boundary. It verifies the live-mode
   frontend mapping, lazy session loading, export modal, and placeholder pages
   without reading any real agent store. */

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, '..', '..');
const entry = path.join(root, 'ui-demo', 'index.html');
const edge = process.env.EDGE_PATH || 'C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe';
const port = 9800 + Math.floor(Math.random() * 500);
const profile = path.join(os.tmpdir(), `relay-native-cdp-${Date.now()}`);
const url = pathToFileURL(entry).href;

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const failures = [];
const browserErrors = [];

function check(condition, label) {
  if (condition) console.log(`PASS  ${label}`);
  else {
    console.log(`FAIL  ${label}`);
    failures.push(label);
  }
}

const claudeSummary = {
  id: 'claude-fixture-0001',
  agent: 'claude-code',
  title: '夹具：库存同步幂等改造',
  cwd: 'C:\\work\\demo',
  path: 'C:\\Users\\hongb\\AgentSessionBuild\\fixtures\\claude\\projects\\C--work-demo\\claude-fixture-0001.jsonl',
  updated_at: '2026-12-20T09:02:00Z',
  size_bytes: 123456,
  turns: 1,
  tools: 1,
  model: 'claude-sonnet',
  subagents: 0,
  attachments: 0,
  surfaces: ['Claude Code']
};
const piSummary = {
  id: 'pi-fixture-0001',
  agent: 'pi',
  title: '夹具：迁移发布脚本',
  cwd: 'C:\\work\\pi-demo',
  path: 'C:\\Users\\hongb\\AgentSessionBuild\\fixtures\\pi\\demo\\pi-fixture-0001.jsonl',
  updated_at: '2026-12-20T10:00:03Z',
  size_bytes: 23456,
  turns: 1,
  tools: 1,
  model: 'gpt-5',
  subagents: 0,
  attachments: 0,
  surfaces: ['Pi']
};

const claudeCanonical = {
  protocol: 'sessionrelay.ir/1',
  generated_at: '2026-12-20T09:02:00Z',
  source: { agent: 'claude-code', surfaces: ['Claude Code'], store_kind: 'jsonl_tree', format_version: null, app_version: '2.1.0' },
  session: { native_id: 'claude-fixture-0001', title: claudeSummary.title, created_at: null, updated_at: null, workspaces: ['C:\\work\\demo'], model: 'claude-sonnet', native_path: null },
  threads: [{
    id: 'main', kind: 'main', parent_thread_id: null, active_leaf: 'u3', nodes: [
      {
        id: 'u1', parent_id: null, role: 'user', timestamp: '2026-12-20T09:00:00Z', model: null,
        blocks: [{ type: 'text', text: '把库存同步改幂等，并补一个并发重复消息测试。' }]
      },
      {
        id: 'u2', parent_id: 'u1', role: 'assistant', timestamp: '2026-12-20T09:01:00Z', model: 'claude-sonnet',
        blocks: [
          { type: 'reasoning', summary: '先定位同步入口与测试覆盖。', signature_present: true },
          { type: 'text', text: '我先检查同步入口并补测试。' },
          { type: 'tool_call', call_id: 'tool-1', name: 'Bash', input: { command: 'rg InventorySync src tests' } }
        ]
      },
      {
        id: 'u3', parent_id: 'u2', role: 'tool', timestamp: '2026-12-20T09:02:00Z', model: null,
        blocks: [
          { type: 'tool_result', call_id: 'tool-1', content: 'src/sync/inventory.ts\ntests/inventory_sync.test.ts', is_error: false }
        ]
      }
    ]
  }],
  attachments: [],
  diagnostics: []
};

const piCanonical = {
  protocol: 'sessionrelay.ir/1',
  generated_at: '2026-12-20T10:00:03Z',
  source: { agent: 'pi', surfaces: ['Pi'], store_kind: 'jsonl_tree', format_version: '3', app_version: null },
  session: { native_id: 'pi-fixture-0001', title: piSummary.title, created_at: null, updated_at: null, workspaces: ['C:\\work\\pi-demo'], model: 'gpt-5', native_path: null },
  threads: [{
    id: 'main', kind: 'main', parent_thread_id: null, active_leaf: 'p3', nodes: [
      {
        id: 'p1', parent_id: null, role: 'user', timestamp: '2026-12-20T10:00:01Z', model: null,
        blocks: [{ type: 'text', text: '迁移发布脚本并检查回滚步骤。' }]
      },
      {
        id: 'p2', parent_id: 'p1', role: 'assistant', timestamp: '2026-12-20T10:00:02Z', model: 'gpt-5',
        blocks: [
          { type: 'text', text: '已读取脚本，下一步补充 dry-run 检查。' },
          { type: 'tool_call', call_id: 'tc1', name: 'read', input: { path: 'scripts/release.ps1' } }
        ]
      },
      {
        id: 'p3', parent_id: 'p2', role: 'tool', timestamp: '2026-12-20T10:00:03Z', model: null,
        blocks: [{ type: 'tool_result', call_id: 'tc1', content: 'param([switch]$DryRun)', is_error: false }]
      }
    ]
  }],
  attachments: [],
  diagnostics: []
};

const dshSummary = {
  id: 'session-dsh-fixture-0001',
  agent: 'deepseek-harness',
  title: '夹具：DSH 发布脚本',
  cwd: 'C:\\work\\dsh-demo',
  path: 'C:\\Users\\hongb\\.dsh\\sessions\\--C--work-dsh-demo--\\session-dsh-fixture-0001\\session.v4.jsonl.zstd',
  updated_at: '2026-12-20T11:00:03Z',
  size_bytes: 34567,
  turns: 1,
  tools: 1,
  model: 'deepseek-v4',
  subagents: 0,
  attachments: 0,
  surfaces: ['DeepSeek Harness']
};

const dshCanonical = {
  protocol: 'sessionrelay.ir/1',
  generated_at: '2026-12-20T11:00:03Z',
  source: { agent: 'deepseek-harness', surfaces: ['DeepSeek Harness'], store_kind: 'jsonl_tree', format_version: '4', app_version: null },
  session: { native_id: 'session-dsh-fixture-0001', title: dshSummary.title, created_at: null, updated_at: null, workspaces: ['C:\\work\\dsh-demo'], model: 'deepseek-v4', native_path: null },
  threads: [{
    id: 'main', kind: 'main', parent_thread_id: null, active_leaf: 'd3', nodes: [
      {
        id: 'd1', parent_id: null, role: 'user', timestamp: '2026-12-20T11:00:00Z', model: null,
        blocks: [{ type: 'text', text: '检查 DSH 发布脚本的回滚步骤。' }]
      },
      {
        id: 'd2', parent_id: 'd1', role: 'assistant', timestamp: '2026-12-20T11:00:01Z', model: 'deepseek-v4',
        blocks: [
          { type: 'reasoning', summary: '先读取脚本。', signature_present: false },
          { type: 'tool_call', call_id: 'dsh-tool-1', name: 'read', input: { path: 'scripts/release.ps1' } }
        ]
      },
      {
        id: 'd3', parent_id: 'd2', role: 'tool', timestamp: '2026-12-20T11:00:02Z', model: null,
        blocks: [{ type: 'tool_result', call_id: 'dsh-tool-1', content: 'param([switch]$DryRun)', is_error: false }]
      }
    ]
  }],
  attachments: [],
  diagnostics: []
};

const mock = {
  scan: {
    scan: {
      sessions: [claudeSummary, piSummary, dshSummary],
      profiles: [
        { agent: 'claude-code', root: 'C:\\Users\\hongb\\AgentSessionBuild\\fixtures\\claude', store_kind: 'jsonl_tree', label: 'Claude Code', readable: true, writable: false },
        { agent: 'pi', root: 'C:\\Users\\hongb\\AgentSessionBuild\\fixtures\\pi', store_kind: 'jsonl_tree', label: 'Pi', readable: true, writable: false },
        { agent: 'deepseek-harness', root: 'C:\\Users\\hongb\\AgentSessionBuild\\fixtures\\dsh', store_kind: 'jsonl_tree', label: 'DeepSeek Harness', readable: true, writable: false }
      ],
      diagnostics: []
    },
    supportedAgents: ['claude-code', 'pi', 'deepseek-harness']
  },
  sessions: {
    'claude-code:claude-fixture-0001': { summary: claudeSummary, canonical: claudeCanonical },
    'pi:pi-fixture-0001': { summary: piSummary, canonical: piCanonical },
    'deepseek-harness:session-dsh-fixture-0001': { summary: dshSummary, canonical: dshCanonical }
  },
  exportResult: {
    archivePath: 'C:\\Users\\hongb\\AgentSessionBuild\\fixtures\\out\\native-smoke-backup-2026-12-25.relaypack',
    fileName: 'native-smoke-backup-2026-12-25.relaypack',
    sizeBytes: 45678,
    title: claudeSummary.title,
    sessionId: claudeSummary.id,
    agent: claudeSummary.agent
  },
  agentHost: {
    projects: {
      projects: [{
        project_path: 'C:\\work\\inventory-sync',
        project_uri: 'file:///C:/work/inventory-sync',
        title: '夹具：库存同步（Agent Host）',
        session_count: 1,
        internal_session_count: 1,
        external_session_count: 0,
        visible_chat_count: 2,
        all_chat_count: 2
      }],
      schemaVersion: 22,
      codeRoot: 'C:\\Users\\hongb\\AppData\\Roaming\\Code',
      codeUserDir: 'C:\\Users\\hongb\\AppData\\Roaming\\Code\\User',
      agentSessionDataDir: 'C:\\Users\\hongb\\AppData\\Roaming\\Code\\agentSessionData',
      claudeHome: 'C:\\Users\\hongb\\.claude',
      dbPath: 'C:\\Users\\hongb\\AppData\\Roaming\\Code\\User\\globalStorage\\agent-host.db',
      stateDbPath: 'C:\\Users\\hongb\\AppData\\Roaming\\Code\\User\\globalStorage\\state.vscdb',
      runningProcesses: [],
      error: null
    },
    tree: {
      project: {
        project_path: 'C:\\work\\inventory-sync',
        project_uri: 'file:///C:/work/inventory-sync',
        title: '夹具：库存同步（Agent Host）',
        session_count: 1,
        internal_session_count: 1,
        external_session_count: 0,
        visible_chat_count: 2,
        all_chat_count: 2
      },
      sessions: [{
        uri: 'ahp-session:/fixture-inventory',
        provider: 'claude',
        title: '夹具：库存同步幂等改造',
        title_source: 'user',
        registration_source: 'explicit',
        external: false,
        start_time: '2026-12-20T09:00:00Z',
        modified_time: '2026-12-20T09:20:00Z',
        visible_chat_count: 2,
        all_chat_count: 2,
        chats: [
          {
            uri: 'ahp-chat://default/fixture-inventory',
            title: '默认对话',
            kind: 'default',
            is_default: true,
            visible: true,
            archived: false,
            provider_session_id: 'claude-sdk-main',
            parent_chat: null,
            working_directories: ['file:///C:/work/inventory-sync']
          },
          {
            uri: 'ahp-chat:/fixture-inventory-peer',
            title: '并发幂等性检查',
            kind: 'peer',
            is_default: false,
            visible: true,
            archived: false,
            provider_session_id: 'claude-sdk-peer',
            parent_chat: 'ahp-chat://default/fixture-inventory',
            working_directories: ['file:///C:/work/inventory-sync']
          }
        ]
      }]
    },
    exportResult: {
      archivePath: 'C:\\Users\\hongb\\Documents\\SessionRelay\\exports\\agent-host-fixture-2026.relaypack',
      fileName: 'agent-host-fixture-2026.relaypack',
      sizeBytes: 128345,
      title: '夹具：库存同步（Agent Host）',
      sessionCount: 1,
      visibleChatCount: 2,
      allChatCount: 2,
      fileCount: 5,
      totalFileBytes: 120000,
      warnings: [],
      includeExternal: false
    },
    importPlan: {
      pack: 'C:\\fixtures\\out\\agent-host-fixture.relaypack',
      format: 'sessionrelay.agent-host/1',
      applied: false,
      ready: true,
      source_project_path: 'C:\\source\\inventory-sync',
      target_project_path: 'D:\\target\\inventory',
      target_agent_host_db: 'C:\\Users\\hongb\\AppData\\Roaming\\Code\\User\\globalStorage\\agent-host.db',
      target_state_db: 'C:\\Users\\hongb\\AppData\\Roaming\\Code\\User\\globalStorage\\state.vscdb',
      backup_dir: null,
      sessions: 1,
      visible_chats: 2,
      all_chats: 2,
      central_rows: { sessions_v2: 1, chats_v2: 2 },
      session_data_dirs: 1,
      session_data_files: 0,
      session_data_dbs: 1,
      transcript_files: 2,
      cache_entries: 1,
      target_session_data_dirs: ['fixture-session'],
      target_claude_project_dirs: [],
      conflicts: [],
      warnings: [],
      verification: null
    },
    importApply: {
      pack: 'C:\\fixtures\\out\\agent-host-fixture.relaypack',
      format: 'sessionrelay.agent-host/1',
      applied: true,
      ready: true,
      source_project_path: 'C:\\source\\inventory-sync',
      target_project_path: 'D:\\target\\inventory',
      target_agent_host_db: 'C:\\Users\\hongb\\AppData\\Roaming\\Code\\User\\globalStorage\\agent-host.db',
      target_state_db: 'C:\\Users\\hongb\\AppData\\Roaming\\Code\\User\\globalStorage\\state.vscdb',
      backup_dir: 'C:\\Users\\hongb\\AppData\\Roaming\\Code\\SessionRelay\\backups\\agent-host-import-20261225-130000',
      sessions: 1,
      visible_chats: 2,
      all_chats: 2,
      central_rows: { sessions_v2: 1, chats_v2: 2 },
      session_data_dirs: 1,
      session_data_files: 0,
      session_data_dbs: 1,
      transcript_files: 2,
      cache_entries: 1,
      target_session_data_dirs: ['fixture-session'],
      target_claude_project_dirs: [],
      conflicts: [],
      warnings: [],
      verification: {
        sessions_found: 1,
        chats_found: 2,
        cache_entries_found: 1,
        session_data_files_checked: 0,
        session_db_files_checked: 1,
        transcript_files_checked: 2,
        issues: []
      }
    }
  },
  importPackInfoAgentHost: {
    path: 'C:\\fixtures\\out\\agent-host-fixture.relaypack',
    kind: 'agent-host',
    format: 'sessionrelay.agent-host/1',
    title: '夹具：库存同步（Agent Host）',
    sessions: 1,
    agent: null,
    source_project_path: 'C:\\source\\inventory-sync',
    source_project_exists: false,
    visible_chats: 2,
    all_chats: 2,
    claude_transcripts: 2,
    warnings: []
  },
  importPackInfoClaude: {
    path: 'C:\\fixtures\\out\\claude-fixture.relaypack',
    kind: 'claude',
    format: 'sessionrelay/1',
    title: claudeSummary.title,
    sessions: 1,
    agent: 'claude-code',
    source_project_path: null,
    source_project_exists: false,
    visible_chats: 0,
    all_chats: 0,
    claude_transcripts: 1,
    warnings: []
  },
  claudeImportPlan: {
    archive: 'C:\\fixtures\\out\\claude-fixture.relaypack',
    archive_session_index: 0,
    target_agent: 'claude-code',
    target_root: 'C:\\Users\\hongb\\.claude',
    source_session_id: 'claude-fixture-0001',
    title: claudeSummary.title,
    method: 'L0-native-restore',
    cwd: 'C:\\work\\demo',
    operations: [{
      archive_path: 'native/0/claude-fixture-0001.jsonl',
      target_path: 'C:\\Users\\hongb\\.claude\\projects\\C--work-demo\\claude-fixture-0001.jsonl',
      role: 'main_transcript',
      backup_path: null
    }],
    conflicts: [],
    force: false,
    can_apply: true,
    warnings: ['Close Claude Code (CLI and VS Code extension) before applying the plan.']
  },
  claudeImportReceipt: {
    target_agent: 'claude-code',
    target_root: 'C:\\Users\\hongb\\.claude',
    session_id: 'claude-fixture-0001',
    target_path: 'C:\\Users\\hongb\\.claude\\projects\\C--work-demo\\claude-fixture-0001.jsonl',
    files_written: 1,
    backups: [],
    verified: true
  },
  importPackInfoPi: {
    path: 'C:\\fixtures\\out\\pi-fixture.relaypack',
    kind: 'pi',
    format: 'sessionrelay/1',
    title: '夹具：Pi 迁移发布脚本',
    sessions: 1,
    agent: 'pi',
    source_project_path: null,
    source_project_exists: false,
    visible_chats: 0,
    all_chats: 0,
    claude_transcripts: 1,
    warnings: []
  },
  piImportPlan: {
    archive: 'C:\\fixtures\\out\\pi-fixture.relaypack',
    archive_session_index: 0,
    target_agent: 'pi',
    target_root: 'C:\\Users\\hongb\\.pi\\agent\\sessions',
    source_session_id: 'pi-fixture-0001',
    title: '夹具：Pi 迁移发布脚本',
    method: 'L0-native-restore',
    cwd: 'C:\\work\\pi-demo',
    operations: [{
      archive_path: 'native/0/demo-project/2026-12-20T10-00-00-000Z_pi-fixture-0001.jsonl',
      target_path: 'C:\\Users\\hongb\\.pi\\agent\\sessions\\demo-project\\2026-12-20T10-00-00-000Z_pi-fixture-0001.jsonl',
      role: 'main_transcript',
      backup_path: null
    }],
    conflicts: [],
    force: false,
    can_apply: true,
    warnings: ['Close Pi before applying the plan.']
  },
  piImportReceipt: {
    target_agent: 'pi',
    target_root: 'C:\\Users\\hongb\\.pi\\agent\\sessions',
    session_id: 'pi-fixture-0001',
    target_path: 'C:\\Users\\hongb\\.pi\\agent\\sessions\\demo-project\\2026-12-20T10-00-00-000Z_pi-fixture-0001.jsonl',
    files_written: 1,
    backups: [],
    verified: true
  },
  pickPaths: [
    'C:\\fixtures\\out\\agent-host-fixture.relaypack',
    'C:\\fixtures\\out\\claude-fixture.relaypack',
    'C:\\fixtures\\out\\pi-fixture.relaypack'
  ]
};

const mockScript = `(() => {
  const data = ${JSON.stringify(mock)};
  window.__calls = [];
  window.__TAURI__ = {
    core: {
      invoke: async (command, args) => {
        window.__calls.push({ command, args });
        if (command === 'native_scan') return data.scan;
        if (command === 'native_session') {
          const value = data.sessions[args.agent + ':' + args.id];
          if (!value) throw new Error('mock session not found');
          return value;
        }
        if (command === 'native_export') {
          await new Promise((resolve) => setTimeout(resolve, 80));
          return data.exportResult;
        }
        if (command === 'native_pick_import_pack') {
          return data.pickPaths.length ? data.pickPaths.shift() : null;
        }
        if (command === 'native_pick_folder') {
          return 'D:\\\\target\\\\inventory';
        }
        if (command === 'native_import_pack_info') {
          if (String(args.packPath).endsWith('claude-fixture.relaypack')) return data.importPackInfoClaude;
          if (String(args.packPath).endsWith('pi-fixture.relaypack')) return data.importPackInfoPi;
          return data.importPackInfoAgentHost;
        }
        if (command === 'native_claude_import_plan') {
          await new Promise((resolve) => setTimeout(resolve, 30));
          return data.claudeImportPlan;
        }
        if (command === 'native_claude_import_apply') {
          await new Promise((resolve) => setTimeout(resolve, 30));
          return data.claudeImportReceipt;
        }
        if (command === 'native_pi_import_plan') {
          await new Promise((resolve) => setTimeout(resolve, 30));
          return data.piImportPlan;
        }
        if (command === 'native_pi_import_apply') {
          await new Promise((resolve) => setTimeout(resolve, 30));
          return data.piImportReceipt;
        }
        if (command === 'native_agent_host_projects') return data.agentHost.projects;
        if (command === 'native_agent_host_tree') return data.agentHost.tree;
        if (command === 'native_agent_host_export') {
          await new Promise((resolve) => setTimeout(resolve, 80));
          return data.agentHost.exportResult;
        }
        if (command === 'native_agent_host_import_plan') {
          await new Promise((resolve) => setTimeout(resolve, 80));
          return data.agentHost.importPlan;
        }
        if (command === 'native_agent_host_import_apply') {
          await new Promise((resolve) => setTimeout(resolve, 80));
          return data.agentHost.importApply;
        }
        if (command === 'window_minimize' || command === 'window_toggle_maximize' || command === 'window_close' || command === 'window_drag') {
          return null;
        }
        throw new Error('mock command not found: ' + command);
      }
    }
  };
})();`;

async function waitForTarget() {
  for (let i = 0; i < 80; i += 1) {
    try {
      const response = await fetch(`http://127.0.0.1:${port}/json/list`);
      const targets = await response.json();
      const page = targets.find((item) => item.type === 'page');
      if (page) return page;
    } catch (error) { /* browser still starting */ }
    await sleep(250);
  }
  throw new Error('CDP target was not available');
}

let browser;
try {
  browser = spawn(edge, [
    '--headless', '--disable-gpu', '--no-first-run', '--no-default-browser-check',
    '--disable-extensions', '--no-sandbox', '--allow-file-access-from-files',
    '--remote-debugging-port=' + port, '--remote-allow-origins=*',
    '--user-data-dir=' + profile, '--window-size=1440,1000', 'about:blank'
  ], { stdio: 'ignore' });

  const page = await waitForTarget();
  const socket = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => {
    socket.addEventListener('open', resolve, { once: true });
    socket.addEventListener('error', reject, { once: true });
  });

  let nextId = 0;
  const pending = new Map();
  socket.addEventListener('message', (event) => {
    const message = JSON.parse(String(event.data));
    if (message.id && pending.has(message.id)) {
      const { resolve, reject } = pending.get(message.id);
      pending.delete(message.id);
      if (message.error) reject(new Error(message.error.message));
      else resolve(message.result || {});
      return;
    }
    if (message.method === 'Runtime.exceptionThrown') {
      browserErrors.push('exception: ' + (message.params.exceptionDetails?.text || 'unknown'));
    }
    if (message.method === 'Log.entryAdded' && message.params.entry?.level === 'error') {
      browserErrors.push('console: ' + message.params.entry.text);
    }
  });

  function send(method, params) {
    return new Promise((resolve, reject) => {
      nextId += 1;
      pending.set(nextId, { resolve, reject });
      socket.send(JSON.stringify({ id: nextId, method, params: params || {} }));
    });
  }

  async function evaluate(expression) {
    const result = await send('Runtime.evaluate', {
      expression,
      awaitPromise: true,
      returnByValue: true
    });
    if (result.exceptionDetails) throw new Error(result.exceptionDetails.text || 'evaluation failed');
    return result.result?.value;
  }

  async function click(selector) {
    return evaluate(`(() => {
      const el = document.querySelector(${JSON.stringify(selector)});
      if (!el) return 'not-found';
      if (el.disabled) return 'disabled';
      el.click();
      return 'clicked';
    })()`);
  }

  async function waitFor(expression, label, timeout = 5000) {
    const start = Date.now();
    while (Date.now() - start < timeout) {
      try {
        if (await evaluate(expression)) return true;
      } catch (error) { /* navigation in progress */ }
      await sleep(100);
    }
    throw new Error('Timed out: ' + label);
  }

  async function setInput(selector, value) {
    return evaluate(`(() => {
      const el = document.querySelector(${JSON.stringify(selector)});
      if (!el) return 'not-found';
      el.focus();
      el.value = ${JSON.stringify(value)};
      el.dispatchEvent(new Event('input', { bubbles: true }));
      return 'set';
    })()`);
  }

  await send('Runtime.enable');
  await send('Page.enable');
  await send('Log.enable');
  await send('Page.addScriptToEvaluateOnNewDocument', { source: mockScript });
  await send('Page.navigate', { url });
  await waitFor("document.querySelector('.app-body') !== null", 'app boot');
  await waitFor("document.querySelector('.brand-text em')?.textContent === 'local'", 'live bridge boot');
  await waitFor("state.agentHost.rowsSyncedAt !== null", 'agent host chats merged into the library');
  await sleep(150);

  check((await evaluate("document.querySelectorAll('.recent-row').length")) === 4, 'live scan replaces demo sessions');
  check((await evaluate("document.querySelector('[data-count=\"sessions\"]')?.textContent")) === '5', 'live session count includes Agent Host chats');
  check((await evaluate("document.querySelector('.stat-card .stat-value')?.textContent")) === '3', 'profile count comes from backend');
  check((await evaluate("document.querySelector('[data-source-jump=\"codex\"] .rail-src-note')?.textContent")) === '适配器暂未接入', 'unsupported source is marked unavailable');
  check((await evaluate("document.querySelector('[data-source-jump=\"vscode\"] .rail-src-count')?.textContent")) === '2', 'VS Code source counts Agent Host chats');

  await click('.nav-item[data-nav="sessions"]');
  await waitFor("location.hash === '#/sessions'", 'navigate to sessions');
  await sleep(250);
  check((await evaluate("document.querySelectorAll('.session-row').length")) === 5, 'live library merges Agent Host chats');

  await click('[data-filter-source="vscode"]');
  await sleep(150);
  check((await evaluate("document.querySelectorAll('.session-row').length")) === 2, 'VS Code filter shows the Agent Host chats');
  check((await evaluate("document.querySelector('.session-title')?.textContent")) === '默认对话', 'Agent Host chat titles render in the library');
  await click('[data-open-session]');
  await waitFor("location.hash.startsWith('#/session/')", 'open an Agent Host chat');
  await waitFor("document.querySelector('.banner')?.textContent.includes('Agent Host')", 'virtual session explains project-level export');
  await click('[data-agent-host-jump]');
  await waitFor("location.hash === '#/agent-host'", 'jump from a chat to the Agent Host view');
  await waitFor("document.querySelector('.agent-host-tree') !== null", 'the project tree auto-expands for the chat');
  await click('.nav-item[data-nav="sessions"]');
  await waitFor("location.hash === '#/sessions'", 'back to the session library');
  await sleep(150);

  await click('[data-filter-source="dsh"]');
  await sleep(150);
  check((await evaluate("document.querySelectorAll('.session-row').length")) === 1, 'DSH source filter shows the DSH session');
  check((await evaluate("document.querySelector('.session-title')?.textContent")) === '夹具：DSH 发布脚本', 'DSH session maps to the DSH source');
  await click('[data-filter-source="claude"]');
  await sleep(150);

  await click('[data-open-session]');
  await waitFor("location.hash.startsWith('#/session/')", 'open live session');
  await waitFor("document.querySelector('h1')?.textContent.includes('夹具：库存同步幂等改造')", 'session detail loads asynchronously');
  await sleep(250);
  check((await evaluate("document.querySelectorAll('.msg.user').length")) === 1, 'canonical user message renders');
  check((await evaluate("document.querySelectorAll('.tool-card').length")) === 1, 'canonical tool call renders');
  check((await evaluate("document.querySelectorAll('.earlier-btn').length")) === 0, 'fully loaded session has no folded earlier rows');

  await click('.session-top [data-open-export]');
  await waitFor("document.querySelector('.modal-export') !== null", 'export dialog opens');
  check((await evaluate("document.querySelector('[data-export-purpose=\"carry\"]')?.disabled")) === true, 'encrypted purpose is disabled in the live build');
  await click('[data-export-next]');
  await waitFor("document.querySelector('.modal-export')?.textContent.includes('未启用敏感信息扫描')", 'security step explains missing scan');
  check((await evaluate("document.querySelector('#exportPassword') === null")) === true, 'password field is absent in the live build');
  await click('[data-export-next]');
  await waitFor("document.querySelector('.tree-preview') !== null", 'live preflight opens');
  const tree = await evaluate("document.querySelector('.tree-preview')?.textContent || ''");
  check(tree.includes('manifest.json') && tree.includes('canonical/') && tree.includes('native/'), 'preflight describes the real archive layout');
  const preflightText = await evaluate("document.querySelector('.modal-export')?.textContent || ''");
  check(preflightText.includes('未启用敏感信息扫描') && !preflightText.includes('未发现明显密钥'), 'preflight does not claim a secret scan');
  await click('[data-export-next]');
  await waitFor("document.querySelector('.modal-export .success-panel') !== null", 'native export completes');
  check((await evaluate("document.querySelector('.modal-export .success-panel h1')?.textContent")) === '导出包已生成', 'real export success renders');
  check((await evaluate("document.querySelector('.modal-export')?.textContent.includes('native-smoke-backup-2026-12-25.relaypack')")) === true, 'real export file name renders');
  check((await evaluate("window.__calls.some((call) => call.command === 'native_export' && call.args.fileName)")) === true, 'export command receives a file name');
  check((await evaluate("document.querySelector('[data-count=\"packages\"]')?.textContent")) === '1', 'successful export adds a package');

  await click('[data-export-goto-packages]');
  await waitFor("location.hash === '#/packages'", 'navigate to packages');
  await sleep(250);
  check((await evaluate("document.querySelectorAll('.pack-card').length")) === 1, 'exported package appears in live library');

  await click('.nav-item[data-nav="imports"]');
  await waitFor("location.hash === '#/imports'", 'navigate to imports');
  await sleep(200);
  const imports = await evaluate("document.querySelector('#main')?.textContent || ''");
  check(imports.includes('选择 .relaypack') && imports.includes('选择文件') && !imports.includes('尚未接入导入文件选择器'), 'import page offers a native file picker');
  check((await evaluate("document.querySelector('.nav-item[data-nav=\"agent-host\"]') === null")) === true, 'agent host is not a separate sidebar category');

  const agentHostProject = 'C:\\work\\inventory-sync';
  const agentHostPack = 'C:\\fixtures\\out\\agent-host-fixture.relaypack';
  const claudePack = 'C:\\fixtures\\out\\claude-fixture.relaypack';
  const agentHostTarget = 'D:\\target\\inventory';
  await click('[data-action="choose-import-pack"]');
  await waitFor("document.querySelector('#main')?.textContent.includes('Agent Host 项目包')", 'import pack auto-detected as agent host');
  check((await evaluate(`window.__calls.some((call) => call.command === 'native_import_pack_info' && call.args.packPath === ${JSON.stringify(agentHostPack)})`)) === true, 'file picker result is passed to pack auto-detection');
  await click('[data-action="choose-import-target"]');
  await waitFor(`document.querySelector('#agentHostImportTarget')?.value === ${JSON.stringify(agentHostTarget)}`, 'folder picker fills the target');
  await click('[data-agent-host-import-plan]');
  await waitFor("document.querySelector('.agent-host-report') !== null", 'agent host import plan renders');
  check((await evaluate("document.querySelector('.agent-host-report .pill')?.textContent"))?.includes('预演通过'), 'agent host plan shows dry-run status');
  check((await evaluate("document.querySelector('[data-agent-host-import-apply]')?.disabled")) === true, 'agent host apply is gated before acknowledgement');
  await click('[data-agent-host-import-ack]');
  await waitFor("document.querySelector('[data-agent-host-import-apply]') && !document.querySelector('[data-agent-host-import-apply]').disabled", 'agent host apply enables after acknowledgement');
  await click('[data-agent-host-import-apply]');
  await waitFor("typeof state !== 'undefined' && state.agentHost.importPlan && state.agentHost.importPlan.applied === true", 'agent host import applies');
  check((await evaluate(`window.__calls.some((call) => call.command === 'native_agent_host_import_plan' && call.args.packPath === ${JSON.stringify(agentHostPack)} && call.args.targetProject === ${JSON.stringify(agentHostTarget)})`)) === true, 'agent host import plan sends both paths');
  check((await evaluate("window.__calls.some((call) => call.command === 'native_agent_host_import_apply' && call.args.packPath && call.args.targetProject)")) === true, 'agent host import apply uses the native command');
  check((await evaluate("document.querySelector('.agent-host-verification')?.textContent.includes('通过')")) === true, 'agent host import shows verification result');

  await click('[data-action="choose-import-pack"]');
  await waitFor("document.querySelector('#main')?.textContent.includes('Claude Code 会话包')", 'import pack auto-detected as Claude Code');
  check((await evaluate(`window.__calls.some((call) => call.command === 'native_import_pack_info' && call.args.packPath === ${JSON.stringify(claudePack)})`)) === true, 'second file pick resolves to the Claude pack');
  await click('[data-claude-import-plan]');
  await waitFor("document.querySelector('[data-claude-import-apply]') !== null", 'claude import plan renders');
  check((await evaluate("document.querySelector('[data-claude-import-apply]')?.disabled")) === true, 'claude apply is gated before acknowledgement');
  await click('[data-claude-import-ack]');
  await waitFor("document.querySelector('[data-claude-import-apply]') && !document.querySelector('[data-claude-import-apply]').disabled", 'claude apply enables after acknowledgement');
  await click('[data-claude-import-apply]');
  await waitFor("typeof state !== 'undefined' && state.importFlow.claudeReceipt !== null", 'claude import completes');
  check((await evaluate(`window.__calls.some((call) => call.command === 'native_claude_import_apply' && call.args.packPath === ${JSON.stringify(claudePack)} && call.args.force === false)`)) === true, 'claude import apply sends the detected pack');
  check((await evaluate("document.querySelector('#main')?.textContent.includes('写入完成')")) === true, 'claude import shows a receipt');

  const piPack = 'C:\\fixtures\\out\\pi-fixture.relaypack';
  await click('[data-action="choose-import-pack"]');
  await waitFor("document.querySelector('#main')?.textContent.includes('Pi 会话包')", 'import pack auto-detected as Pi');
  check((await evaluate(`window.__calls.some((call) => call.command === 'native_import_pack_info' && call.args.packPath === ${JSON.stringify(piPack)})`)) === true, 'third file pick resolves to the Pi pack');
  await click('[data-claude-import-plan]');
  await waitFor("document.querySelector('[data-claude-import-apply]') !== null", 'pi import plan renders through the shared flow');
  check((await evaluate("document.querySelector('[data-claude-import-apply]')?.textContent.includes('写入 Pi')")) === true, 'pi apply button is labelled for Pi');
  check((await evaluate("document.querySelector('.agent-host-report')?.textContent.includes('.pi\\\\agent\\\\sessions')")) === true, 'pi plan shows the Pi target root');
  await click('[data-claude-import-ack]');
  await waitFor("document.querySelector('[data-claude-import-apply]') && !document.querySelector('[data-claude-import-apply]').disabled", 'pi apply enables after acknowledgement');
  await click('[data-claude-import-apply]');
  await waitFor("typeof state !== 'undefined' && state.importFlow.claudeReceipt && state.importFlow.claudeReceipt.target_agent === 'pi'", 'pi import completes');
  check((await evaluate(`window.__calls.some((call) => call.command === 'native_pi_import_plan' && call.args.packPath === ${JSON.stringify(piPack)} && call.args.force === false)`)) === true, 'pi plan uses the native pi command');
  check((await evaluate(`window.__calls.some((call) => call.command === 'native_pi_import_apply' && call.args.packPath === ${JSON.stringify(piPack)} && call.args.force === false)`)) === true, 'pi apply uses the native pi command');

  /* VS Code Agent Host project tree and export, reached from the packages page */
  await click('.nav-item[data-nav="packages"]');
  await waitFor("location.hash === '#/packages'", 'navigate to packages');
  await sleep(200);
  check((await evaluate("document.querySelector('#main [data-nav=\"agent-host\"]') !== null")) === true, 'agent host project export is reachable from packages');
  await click('#main [data-nav="agent-host"]');
  await waitFor("location.hash === '#/agent-host'", 'navigate to agent host');
  await waitFor("document.querySelectorAll('.agent-host-project').length === 1", 'live agent host project renders');
  check((await evaluate("document.querySelector('.agent-host-project .card-title')?.textContent")) === '夹具：库存同步（Agent Host）', 'agent host project title renders');
  check((await evaluate("document.querySelectorAll('.agent-host-session').length")) === 0, 'agent host tree starts collapsed');
  await click('[data-agent-host-project-toggle="0"]');
  await waitFor("document.querySelectorAll('.agent-host-session').length === 1", 'agent host tree loads');
  check((await evaluate("document.querySelectorAll('.agent-host-chat').length")) === 2, 'agent host shows default and peer chats');

  await click('[data-agent-host-export="0"]');
  await waitFor("document.querySelector('.agent-host-export-result') !== null", 'agent host export result renders');
  check((await evaluate(`window.__calls.some((call) => call.command === 'native_agent_host_export' && call.args.project === ${JSON.stringify(agentHostProject)} && call.args.includeExternal === false)`)) === true, 'agent host export sends project and external flag');
  check((await evaluate("document.querySelector('.agent-host-export-result')?.textContent.includes('agent-host-fixture-2026.relaypack')")) === true, 'agent host export shows the generated file');

  await click('.nav-item[data-nav="diagnostics"]');
  await waitFor("location.hash === '#/diagnostics'", 'navigate to diagnostics');
  await sleep(200);
  const diagnostics = await evaluate("document.querySelector('#main')?.textContent || ''");
  check(diagnostics.includes('Claude Code') && diagnostics.includes('L0 原样恢复'), 'diagnostics uses live capabilities');
  check(diagnostics.includes('deepseek-harness') && diagnostics.includes('读取 / 导出'), 'diagnostics reports DSH read support');
  check(!diagnostics.includes('DSH 桥接插件') || diagnostics.includes('未接入'), 'diagnostics does not claim a working bridge');

  await click('[data-window-action="minimize"]');
  await sleep(100);
  check((await evaluate("window.__calls.some((call) => call.command === 'window_minimize')")) === true, 'window controls are wired to native commands');

  check(browserErrors.length === 0, 'browser reported no script errors');
  if (browserErrors.length) console.log(browserErrors.join('\n'));
} finally {
  if (browser) browser.kill();
}

if (failures.length) {
  console.error(`${failures.length} native smoke check(s) failed.`);
  process.exit(1);
}
console.log('All native bridge smoke checks passed.');
