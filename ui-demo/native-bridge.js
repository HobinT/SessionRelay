'use strict';

/* ==========================================================================
   Tauri bridge. Loaded before app.js; inactive in a normal browser tab.
   The browser demo keeps its fictional data and all interactive simulations.
   ========================================================================== */

(function () {
  const tauri = window.__TAURI__;
  const available = !!(tauri && tauri.core && typeof tauri.core.invoke === 'function');
  const AGENT_TO_SOURCE = {
    'claude-code': 'claude',
    codex: 'codex',
    pi: 'pi',
    'deepseek-harness': 'dsh',
    hermes: 'hermes',
    workbuddy: 'workbuddy',
    zcode: 'zcode',
    'vscode-copilot': 'vscode'
  };
  const SOURCE_TO_AGENT = Object.fromEntries(
    Object.entries(AGENT_TO_SOURCE).map(([agent, source]) => [source, agent])
  );
  let bootstrapped = false;
  let windowBehaviorInstalled = false;

  function invoke(command, args) {
    if (!available) return Promise.reject(new Error('Tauri bridge is not available in this browser.'));
    return tauri.core.invoke(command, args);
  }

  function pad(value) {
    return String(value).padStart(2, '0');
  }

  function formatNativeTime(value, short) {
    if (!value) return '';
    const date = new Date(value);
    if (Number.isNaN(date.getTime())) return String(value);
    const now = new Date();
    const hhmm = `${pad(date.getHours())}:${pad(date.getMinutes())}`;
    if (short) return hhmm;
    if (date.toDateString() === now.toDateString()) return `今天 ${hhmm}`;
    if (date.getFullYear() === now.getFullYear()) {
      return `${pad(date.getMonth() + 1)}月${pad(date.getDate())}日 ${hhmm}`;
    }
    return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${hhmm}`;
  }

  function formatStorageSize(bytes) {
    const n = Number(bytes) || 0;
    if (n >= 1024 * 1024 * 1024) return `${(n / (1024 * 1024 * 1024)).toFixed(2)} GB`;
    if (n >= 1024 * 1024) return `${(n / (1024 * 1024)).toFixed(1)} MB`;
    if (n >= 1024) return `${Math.round(n / 1024)} KB`;
    return `${n} B`;
  }

  function slugify(text, fallback) {
    const base = String(text || '')
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, '-')
      .replace(/^-+|-+$/g, '');
    return base || fallback || 'session';
  }

  function agentToSource(agent) {
    return AGENT_TO_SOURCE[agent] || 'claude';
  }

  function summaryToUi(summary) {
    const source = agentToSource(summary.agent);
    const meta = SOURCES[source] || { name: summary.agent, surfaces: [] };
    const surfaces = Array.isArray(summary.surfaces) && summary.surfaces.length ? summary.surfaces : [meta.name];
    const bytes = Number(summary.size_bytes) || 0;
    return {
      id: `${summary.agent}:${summary.id}`,
      agent: summary.agent,
      nativeId: summary.id,
      source,
      slug: slugify(summary.title, summary.id),
      title: summary.title || '（无标题）',
      workspace: summary.cwd || '（未记录工作目录）',
      updated: formatNativeTime(summary.updated_at, false) || '未知',
      time: summary.updated_at || null,
      size_bytes: bytes,
      sizeMB: bytes / (1024 * 1024),
      size: formatStorageSize(bytes),
      turns: Number(summary.turns) || 0,
      tools: Number(summary.tools) || 0,
      branches: 1,
      branch: 'main',
      subagents: Number(summary.subagents) || 0,
      attachments: Number(summary.attachments) || 0,
      secrets: 0,
      model: summary.model || '未记录模型',
      surfaces,
      path: summary.path || '',
      messages: [],
      earlier: 0,
      loaded: false,
      loading: false,
      loadError: null,
      raw: summary
    };
  }

  function stringifyToolInput(input) {
    if (input == null) return '';
    if (typeof input === 'string') return input;
    try {
      return JSON.stringify(input);
    } catch (error) {
      return String(input);
    }
  }

  function clip(value, max) {
    const text = String(value == null ? '' : value);
    if (text.length <= max) return text;
    return `${text.slice(0, max)}\n…（界面显示已截断；完整内容仍在导出包的原生快照中）`;
  }

  function messagesFromCanonical(canonical) {
    const threads = Array.isArray(canonical.threads) ? canonical.threads : [];
    const thread = threads.find((item) => item.kind === 'main') || threads[0] || { nodes: [] };
    const nodes = Array.isArray(thread.nodes) ? thread.nodes : [];
    const results = new Map();
    nodes.forEach((node) => {
      (node.blocks || []).forEach((block) => {
        if (block.type === 'tool_result') results.set(block.call_id, block);
      });
    });

    const messages = [];
    nodes.forEach((node) => {
      const blocks = Array.isArray(node.blocks) ? node.blocks : [];
      const time = formatNativeTime(node.timestamp, true);
      if (node.role === 'user') {
        const text = blocks.filter((block) => block.type === 'text').map((block) => block.text || '').join('\n\n');
        if (text.trim()) messages.push({ role: 'user', time, text });
        return;
      }
      if (node.role !== 'assistant') return;
      const toolCalls = blocks.filter((block) => block.type === 'tool_call');
      const texts = blocks
        .map((block, index) => ({ block, index }))
        .filter(({ block }) => block.type === 'text' && (block.text || '').trim());
      const thinking = blocks
        .filter((block) => block.type === 'reasoning')
        .map((block) => block.summary || '')
        .filter(Boolean)
        .join('\n\n');
      const leadParts = [];
      const tailParts = [];
      if (toolCalls.length) {
        const lastToolIndex = blocks.reduce((last, block, index) => (block.type === 'tool_call' ? index : last), -1);
        texts.forEach(({ block, index }) => {
          if (index < lastToolIndex) leadParts.push(block.text);
          else tailParts.push(block.text);
        });
      } else {
        texts.forEach(({ block }) => leadParts.push(block.text));
      }
      const tools = toolCalls.map((block) => {
        const result = results.get(block.call_id);
        return {
          name: block.name || 'tool',
          args: clip(stringifyToolInput(block.input), 600),
          state: !result ? '未完成' : result.is_error ? '失败' : '成功',
          output: result ? clip(result.content || '', 12000) : ''
        };
      });
      const lead = leadParts.join('\n\n');
      const tail = tailParts.join('\n\n');
      if (!lead && !tail && !thinking && !tools.length) return;
      const message = { role: 'assistant', time };
      if (thinking) message.thinking = thinking;
      if (lead) message.lead = lead;
      if (tools.length) message.tools = tools;
      if (tail) message.tail = tail;
      messages.push(message);
    });
    return messages;
  }

  function updateChrome() {
    const badge = document.querySelector('.brand-text em');
    if (badge) badge.textContent = 'local';
    const note = document.querySelector('.demo-note');
    if (note) note.textContent = 'v0.1 · 本地引擎已连接 · 未联网';
  }

  function requestAgentHostSync(force) {
    if (typeof window.syncAgentHostSessions !== 'function') return;
    try {
      Promise.resolve(window.syncAgentHostSessions(force)).catch(() => {});
    } catch (error) {
      /* 合并失败不影响扫描主流程 */
    }
  }

  function applyScan(payload) {
    const scan = payload && payload.scan ? payload.scan : payload;
    const supported = payload && Array.isArray(payload.supportedAgents) ? payload.supportedAgents : [];
    const summaries = Array.isArray(scan && scan.sessions) ? scan.sessions : [];
    const profiles = Array.isArray(scan && scan.profiles) ? scan.profiles : [];

    SESSIONS.splice(0, SESSIONS.length, ...summaries.map(summaryToUi));
    state.sessionTotal = SESSIONS.length;
    state.nativeDiagnostics = Array.isArray(scan && scan.diagnostics) ? scan.diagnostics : [];
    state.supportedAgents = supported;

    SOURCE_ORDER.forEach((source) => {
      const meta = SOURCES[source];
      const agent = SOURCE_TO_AGENT[source];
      const isSupported = supported.includes(agent);
      const profile = profiles.find((item) => item.agent === agent);
      const count = SESSIONS.filter((session) => session.source === source).length;
      meta.count = count;
      if (isSupported && profile) {
        meta.status = 'ok';
        meta.statusLabel = '已连接';
        meta.note = '本地数据';
      } else if (isSupported) {
        meta.status = 'muted';
        meta.statusLabel = '未发现';
        meta.note = '未发现存储目录';
      } else {
        meta.status = 'muted';
        meta.statusLabel = '未接入';
        meta.note = '适配器暂未接入';
      }
    });

    state.sourceStats = {
      discovered: profiles.length,
      note: `${supported.length} 个适配器 · ${profiles.length} 个本地位置`
    };
    state.lastScanAt = new Date();
    state.live = true;
    state.nativeReady = true;
    state.nativeError = null;
    state.importPkg = null;
    state.importPhase = 'plan';
    state.selected.clear();
    updateChrome();
    return { sessions: summaries.length, profiles: profiles.length, diagnostics: state.nativeDiagnostics };
  }

  async function bootstrap() {
    if (!available) return false;
    if (bootstrapped) return true;
    state.live = true;
    state.nativeReady = false;
    state.packages.length = 0;
    state.tasks.length = 0;
    state.importPkg = null;
    state.importPhase = 'plan';
    SESSIONS.length = 0;
    state.sessionTotal = 0;
    updateChrome();
    try {
      const payload = await invoke('native_scan');
      applyScan(payload);
      installWindowBehavior();
      bootstrapped = true;
      requestAgentHostSync(false);
      return true;
    } catch (error) {
      state.nativeError = String(error);
      state.nativeReady = true;
      throw error;
    }
  }

  async function refresh() {
    const payload = await invoke('native_scan');
    const result = applyScan(payload);
    installWindowBehavior();
    requestAgentHostSync(true);
    return result;
  }

  async function loadSession(session) {
    if (!available) throw new Error('Tauri bridge is not available.');
    session.loading = true;
    session.loadError = null;
    try {
      const view = await invoke('native_session', { agent: session.agent, id: session.nativeId });
      const canonical = view.canonical || {};
      const summary = view.summary || {};
      session.messages = messagesFromCanonical(canonical);
      session.loaded = true;
      session.loading = false;
      session.loadError = null;
      if (summary.title) session.title = summary.title;
      if (summary.cwd) session.workspace = summary.cwd;
      if (summary.model) session.model = summary.model;
      if (summary.path) session.path = summary.path;
      if (Array.isArray(summary.surfaces) && summary.surfaces.length) session.surfaces = summary.surfaces;
      if (summary.updated_at) session.updated = formatNativeTime(summary.updated_at, false);
      if (summary.size_bytes != null) {
        session.size_bytes = Number(summary.size_bytes) || 0;
        session.sizeMB = session.size_bytes / (1024 * 1024);
        session.size = formatStorageSize(session.size_bytes);
      }
      if (summary.turns != null) session.turns = Number(summary.turns) || 0;
      if (summary.tools != null) session.tools = Number(summary.tools) || 0;
      session.earlier = 0;
      return session;
    } catch (error) {
      session.loading = false;
      session.loadError = String(error);
      throw error;
    }
  }

  async function exportSession(session, fileName) {
    return invoke('native_export', {
      agent: session.agent,
      id: session.nativeId,
      fileName
    });
  }

  function agentHostProjects() {
    return invoke('native_agent_host_projects');
  }

  function agentHostTree(project) {
    return invoke('native_agent_host_tree', { project });
  }

  function agentHostExport(project, includeExternal) {
    return invoke('native_agent_host_export', {
      project,
      includeExternal: !!includeExternal
    });
  }

  function agentHostImportPlan(packPath, targetProject) {
    return invoke('native_agent_host_import_plan', { packPath, targetProject });
  }

  function agentHostImportApply(packPath, targetProject) {
    return invoke('native_agent_host_import_apply', { packPath, targetProject });
  }

  function pickImportPack() {
    return invoke('native_pick_import_pack');
  }

  function pickFolder(startDir) {
    return invoke('native_pick_folder', { startDir: startDir || null });
  }

  function importPackInfo(packPath) {
    return invoke('native_import_pack_info', { packPath });
  }

  function claudeImportPlan(packPath, force) {
    return invoke('native_claude_import_plan', { packPath, force: !!force });
  }

  function claudeImportApply(packPath, force) {
    return invoke('native_claude_import_apply', { packPath, force: !!force });
  }

  function piImportPlan(packPath, force) {
    return invoke('native_pi_import_plan', { packPath, force: !!force });
  }

  function piImportApply(packPath, force) {
    return invoke('native_pi_import_apply', { packPath, force: !!force });
  }

  function windowAction(action) {
    if (action === 'minimize') return invoke('window_minimize');
    if (action === 'maximize') return invoke('window_toggle_maximize');
    if (action === 'close') return invoke('window_close');
    return Promise.resolve();
  }

  function windowDrag() {
    return invoke('window_drag').catch(() => {});
  }

  function installWindowBehavior() {
    if (windowBehaviorInstalled) return;
    windowBehaviorInstalled = true;
    document.addEventListener('mousedown', (event) => {
      if (event.button !== 0 || !(event.target instanceof Element)) return;
      if (!event.target.closest('.titlebar')) return;
      if (event.target.closest('button, input, a, select, textarea, label')) return;
      event.preventDefault();
      windowDrag();
    });
    document.addEventListener('dblclick', (event) => {
      if (!(event.target instanceof Element)) return;
      if (!event.target.closest('.titlebar')) return;
      if (event.target.closest('button, input, a, select, textarea, label')) return;
      windowAction('maximize').catch(() => {});
    });
  }

  window.SessionRelayNative = {
    available,
    bootstrap,
    refresh,
    loadSession,
    exportSession,
    agentHostProjects,
    agentHostTree,
    agentHostExport,
    agentHostImportPlan,
    agentHostImportApply,
    pickImportPack,
    pickFolder,
    importPackInfo,
    claudeImportPlan,
    claudeImportApply,
    piImportPlan,
    piImportApply,
    windowAction,
    windowDrag,
    agentToSource,
    updateChrome
  };
})();
