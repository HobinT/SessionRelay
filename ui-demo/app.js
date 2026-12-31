'use strict';

/* ==========================================================================
   Application state
   ========================================================================== */

const state = {
  theme: 'dark',
  view: 'dashboard',
  currentSessionId: null,
  query: '',
  sourceFilter: 'all',
  selected: new Set(),
  overlay: null,
  export: null,
  handoff: null,
  importPkg: PACKAGES[0],
  importTarget: 'codex',
  importMethod: 'L2',
  importAck: false,
  importPhase: 'plan',
  packages: PACKAGES.map((pkg) => ({ ...pkg })),
  tasks: TASKS.map((task) => ({ ...task })),
  sessionTotal: 142,
  sourceStats: { discovered: 8, note: '5 已连接 · 1 桥接 · 2 只读' },
  live: false,
  nativeReady: false,
  nativeError: null,
  nativeDiagnostics: [],
  supportedAgents: [],
  lastScanAt: null,
  agentHost: {
    loaded: false,
    loading: false,
    error: null,
    projects: [],
    schemaVersion: null,
    codeRoot: '',
    codeUserDir: '',
    agentSessionDataDir: '',
    claudeHome: '',
    dbPath: '',
    stateDbPath: '',
    runningProcesses: [],
    expanded: new Set(),
    trees: {},
    treeLoading: {},
    treeErrors: {},
    treePromises: {},
    rowsSyncedAt: null,
    includeExternal: false,
    exportBusy: null,
    exportResult: null,
    exportError: null,
    importPack: '',
    importTarget: '',
    importPlan: null,
    importPlanError: null,
    importBusy: false,
    importApplyBusy: false,
    importAck: false
  },
  importFlow: {
    pickBusy: false,
    packPath: '',
    info: null,
    error: null,
    claudePlan: null,
    claudeBusy: false,
    claudeApplyBusy: false,
    claudeForce: false,
    claudeAck: false,
    claudeError: null,
    claudeReceipt: null
  }
};

const VIEW_NAMES = ['dashboard', 'sessions', 'imports', 'import-plan', 'packages', 'tasks', 'agent-host', 'diagnostics'];
const THEME_KEY = 'sessionrelay-theme';

/* ==========================================================================
   Theme / overlays
   ========================================================================== */

function setTheme(theme, save) {
  const next = theme === 'light' ? 'light' : 'dark';
  state.theme = next;
  document.documentElement.dataset.theme = next;
  if (save) {
    try { localStorage.setItem(THEME_KEY, next); } catch (error) { /* ignore */ }
  }
}

function initTheme() {
  let stored = 'dark';
  try { stored = localStorage.getItem(THEME_KEY) || 'dark'; } catch (error) { /* ignore */ }
  setTheme(stored, false);
}

function toggleTheme() {
  setTheme(state.theme === 'dark' ? 'light' : 'dark', true);
}

function renderOverlay() {
  const root = document.getElementById('overlayRoot');
  if (!state.overlay) {
    root.innerHTML = '';
    return;
  }
  root.innerHTML = state.overlay === 'export' ? renderExportModal() : renderHandoffModal();
}

function focusModal() {
  requestAnimationFrame(() => {
    const close = document.querySelector('#overlayRoot .modal-close');
    if (close) close.focus();
  });
}

function scrollModalTop() {
  const body = document.querySelector('#overlayRoot .modal-body');
  if (body) body.scrollTop = 0;
}

function closeOverlay(options) {
  const opts = options || {};
  if (state.overlay === 'export' && state.export && state.export.busy) return;
  state.overlay = null;
  state.export = null;
  state.handoff = null;
  renderOverlay();
  if (opts.refreshMain !== false) renderMain(true);
}

function openExport(sessionIds, options) {
  const opts = options || {};
  let ids = (Array.isArray(sessionIds) ? sessionIds : [sessionIds]).filter((id) => getSession(id));
  const hadVirtual = ids.some((id) => getSession(id).virtual);
  ids = ids.filter((id) => !getSession(id).virtual);
  if (hadVirtual) {
    showToast('VS Code 会话请在「导出包 → Agent Host」按项目导出，暂不支持单会话导出。', 'warn');
    if (!ids.length) return;
  }
  if (!ids.length) {
    const fallback = SESSIONS.find((s) => !s.virtual);
    if (fallback) ids = [fallback.id];
  }
  if (!ids.length) {
    showToast('没有可导出的会话。', 'warn');
    return;
  }
  if (state.live && ids.length > 1) {
    ids = ids.slice(0, 1);
    showToast('当前桌面版本一次导出一个会话；已选取第一个。', 'warn');
  }
  let purpose = ['backup', 'carry', 'share'].includes(opts.purpose) ? opts.purpose : 'backup';
  if (state.live) purpose = 'backup';
  const stepRaw = Number(opts.step);
  const step = Number.isFinite(stepRaw) && stepRaw >= 1 && stepRaw <= 4 ? Math.floor(stepRaw) : 1;
  state.export = {
    sessionIds: ids,
    step,
    purpose,
    includeSubagents: true,
    includeAttachments: true,
    encrypt: state.live ? false : purpose !== 'backup',
    redact: state.live ? false : purpose === 'share',
    password: '',
    busy: false,
    complete: false,
    savedPackage: null
  };
  state.handoff = null;
  state.overlay = 'export';
  renderOverlay();
  focusModal();
}

async function openHandoff(sessionId, targetId) {
  let session = getSession(sessionId) || SESSIONS[0];
  if (!session) {
    showToast('没有可交接的会话。', 'warn');
    return;
  }
  if (session.virtual) {
    showToast('VS Code 会话暂不支持直接交接；请在「导出包 → Agent Host」导出项目包后再迁移。', 'warn');
    return;
  }
  if (state.live && !session.loaded) {
    if (!window.SessionRelayNative) {
      showToast('本地桥接不可用。', 'warn');
      return;
    }
    try {
      await window.SessionRelayNative.loadSession(session);
      if (state.view === 'session' && state.currentSessionId === session.id) renderMain(true);
    } catch (error) {
      showToast(`读取会话正文失败：${error}`, 'warn');
      return;
    }
  }
  session = getSession(session.id) || session;
  const target = TARGETS[targetId] ? targetId : 'codex';
  state.export = null;
  state.handoff = {
    sessionId: session.id,
    target,
    scope: 'brief',
    includeTools: true,
    stripToolOutputs: true,
    text: null
  };
  state.handoff.text = buildHandoffText(session, state.handoff);
  state.overlay = 'handoff';
  renderOverlay();
  focusModal();
}

/* ==========================================================================
   Rendering / navigation
   ========================================================================== */

function renderMain(preserveScroll) {
  const main = document.getElementById('main');
  const top = main.scrollTop;
  main.innerHTML = `<div class="main-inner">${renderView()}</div>`;
  if (preserveScroll) main.scrollTop = top; else main.scrollTop = 0;
  updateNav();
  if (state.view === 'sessions') initSessionsSelection();
}

function updateNav() {
  const active = state.view === 'session' ? 'sessions' : state.view === 'import-plan' ? 'imports' : state.view;
  document.querySelectorAll('.nav-item[data-nav]').forEach((item) => {
    const isActive = item.dataset.nav === active;
    item.classList.toggle('active', isActive);
    if (isActive) item.setAttribute('aria-current', 'page');
    else item.removeAttribute('aria-current');
  });
  const counts = {
    sessions: state.sessionTotal,
    packages: state.packages.length,
    tasks: state.tasks.filter((task) => task.status === 'waiting').length
  };
  Object.keys(counts).forEach((key) => {
    document.querySelectorAll(`[data-count="${key}"]`).forEach((el) => { el.textContent = String(counts[key]); });
  });
}

function navigate(view, options) {
  const opts = options || {};
  const path = view === 'session' ? `session/${encodeURIComponent(opts.id)}` : view;
  const hash = `#/${path}`;
  if (location.hash === hash) handleRoute();
  else location.hash = hash;
}

async function handleRoute() {
  const raw = location.hash.replace(/^#\/?/, '');
  const splitIndex = raw.indexOf('?');
  const path = splitIndex === -1 ? raw : raw.slice(0, splitIndex);
  const query = splitIndex === -1 ? '' : raw.slice(splitIndex + 1);
  const params = new URLSearchParams(query);
  let view = 'dashboard';
  let sessionId = null;
  if (path.startsWith('session/')) {
    const candidate = decodeURIComponent(path.slice('session/'.length));
    if (getSession(candidate)) {
      view = 'session';
      sessionId = candidate;
    }
  } else if (VIEW_NAMES.includes(path)) {
    view = path;
  }

  if (state.overlay && !(state.export && state.export.busy)) closeOverlay({ refreshMain: false });

  const themeParam = params.get('theme');
  if (themeParam === 'light' || themeParam === 'dark') setTheme(themeParam, false);

  if (view === 'import-plan') {
    const pkgParam = params.get('pkg');
    if (pkgParam) {
      const found = state.packages.find((pkg) => pkg.id === pkgParam);
      if (found) state.importPkg = found;
    }
    const targetParam = params.get('target');
    if (targetParam && TARGETS[targetParam] && state.importPkg) {
      state.importTarget = targetParam;
      state.importMethod = targetParam === state.importPkg.source ? 'L0' : 'L2';
      state.importAck = false;
    }
    const methodParam = params.get('method');
    if (methodParam === 'L2') state.importMethod = 'L2';
    else if (methodParam === 'L0' && state.importPkg && state.importTarget === state.importPkg.source) state.importMethod = 'L0';
    state.importPhase = params.get('phase') === 'success' ? 'success' : 'plan';
  } else if (state.importPhase === 'progress') {
    state.importPhase = 'plan';
  }

  state.view = view;
  state.currentSessionId = sessionId;

  if (view === 'agent-host' && state.live) {
    loadAgentHost(false);
  }

  if (view === 'session' && state.live && sessionId) {
    const session = getSession(sessionId);
    if (session && !session.loaded && !session.virtual) {
      if (!session.loading) {
        session.loading = true;
        renderMain(false);
        try {
          await window.SessionRelayNative.loadSession(session);
        } catch (error) {
          showToast(`读取会话正文失败：${error}`, 'warn');
        }
        if (state.view !== 'session' || state.currentSessionId !== sessionId) return;
      } else {
        renderMain(false);
        return;
      }
    }
  }

  renderMain(false);

  if (view === 'session') {
    if (params.get('export') === '1') {
      openExport([sessionId], { purpose: params.get('purpose') || 'backup', step: params.get('step') || 1 });
    } else if (params.get('handoff') === '1') {
      openHandoff(sessionId, params.get('target'));
    }
  }
}

/* ==========================================================================
   Sessions selection
   ========================================================================== */

function updateSessionsToolbar() {
  const count = state.selected.size;
  const button = document.getElementById('exportSelectedBtn');
  if (button) {
    button.disabled = count === 0;
    button.innerHTML = `${icon('download')}导出所选${count ? ` (${count})` : ''}`;
  }
  const info = document.getElementById('selectionInfo');
  if (info) info.textContent = count ? `已选择 ${count} 个会话` : '选择会话以导出或交接';
  const all = document.getElementById('selectAll');
  if (all) {
    const visible = filteredSessions();
    const selectedVisible = visible.filter((s) => state.selected.has(s.id)).length;
    all.checked = visible.length > 0 && selectedVisible === visible.length;
    all.indeterminate = selectedVisible > 0 && selectedVisible < visible.length;
  }
}

function initSessionsSelection() {
  updateSessionsToolbar();
}

/* ==========================================================================
   Toast / clipboard / download
   ========================================================================== */

function showToast(message, tone) {
  const root = document.getElementById('toastRoot');
  const kind = tone === 'warn' ? 'warn' : tone === 'error' ? 'error' : 'ok';
  const svg = kind === 'ok' ? icon('check-circle') : icon('alert');
  const el = document.createElement('div');
  el.className = `toast ${kind === 'ok' ? '' : kind}`;
  el.innerHTML = `${svg}<span>${esc(message)}</span>`;
  root.appendChild(el);
  while (root.children.length > 3) root.firstElementChild.remove();
  setTimeout(() => {
    el.classList.add('leaving');
    setTimeout(() => el.remove(), 220);
  }, 3200);
}

function fallbackCopy(text) {
  const area = document.createElement('textarea');
  area.value = text;
  area.setAttribute('readonly', '');
  area.style.position = 'fixed';
  area.style.opacity = '0';
  area.style.pointerEvents = 'none';
  document.body.appendChild(area);
  area.focus();
  area.select();
  let ok = false;
  try { ok = document.execCommand('copy'); } catch (error) { ok = false; }
  area.remove();
  if (!ok) throw new Error('copy failed');
}

async function copyText(text, successMessage) {
  try {
    if (navigator.clipboard && window.isSecureContext) await navigator.clipboard.writeText(text);
    else fallbackCopy(text);
    showToast(successMessage || '已复制到剪贴板。');
  } catch (error) {
    try {
      fallbackCopy(text);
      showToast(successMessage || '已复制到剪贴板。');
    } catch (fallbackError) {
      showToast('复制失败，请手动选择文本后复制。', 'warn');
    }
  }
}

function downloadText(filename, text) {
  const blob = new Blob([text], { type: 'text/markdown;charset=utf-8' });
  const url = URL.createObjectURL(blob);
  const anchor = document.createElement('a');
  anchor.href = url;
  anchor.download = filename;
  document.body.appendChild(anchor);
  anchor.click();
  anchor.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
  showToast(`已开始下载 ${filename}`);
}

/* ==========================================================================
   Export actions
   ========================================================================== */

function scheduleExportCompletion() {
  setTimeout(() => {
    if (!state.export || !state.export.busy || state.export.step !== 3) return;
    completeExport();
  }, 1150);
}

function completeExport(actual) {
  const exp = state.export;
  if (!exp) return;
  const sessions = getExportSessions(exp);
  if (!sessions.length) return;
  const meta = exportPurposeMeta(exp.purpose);
  const name = (actual && actual.fileName) || exportFileName(exp);
  const actualBytes = actual && actual.sizeBytes != null ? Number(actual.sizeBytes) : null;
  const sizeMB = actualBytes != null ? Number((actualBytes / (1024 * 1024)).toFixed(2)) : Number(exportSizeMB(exp).toFixed(1));
  const totalTurns = sessions.reduce((n, s) => n + s.turns, 0);
  const totalAttachments = exp.includeAttachments ? sessions.reduce((n, s) => n + (s.attachments || 0), 0) : 0;
  const first = sessions[0];
  const saved = {
    id: `p-${Date.now()}`,
    name,
    source: first.source,
    title: sessions.length === 1 ? first.title : `${sessions.length} 个会话`,
    slug: first.slug,
    nativeId: first.nativeId,
    workspace: first.workspace,
    turns: totalTurns,
    sizeMB,
    size: actualBytes != null ? formatBytesSize(actualBytes) : formatMB(sizeMB),
    sessions: sessions.length,
    mode: meta.label,
    date: '刚刚',
    encrypted: exp.encrypt,
    native: meta.native,
    attachments: totalAttachments,
    path: actual && actual.archivePath ? actual.archivePath : null,
    hash: `${(Date.now() % 0xffff).toString(16).padStart(4, '0')}…${(sessions.length * 7 + 0x2a).toString(16)}`
  };
  state.packages.unshift(saved);
  state.tasks.unshift({
    id: `t-export-${Date.now()}`,
    icon: 'download',
    tone: 'ok',
    title: `导出会话 · ${meta.label}`,
    sub: name,
    status: 'done',
    label: '已完成',
    time: '刚刚',
    action: '查看',
    actionView: 'packages'
  });
  exp.savedPackage = saved;
  exp.busy = false;
  exp.complete = true;
  exp.step = 4;
  exp.password = '';
  updateNav();
  renderOverlay();
  showToast(saved.path ? `导出包已生成：${saved.path}` : '导出包已生成，并加入“导出包”。');
}

function goExportNext() {
  const exp = state.export;
  if (!exp || exp.busy) return;
  if (exp.step === 1) {
    exp.step = 2;
    renderOverlay();
    scrollModalTop();
    focusModal();
    return;
  }
  if (exp.step === 2) {
    if (exp.encrypt && exp.password.length < 8) {
      showToast('请输入至少 8 位口令，或关闭加密。', 'warn');
      return;
    }
    exp.step = 3;
    renderOverlay();
    scrollModalTop();
    focusModal();
    return;
  }
  if (exp.step === 3) {
    if (exp.busy) return;
    exp.busy = true;
    exp.step = 3;
    renderOverlay();
    scrollModalTop();
    if (state.live) {
      const session = getExportSessions(exp)[0];
      if (!session || !window.SessionRelayNative) {
        exp.busy = false;
        renderOverlay();
        showToast('本地导出引擎不可用。', 'warn');
        return;
      }
      window.SessionRelayNative.exportSession(session, exportFileName(exp))
        .then((result) => {
          if (state.export !== exp) return;
          completeExport(result);
        })
        .catch((error) => {
          exp.busy = false;
          renderOverlay();
          showToast(`导出失败：${error}`, 'warn');
        });
      return;
    }
    scheduleExportCompletion();
  }
}

function goExportBack() {
  const exp = state.export;
  if (!exp || exp.busy || exp.step <= 1) return;
  exp.step -= 1;
  renderOverlay();
  scrollModalTop();
  focusModal();
}

function setExportPurpose(purpose) {
  const exp = state.export;
  if (!exp || exp.busy) return;
  if (!['backup', 'carry', 'share'].includes(purpose)) return;
  exp.purpose = purpose;
  exp.encrypt = purpose !== 'backup';
  exp.redact = purpose === 'share';
  exp.password = '';
  renderOverlay();
  focusModal();
}

function toggleExportInclude(key) {
  const exp = state.export;
  if (!exp || exp.busy) return;
  if (key === 'includeSubagents' || key === 'includeAttachments') {
    exp[key] = !exp[key];
    renderOverlay();
    focusModal();
  }
}

function toggleExportFlag(key) {
  const exp = state.export;
  if (!exp || exp.busy) return;
  if (key === 'redact' && exp.purpose !== 'share') return;
  if (key !== 'redact' && key !== 'encrypt') return;
  exp[key] = !exp[key];
  if (key === 'encrypt' && !exp.encrypt) exp.password = '';
  renderOverlay();
  scrollModalTop();
  focusModal();
}

function syncExportPasswordUI() {
  const exp = state.export;
  if (!exp) return;
  const need = exp.encrypt && exp.password.length < 8;
  const next = document.querySelector('.modal-export [data-export-next]');
  if (next) next.disabled = need || exp.busy;
  const hint = document.querySelector('.modal-export .input-hint');
  if (hint) {
    if (need) hint.textContent = exp.password.length ? `还差 ${8 - exp.password.length} 位。` : '至少 8 位字符。';
    else hint.textContent = '口令不会被保存；丢失后无法恢复此包。';
  }
  const foot = document.querySelector('.modal-export .modal-foot .foot-left');
  if (foot && exp.step === 2) foot.textContent = need ? '请输入至少 8 位口令后继续' : '本机处理 · 无账号 · 无上传';
}

/* ==========================================================================
   Handoff actions
   ========================================================================== */

function regenerateHandoff() {
  const handoff = state.handoff;
  if (!handoff) return;
  const session = getSession(handoff.sessionId);
  if (!session) return;
  handoff.text = buildHandoffText(session, handoff);
}

function updateHandoffMeta() {
  const handoff = state.handoff;
  if (!handoff) return;
  const target = TARGETS[handoff.target] || TARGETS.codex;
  const meta = document.getElementById('handoffMetaText');
  if (meta) meta.textContent = `约 ${formatChars((handoff.text || '').length)} 字符 · 目标：${target.name}`;
}

function setHandoffTarget(targetId) {
  if (!state.handoff || !TARGETS[targetId]) return;
  state.handoff.target = targetId;
  regenerateHandoff();
  renderOverlay();
  focusModal();
}

function setHandoffScope(scope) {
  if (!state.handoff || !['brief', 'full'].includes(scope)) return;
  state.handoff.scope = scope;
  regenerateHandoff();
  renderOverlay();
  scrollModalTop();
  focusModal();
}

function toggleHandoffFlag(key) {
  if (!state.handoff) return;
  if (key !== 'includeTools' && key !== 'stripToolOutputs') return;
  state.handoff[key] = !state.handoff[key];
  regenerateHandoff();
  renderOverlay();
  scrollModalTop();
  focusModal();
}

/* ==========================================================================
   VS Code Agent Host actions
   ========================================================================== */

function agentHostProjectByIndex(index) {
  return agentHostDisplayProjects()[Number(index)] || null;
}

function sameAgentHostPath(left, right) {
  const clean = (value) => String(value || '').trim().replace(/\//g, '\\').replace(/\\+$/g, '').toLowerCase();
  return clean(left) === clean(right);
}

async function loadAgentHost(force) {
  const ah = state.agentHost;
  if (!state.live || !window.SessionRelayNative) return;
  if (ah.loading || (ah.loaded && !force)) return;
  if (typeof window.SessionRelayNative.agentHostProjects !== 'function') {
    ah.error = '当前桌面桥接不包含 Agent Host 命令。';
    ah.loaded = true;
    if (state.view === 'agent-host') renderMain(true);
    return;
  }
  ah.loading = true;
  ah.error = null;
  if (state.view === 'agent-host') renderMain(true);
  try {
    const payload = await window.SessionRelayNative.agentHostProjects();
    ah.projects = Array.isArray(payload && payload.projects) ? payload.projects : [];
    ah.schemaVersion = payload && payload.schemaVersion != null ? payload.schemaVersion : null;
    ah.codeRoot = (payload && payload.codeRoot) || '';
    ah.codeUserDir = (payload && payload.codeUserDir) || '';
    ah.agentSessionDataDir = (payload && payload.agentSessionDataDir) || '';
    ah.claudeHome = (payload && payload.claudeHome) || '';
    ah.dbPath = (payload && payload.dbPath) || '';
    ah.stateDbPath = (payload && payload.stateDbPath) || '';
    ah.runningProcesses = Array.isArray(payload && payload.runningProcesses) ? payload.runningProcesses : [];
    ah.error = (payload && payload.error) || null;
    ah.loaded = true;
    if (force) {
      ah.expanded.clear();
      ah.trees = {};
      ah.treeLoading = {};
      ah.treeErrors = {};
      ah.treePromises = {};
    }
  } catch (error) {
    ah.error = String(error);
    ah.loaded = false;
  } finally {
    ah.loading = false;
    if (state.view === 'agent-host') renderMain(true);
  }
}

function loadAgentHostTree(project, key) {
  const ah = state.agentHost;
  const treeKey = key || agentHostProjectKey(project);
  if (!state.live || ah.trees[treeKey]) return Promise.resolve(ah.trees[treeKey]);
  if (ah.treePromises[treeKey]) return ah.treePromises[treeKey];
  if (!window.SessionRelayNative || typeof window.SessionRelayNative.agentHostTree !== 'function') return Promise.resolve(null);
  ah.treeLoading[treeKey] = true;
  ah.treeErrors[treeKey] = null;
  if (state.view === 'agent-host') renderMain(true);
  const promise = window.SessionRelayNative.agentHostTree(agentHostProjectSelector(project))
    .then((tree) => {
      ah.trees[treeKey] = tree;
      return tree;
    })
    .catch((error) => {
      ah.treeErrors[treeKey] = String(error);
      return null;
    })
    .finally(() => {
      ah.treeLoading[treeKey] = false;
      delete ah.treePromises[treeKey];
      if (state.view === 'agent-host') renderMain(true);
    });
  ah.treePromises[treeKey] = promise;
  return promise;
}

/* --------------------------------------------------------------------------
   VS Code（Agent Host）会话并入「会话」页：把每个项目可见、未归档的 chat
   合成 source:'vscode' 的只读行（virtual）。正文仍由 VS Code 持有，导出与
   迁移走「导出包 → Agent Host」，因此这类行不参与单会话导出/交接。
   -------------------------------------------------------------------------- */

function vscodeWorkspaceLabel(value) {
  let text = String(value || '');
  if (/^file:\/\//i.test(text)) {
    try {
      text = decodeURIComponent(text.replace(/^file:\/\/\/?/i, ''));
    } catch (error) {
      text = text.replace(/^file:\/\/\/?/i, '');
    }
    text = text.replace(/\|/, ':').replace(/\//g, '\\');
  }
  return text;
}

function buildAgentHostSessionRow(project, session, chat) {
  const directories = Array.isArray(chat.working_directories) ? chat.working_directories : [];
  const workspace = vscodeWorkspaceLabel(project.project_path || project.project_uri || directories[0] || '') || '（未记录工作目录）';
  const title = chat.title || session.title || '（未命名 chat）';
  const slug = String(title).toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '') || 'session';
  const parsed = new Date(session.modified_time || '');
  return {
    id: `vscode-copilot:${chat.uri}`,
    agent: 'vscode-copilot',
    nativeId: chat.uri,
    source: 'vscode',
    virtual: true,
    slug,
    title,
    workspace,
    updated: agentHostTimeLabel(session.modified_time) || '未知',
    time: Number.isNaN(parsed.getTime()) ? null : parsed.toISOString(),
    size_bytes: 0,
    sizeMB: 0,
    size: '未知',
    turns: 0,
    tools: 0,
    branches: 1,
    branch: 'main',
    subagents: 0,
    attachments: 0,
    secrets: 0,
    model: session.provider ? `${session.provider}（Agent Host）` : 'Agent Host',
    surfaces: ['VS Code'],
    path: state.agentHost.dbPath || chat.uri,
    messages: [],
    earlier: 0,
    loaded: false,
    loading: false,
    loadError: null,
    raw: {
      project: agentHostProjectKey(project),
      project_title: project.title || '',
      session_uri: session.uri || '',
      chat_uri: chat.uri,
      provider: session.provider || '',
      provider_session_id: chat.provider_session_id || null,
      kind: chat.kind || null,
      is_default: !!chat.is_default
    }
  };
}

function collectAgentHostSessionRows() {
  const ah = state.agentHost;
  const rows = [];
  const seen = new Set();
  for (const project of ah.projects) {
    const tree = ah.trees[agentHostProjectKey(project)];
    const sessions = tree && Array.isArray(tree.sessions) ? tree.sessions : [];
    for (const session of sessions) {
      // 外部会话是 Agent Host 自动发现的 Claude 兼容转录，Claude Code 来源里已有，避免重复。
      if (!session || session.external) continue;
      const chats = Array.isArray(session.chats) ? session.chats : [];
      for (const chat of chats) {
        if (!chat || !chat.uri || chat.visible === false || chat.archived) continue;
        if (seen.has(chat.uri)) continue;
        seen.add(chat.uri);
        rows.push(buildAgentHostSessionRow(project, session, chat));
      }
    }
  }
  return rows;
}

function applyAgentHostRows() {
  const rows = collectAgentHostSessionRows();
  for (let i = SESSIONS.length - 1; i >= 0; i -= 1) {
    if (SESSIONS[i].source === 'vscode') SESSIONS.splice(i, 1);
  }
  SESSIONS.push(...rows);
  state.sessionTotal = SESSIONS.length;
  const meta = SOURCES.vscode;
  if (rows.length) {
    meta.status = 'ok';
    meta.statusLabel = '已连接';
    meta.note = 'Agent Host 转录';
  } else if (state.agentHost.loaded && !state.agentHost.error) {
    meta.status = 'muted';
    meta.statusLabel = '未发现';
    meta.note = '无可见 Agent Host 会话';
  }
  meta.count = rows.length;
  state.agentHost.rowsSyncedAt = new Date().toISOString();
  if (state.view === 'sessions' || state.view === 'dashboard') renderMain(true);
  else updateNav();
}

let agentHostRowsSync = null;

function syncAgentHostSessions(force) {
  if (!state.live || !window.SessionRelayNative) return Promise.resolve();
  if (typeof window.SessionRelayNative.agentHostProjects !== 'function' || typeof window.SessionRelayNative.agentHostTree !== 'function') return Promise.resolve();
  if (agentHostRowsSync) return agentHostRowsSync;
  const run = (async () => {
    try {
      await loadAgentHost(!!force);
      const ah = state.agentHost;
      if (!ah.loaded) return;
      await Promise.all(ah.projects.map((project) => loadAgentHostTree(project, agentHostProjectKey(project))));
      applyAgentHostRows();
    } catch (error) {
      state.agentHost.error = state.agentHost.error || String(error);
    } finally {
      if (agentHostRowsSync === run) agentHostRowsSync = null;
    }
  })();
  agentHostRowsSync = run;
  return run;
}

function toggleAgentHostProject(index) {
  const project = agentHostProjectByIndex(index);
  if (!project) return;
  const key = agentHostProjectKey(project);
  const ah = state.agentHost;
  if (ah.expanded.has(key)) {
    ah.expanded.delete(key);
    renderMain(true);
    return;
  }
  ah.expanded.add(key);
  renderMain(true);
  if (state.live && !ah.trees[key]) loadAgentHostTree(project, key);
}

async function exportAgentHostProject(index) {
  const project = agentHostProjectByIndex(index);
  if (!project) return;
  if (!state.live) {
    showToast('这是 UI 演示；桌面版会读取本机 Agent Host 并导出项目包。', 'warn');
    return;
  }
  if (!window.SessionRelayNative || typeof window.SessionRelayNative.agentHostExport !== 'function') {
    showToast('当前桌面桥接不包含 Agent Host 导出命令。', 'warn');
    return;
  }
  const ah = state.agentHost;
  if (ah.exportBusy) {
    showToast('已有 Agent Host 导出任务在进行中。', 'warn');
    return;
  }
  const key = agentHostProjectKey(project);
  ah.exportBusy = key;
  ah.exportError = null;
  ah.exportResult = null;
  renderMain(true);
  try {
    const result = await window.SessionRelayNative.agentHostExport(agentHostProjectSelector(project), ah.includeExternal);
    ah.exportResult = result;
    showToast(`Agent Host 项目包已导出：${result.fileName || result.archivePath || ''}`);
  } catch (error) {
    ah.exportError = String(error);
    showToast(`Agent Host 导出失败：${error}`, 'warn');
  } finally {
    ah.exportBusy = null;
    if (state.view === 'agent-host') renderMain(true);
  }
}

async function planAgentHostImport() {
  const ah = state.agentHost;
  if (!state.live) {
    showToast('这是 UI 演示；桌面版才会读取本机 Agent Host 并做导入预演。', 'warn');
    return;
  }
  if (!window.SessionRelayNative || typeof window.SessionRelayNative.agentHostImportPlan !== 'function') {
    showToast('当前桌面桥接不包含 Agent Host 导入命令。', 'warn');
    return;
  }
  if (ah.importBusy) return;
  const pack = String(ah.importPack || '').trim();
  const target = String(ah.importTarget || '').trim();
  ah.importPack = pack;
  ah.importTarget = target;
  if (!pack || !target) {
    ah.importPlan = null;
    ah.importAck = false;
    ah.importPlanError = '请先选择导入包和目标项目文件夹。';
    renderMain(true);
    return;
  }
  ah.importBusy = true;
  ah.importApplyBusy = false;
  ah.importPlanError = null;
  ah.importPlan = null;
  ah.importAck = false;
  renderMain(true);
  try {
    const report = await window.SessionRelayNative.agentHostImportPlan(pack, target);
    ah.importPlan = report;
    if (!report.ready) showToast('Agent Host 预演发现冲突；本次不会写入。', 'warn');
  } catch (error) {
    ah.importPlanError = String(error);
    showToast(`Agent Host 预演失败：${error}`, 'warn');
  } finally {
    ah.importBusy = false;
    if (state.view === 'agent-host' || state.view === 'imports') renderMain(true);
  }
}

async function applyAgentHostImport() {
  const ah = state.agentHost;
  if (!state.live) {
    showToast('这是 UI 演示；桌面版才会写入本机 Agent Host。', 'warn');
    return;
  }
  if (!window.SessionRelayNative || typeof window.SessionRelayNative.agentHostImportApply !== 'function') {
    showToast('当前桌面桥接不包含 Agent Host 写入命令。', 'warn');
    return;
  }
  if (ah.importBusy) return;
  const plan = ah.importPlan;
  if (!ah.importAck || !plan || !plan.ready || plan.applied) {
    showToast('请先完成无冲突的预演，并勾选写入前确认。', 'warn');
    return;
  }
  const pack = String(ah.importPack || '').trim();
  const target = String(ah.importTarget || '').trim();
  if (!sameAgentHostPath(pack, plan.pack) || !sameAgentHostPath(target, plan.target_project_path)) {
    showToast('项目包或目标路径已改变，请重新预演。', 'warn');
    return;
  }
  ah.importBusy = true;
  ah.importApplyBusy = true;
  ah.importPlanError = null;
  renderMain(true);
  let applied = false;
  try {
    const report = await window.SessionRelayNative.agentHostImportApply(pack, target);
    ah.importPlan = report;
    ah.importAck = false;
    if (report.applied) {
      applied = true;
      showToast('Agent Host 项目已安全写入。');
    } else if (!report.ready) {
      showToast('Agent Host 写入被阻止：存在冲突。', 'warn');
    }
  } catch (error) {
    ah.importPlanError = String(error);
    showToast(`Agent Host 写入失败：${error}`, 'warn');
  } finally {
    ah.importBusy = false;
    ah.importApplyBusy = false;
    if (state.view === 'agent-host' || state.view === 'imports') renderMain(true);
  }
  if (applied) loadAgentHost(true);
}

function refreshImportView() {
  if (state.view === 'imports') renderMain(true);
}

function resetImportSelection(path) {
  const flow = state.importFlow;
  flow.packPath = path || '';
  flow.info = null;
  flow.error = null;
  flow.claudePlan = null;
  flow.claudeBusy = false;
  flow.claudeApplyBusy = false;
  flow.claudeForce = false;
  flow.claudeAck = false;
  flow.claudeError = null;
  flow.claudeReceipt = null;
  const ah = state.agentHost;
  ah.importPack = '';
  ah.importTarget = '';
  ah.importPlan = null;
  ah.importPlanError = null;
  ah.importAck = false;
}

async function selectImportPack(path) {
  if (!path || !state.live) return;
  if (!window.SessionRelayNative || typeof window.SessionRelayNative.importPackInfo !== 'function') {
    state.importFlow.error = '当前桌面桥接不包含导入包识别命令，请更新桌面版。';
    refreshImportView();
    return;
  }
  const flow = state.importFlow;
  resetImportSelection(path);
  flow.pickBusy = true;
  refreshImportView();
  try {
    const info = await window.SessionRelayNative.importPackInfo(path);
    flow.info = info;
    if (info.kind === 'agent-host') {
      state.agentHost.importPack = path;
      if (info.source_project_exists && info.source_project_path) {
        state.agentHost.importTarget = info.source_project_path;
      }
    }
  } catch (error) {
    flow.error = String(error);
    showToast(`导入包识别失败：${error}`, 'warn');
  } finally {
    flow.pickBusy = false;
    refreshImportView();
  }
}

async function chooseImportPack() {
  if (!state.live) {
    showToast('浏览器演示不读取本机文件；请在桌面版选择导入包。', 'warn');
    return;
  }
  if (!window.SessionRelayNative || typeof window.SessionRelayNative.pickImportPack !== 'function') {
    showToast('当前桌面桥接不包含文件选择命令，请更新桌面版。', 'warn');
    return;
  }
  const flow = state.importFlow;
  if (flow.pickBusy) return;
  flow.pickBusy = true;
  refreshImportView();
  try {
    const path = await window.SessionRelayNative.pickImportPack();
    if (path) await selectImportPack(path);
  } catch (error) {
    flow.error = String(error);
    showToast(`选择导入包失败：${error}`, 'warn');
  } finally {
    flow.pickBusy = false;
    refreshImportView();
  }
}

async function chooseImportTargetFolder() {
  if (!state.live || !window.SessionRelayNative || typeof window.SessionRelayNative.pickFolder !== 'function') {
    showToast('当前桌面桥接不包含文件夹选择命令，请更新桌面版。', 'warn');
    return;
  }
  const ah = state.agentHost;
  const info = state.importFlow.info;
  const start = ah.importTarget || (info && info.source_project_path) || '';
  try {
    const path = await window.SessionRelayNative.pickFolder(start);
    if (!path) return;
    ah.importTarget = path;
    ah.importPlan = null;
    ah.importPlanError = null;
    ah.importAck = false;
    refreshImportView();
  } catch (error) {
    ah.importPlanError = String(error);
    showToast(`选择目标文件夹失败：${error}`, 'warn');
    refreshImportView();
  }
}

function sessionImportBridge(info) {
  const native = window.SessionRelayNative;
  if (!native) return null;
  if (info && info.kind === 'pi') {
    return { label: 'Pi', plan: native.piImportPlan, apply: native.piImportApply };
  }
  return { label: 'Claude Code', plan: native.claudeImportPlan, apply: native.claudeImportApply };
}

async function planClaudeImport() {
  const flow = state.importFlow;
  if (!state.live || !flow.packPath) return;
  const bridge = sessionImportBridge(flow.info);
  if (!bridge || typeof bridge.plan !== 'function') {
    showToast('当前桌面桥接不包含会话导入命令，请更新桌面版。', 'warn');
    return;
  }
  if (flow.claudeBusy || flow.claudeApplyBusy) return;
  flow.claudeBusy = true;
  flow.claudeError = null;
  flow.claudePlan = null;
  flow.claudeReceipt = null;
  flow.claudeAck = false;
  refreshImportView();
  try {
    flow.claudePlan = await bridge.plan(flow.packPath, flow.claudeForce);
    if (!flow.claudePlan.can_apply) {
      showToast('目标位置已有同名文件；如需覆盖，请勾选“备份后覆盖”后重新预演。', 'warn');
    }
  } catch (error) {
    flow.claudeError = String(error);
    showToast(`${bridge.label} 预演失败：${error}`, 'warn');
  } finally {
    flow.claudeBusy = false;
    refreshImportView();
  }
}

async function applyClaudeImport() {
  const flow = state.importFlow;
  const plan = flow.claudePlan;
  if (!state.live || !flow.claudeAck || !plan || !plan.can_apply) {
    showToast('请先完成无冲突的预演，并勾选写入前确认。', 'warn');
    return;
  }
  const bridge = sessionImportBridge(flow.info);
  if (!bridge || typeof bridge.apply !== 'function') {
    showToast('当前桌面桥接不包含会话写入命令，请更新桌面版。', 'warn');
    return;
  }
  if (flow.claudeBusy || flow.claudeApplyBusy) return;
  flow.claudeApplyBusy = true;
  flow.claudeError = null;
  refreshImportView();
  try {
    const receipt = await bridge.apply(flow.packPath, flow.claudeForce);
    flow.claudeReceipt = receipt;
    flow.claudePlan = null;
    flow.claudeAck = false;
    showToast(`${bridge.label} 会话已写入：${receipt.session_id || ''}`);
  } catch (error) {
    flow.claudeError = String(error);
    showToast(`${bridge.label} 写入失败：${error}`, 'warn');
  } finally {
    flow.claudeApplyBusy = false;
    refreshImportView();
  }
}

/* ==========================================================================
   Import actions
   ========================================================================== */

function openImportForPackage(pkg, defaultTarget) {
  if (state.live) {
    navigate('imports');
    const path = pkg && (pkg.path || pkg.archivePath);
    if (path) selectImportPack(path);
    else chooseImportPack();
    return;
  }
  if (!pkg) return;
  let targetId = TARGETS[defaultTarget] ? defaultTarget : (TARGETS[pkg.source] ? pkg.source : 'codex');
  state.importPkg = pkg;
  state.importTarget = targetId;
  state.importMethod = targetId === pkg.source ? 'L0' : 'L2';
  state.importAck = false;
  state.importPhase = 'plan';
  navigate('import-plan');
}

function selectImportTarget(targetId) {
  if (state.importPhase !== 'plan' || !TARGETS[targetId]) return;
  state.importTarget = targetId;
  state.importMethod = targetId === state.importPkg.source ? 'L0' : 'L2';
  state.importAck = false;
  renderMain(true);
}

function selectImportMethod(method) {
  if (state.importPhase !== 'plan') return;
  if (!['L0', 'L2'].includes(method)) return;
  if (method === 'L0' && state.importTarget !== state.importPkg.source) return;
  state.importMethod = method;
  state.importAck = false;
  renderMain(true);
}

function toggleImportAck() {
  if (state.importPhase !== 'plan') return;
  state.importAck = !state.importAck;
  renderMain(true);
}

function markImportTaskComplete() {
  const target = TARGETS[state.importTarget];
  const method = methodLabel(state.importMethod);
  const waiting = state.tasks.find((task) => task.status === 'waiting');
  if (waiting) {
    waiting.status = 'done';
    waiting.tone = 'ok';
    waiting.icon = 'check-circle';
    waiting.title = `导入会话 · ${target.name}`;
    waiting.sub = `${state.importPkg.title} · ${method} · 已完成`;
    waiting.label = '已完成';
    waiting.time = '刚刚';
    waiting.action = '查看';
    waiting.actionView = 'tasks';
  } else {
    state.tasks.unshift({
      id: `t-import-${Date.now()}`,
      icon: 'check-circle',
      tone: 'ok',
      title: `导入会话 · ${target.name}`,
      sub: `${state.importPkg.title} · ${method} · 已完成`,
      status: 'done',
      label: '已完成',
      time: '刚刚',
      action: '查看',
      actionView: 'tasks'
    });
  }
}

function confirmImport() {
  if (state.importPhase !== 'plan' || !state.importAck) return;
  const target = TARGETS[state.importTarget];
  if (!target) return;
  state.importPhase = 'progress';
  renderMain(true);
  setTimeout(() => {
    if (state.importPhase !== 'progress' || state.view !== 'import-plan') return;
    markImportTaskComplete();
    state.importPhase = 'success';
    updateNav();
    renderMain(false);
    showToast(`${target.name} 会话已创建，并通过可见性校验。`);
  }, 1300);
}

function runTaskAction(taskId) {
  const task = state.tasks.find((item) => item.id === taskId);
  if (!task) return;
  if (task.actionView === 'import-plan') {
    openImportForPackage(state.packages[0] || PACKAGES[0], 'codex');
    return;
  }
  if (task.actionView) navigate(task.actionView);
}

/* ==========================================================================
   Misc actions
   ========================================================================== */

async function runNativeRescan() {
  if (!state.live || !window.SessionRelayNative) return;
  showToast('正在扫描本机来源…');
  try {
    const result = await window.SessionRelayNative.refresh();
    if (state.view === 'import-plan') {
      navigate('imports');
      return;
    }
    if (state.view === 'session' && state.currentSessionId) {
      if (getSession(state.currentSessionId)) {
        renderMain(true);
        handleRoute();
      } else {
        navigate('sessions');
      }
    } else {
      renderMain(true);
    }
    showToast(`扫描完成：发现 ${result.sessions} 个会话、${result.profiles} 个来源位置。`);
  } catch (error) {
    showToast(`扫描失败：${error}`, 'warn');
  }
}

function handleMiscAction(action) {
  switch (action) {
    case 'rescan':
      if (state.live) {
        runNativeRescan();
        break;
      }
      showToast('来源扫描完成：8 个来源可读，格式均在支持范围内。');
      break;
    case 'retry-session':
      handleRoute();
      break;
    case 'session-menu':
      showToast(state.live ? '更多会话操作将在后续版本提供。' : '会话操作菜单将在后续版本提供；这里只演示导出与交接。');
      break;
    case 'package-menu':
      showToast('导出包操作菜单将在后续版本提供。');
      break;
    case 'branch':
      showToast(state.live ? '当前分支 main。当前版本展示主对话。' : '当前分支 main。原型只展示当前分支；导出时会保留完整分支结构。');
      break;
    case 'thread-earlier':
      showToast(state.live ? '更早的消息当前未展开；导出和交接仍会包含完整历史。' : '更早的消息未在原型中展开；导出和交接仍会包含完整历史。');
      break;
    case 'choose-file':
      if (state.live) {
        chooseImportPack();
        break;
      }
      showToast('前端原型未接入系统文件选择；请用下方示例会话包继续演示。', 'warn');
      break;
    case 'choose-import-pack':
      chooseImportPack();
      break;
    case 'choose-import-target':
      chooseImportTargetFolder();
      break;
    case 'security-info':
      showToast('所有写入都会先生成只读计划并自动备份；源会话不会被修改。');
      break;
    case 'diag-run':
      if (state.live) {
        runNativeRescan();
        break;
      }
      showToast('诊断完成：未发现阻断问题。');
      break;
    case 'import-json':
      showToast(state.live ? '桌面端导入计划尚未接入；CLI 支持 --json 输出。' : '已生成导入计划 JSON（原型演示）。', state.live ? 'warn' : undefined);
      break;
    default:
      break;
  }
}

/* ==========================================================================
   Event handling
   ========================================================================== */

function onClick(event) {
  const target = event.target;
  if (!(target instanceof Element)) return;

  const windowButton = target.closest('[data-window-action]');
  if (windowButton) {
    windowButton.blur();
    if (state.live && window.SessionRelayNative) {
      window.SessionRelayNative.windowAction(windowButton.dataset.windowAction)
        .catch((error) => showToast(`窗口操作失败：${error}`, 'warn'));
    } else {
      showToast('这是 UI 原型，窗口控制暂未接入。', 'warn');
    }
    return;
  }

  if (target.closest('#themeToggle')) {
    toggleTheme();
    return;
  }

  if (target.classList.contains('overlay')) {
    if (!(state.export && state.export.busy)) closeOverlay();
    return;
  }

  const closeOverlayButton = target.closest('[data-close-overlay]');
  if (closeOverlayButton) {
    event.preventDefault();
    closeOverlay();
    return;
  }

  const navButton = target.closest('[data-nav]');
  if (navButton) {
    event.preventDefault();
    navigate(navButton.dataset.nav);
    return;
  }

  const agentHostRefresh = target.closest('[data-agent-host-refresh]');
  if (agentHostRefresh) {
    if (!state.live) {
      showToast('这是 UI 演示；桌面版会重新读取本机 Agent Host。', 'warn');
      return;
    }
    loadAgentHost(true);
    return;
  }
  const agentHostToggle = target.closest('[data-agent-host-project-toggle]');
  if (agentHostToggle) {
    toggleAgentHostProject(agentHostToggle.dataset.agentHostProjectToggle);
    return;
  }
  const agentHostJump = target.closest('[data-agent-host-jump]');
  if (agentHostJump) {
    const wanted = agentHostJump.dataset.agentHostJump;
    const project = state.agentHost.projects.find((item) => agentHostProjectKey(item) === wanted)
      || state.agentHost.projects.find((item) => agentHostProjectSelector(item) === wanted);
    if (project) {
      const jumpKey = agentHostProjectKey(project);
      state.agentHost.expanded.add(jumpKey);
      navigate('agent-host');
      loadAgentHostTree(project, jumpKey);
    } else {
      navigate('agent-host');
    }
    return;
  }
  const agentHostExport = target.closest('[data-agent-host-export]');
  if (agentHostExport) {
    exportAgentHostProject(agentHostExport.dataset.agentHostExport);
    return;
  }
  const agentHostPlan = target.closest('[data-agent-host-import-plan]');
  if (agentHostPlan) {
    planAgentHostImport();
    return;
  }
  const agentHostApply = target.closest('[data-agent-host-import-apply]');
  if (agentHostApply) {
    applyAgentHostImport();
    return;
  }
  const claudeImportPlanButton = target.closest('[data-claude-import-plan]');
  if (claudeImportPlanButton) {
    planClaudeImport();
    return;
  }
  const claudeImportApplyButton = target.closest('[data-claude-import-apply]');
  if (claudeImportApplyButton) {
    applyClaudeImport();
    return;
  }

  const toolButton = target.closest('[data-toggle-tool]');
  if (toolButton) {
    const card = toolButton.closest('.tool-card');
    const output = card ? card.querySelector('.tool-output') : null;
    if (!output) return;
    const open = output.hidden;
    output.hidden = !open;
    card.classList.toggle('open', open);
    toolButton.setAttribute('aria-expanded', open ? 'true' : 'false');
    return;
  }

  const openSessionButton = target.closest('[data-open-session]');
  if (openSessionButton) {
    navigate('session', { id: openSessionButton.dataset.openSession });
    return;
  }

  const sessionRow = target.closest('[data-session-row]');
  if (sessionRow && !target.closest('input, button, a, label')) {
    navigate('session', { id: sessionRow.dataset.sessionRow });
    return;
  }

  const sourceJump = target.closest('[data-source-jump]');
  if (sourceJump) {
    state.sourceFilter = sourceJump.dataset.sourceJump;
    state.query = '';
    const search = document.getElementById('globalSearch');
    if (search) search.value = '';
    navigate('sessions');
    return;
  }

  const filterChip = target.closest('[data-filter-source]');
  if (filterChip) {
    state.sourceFilter = filterChip.dataset.filterSource;
    renderMain(true);
    return;
  }

  const clearSearch = target.closest('[data-clear-search]');
  if (clearSearch) {
    state.query = '';
    const search = document.getElementById('globalSearch');
    if (search) search.value = '';
    renderMain(true);
    return;
  }

  const exportSelected = target.closest('[data-export-selected]');
  if (exportSelected) {
    openExport([...state.selected]);
    return;
  }

  const openExportButton = target.closest('[data-open-export]');
  if (openExportButton) {
    openExport([openExportButton.dataset.openExport]);
    return;
  }

  const openHandoffButton = target.closest('[data-open-handoff]');
  if (openHandoffButton) {
    openHandoff(openHandoffButton.dataset.openHandoff, 'codex');
    return;
  }

  const copyPathButton = target.closest('[data-copy-path]');
  if (copyPathButton) {
    const session = getSession(copyPathButton.dataset.copyPath);
    if (session) copyText(session.path, '原始文件路径已复制。');
    return;
  }

  const miscAction = target.closest('[data-action]');
  if (miscAction) {
    handleMiscAction(miscAction.dataset.action);
    return;
  }

  /* Export wizard */
  const exportPurpose = target.closest('[data-export-purpose]');
  if (exportPurpose) {
    setExportPurpose(exportPurpose.dataset.exportPurpose);
    return;
  }
  const exportInclude = target.closest('[data-export-include]');
  if (exportInclude) {
    toggleExportInclude(exportInclude.dataset.exportInclude);
    return;
  }
  const exportToggle = target.closest('[data-export-toggle]');
  if (exportToggle) {
    toggleExportFlag(exportToggle.dataset.exportToggle);
    return;
  }
  const exportNext = target.closest('[data-export-next]');
  if (exportNext) {
    goExportNext();
    return;
  }
  const exportBack = target.closest('[data-export-back]');
  if (exportBack) {
    goExportBack();
    return;
  }
  const exportPackages = target.closest('[data-export-goto-packages]');
  if (exportPackages) {
    closeOverlay({ refreshMain: false });
    navigate('packages');
    return;
  }

  /* Handoff dialog */
  const handoffTarget = target.closest('[data-handoff-target]');
  if (handoffTarget) {
    setHandoffTarget(handoffTarget.dataset.handoffTarget);
    return;
  }
  const handoffScope = target.closest('[data-handoff-scope]');
  if (handoffScope) {
    setHandoffScope(handoffScope.dataset.handoffScope);
    return;
  }
  const handoffToggle = target.closest('[data-handoff-toggle]');
  if (handoffToggle) {
    toggleHandoffFlag(handoffToggle.dataset.handoffToggle);
    return;
  }
  const handoffCopy = target.closest('[data-handoff-copy]');
  if (handoffCopy) {
    const textarea = document.getElementById('handoffText');
    copyText(textarea ? textarea.value : (state.handoff ? state.handoff.text : ''), '交接内容已复制到剪贴板。');
    return;
  }
  const handoffDownload = target.closest('[data-handoff-download]');
  if (handoffDownload) {
    const handoff = state.handoff;
    const session = handoff ? getSession(handoff.sessionId) : null;
    if (!handoff || !session) return;
    const textarea = document.getElementById('handoffText');
    const targetInfo = TARGETS[handoff.target] || TARGETS.codex;
    downloadText(`${session.slug}-handoff-to-${targetInfo.id}-2026-12-25.md`, textarea ? textarea.value : handoff.text);
    return;
  }

  /* Import plan */
  const importTarget = target.closest('[data-import-target]');
  if (importTarget) {
    selectImportTarget(importTarget.dataset.importTarget);
    return;
  }
  const importMethod = target.closest('[data-import-method]');
  if (importMethod) {
    selectImportMethod(importMethod.dataset.importMethod);
    return;
  }
  const importAck = target.closest('[data-ack-import]');
  if (importAck) {
    toggleImportAck();
    return;
  }
  const importConfirm = target.closest('[data-confirm-import]');
  if (importConfirm) {
    confirmImport();
    return;
  }
  const importPlanButton = target.closest('[data-open-import-plan]');
  if (importPlanButton) {
    openImportForPackage(state.packages[0] || PACKAGES[0], 'codex');
    return;
  }
  const packageImport = target.closest('[data-package-import]');
  if (packageImport) {
    const pkg = state.packages.find((item) => item.id === packageImport.dataset.packageImport);
    if (pkg) openImportForPackage(pkg, pkg.source);
    return;
  }
  const copyImportCommand = target.closest('[data-copy-import-command]');
  if (copyImportCommand) {
    const targetInfo = TARGETS[state.importTarget];
    if (targetInfo) copyText(resumeCommand(state.importPkg, targetInfo, state.importMethod), '命令已复制。');
    return;
  }

  const taskAction = target.closest('[data-task-action]');
  if (taskAction) {
    runTaskAction(taskAction.dataset.taskAction);
    return;
  }
}

function onChange(event) {
  const target = event.target;
  if (!(target instanceof Element)) return;
  if (target.matches('[data-claude-import-force]')) {
    const flow = state.importFlow;
    flow.claudeForce = target.checked;
    flow.claudePlan = null;
    flow.claudeReceipt = null;
    flow.claudeError = null;
    flow.claudeAck = false;
    renderMain(true);
    return;
  }
  if (target.matches('[data-claude-import-ack]')) {
    state.importFlow.claudeAck = target.checked;
    renderMain(true);
    return;
  }
  if (target.matches('[data-agent-host-include-external]')) {
    state.agentHost.includeExternal = target.checked;
    renderMain(true);
    return;
  }
  if (target.matches('[data-agent-host-import-ack]')) {
    state.agentHost.importAck = target.checked;
    renderMain(true);
    return;
  }
  if (target.matches('[data-select-session]')) {
    const id = target.dataset.selectSession;
    if (target.checked) state.selected.add(id);
    else state.selected.delete(id);
    const row = target.closest('.session-row');
    if (row) row.classList.toggle('selected', target.checked);
    updateSessionsToolbar();
    return;
  }
  if (target.matches('[data-select-all]')) {
    const visible = filteredSessions();
    visible.forEach((session) => {
      if (target.checked) state.selected.add(session.id);
      else state.selected.delete(session.id);
    });
    renderMain(true);
  }
}

function onInput(event) {
  const target = event.target;
  if (!(target instanceof HTMLElement)) return;
  if (target.id === 'globalSearch') {
    state.query = target.value;
    if (state.view !== 'sessions') navigate('sessions');
    else renderMain(true);
    return;
  }
  if (target.id === 'agentHostImportPack' || target.id === 'agentHostImportTarget') {
    if (target.id === 'agentHostImportPack') state.agentHost.importPack = target.value;
    else state.agentHost.importTarget = target.value;
    state.agentHost.importPlan = null;
    state.agentHost.importPlanError = null;
    state.agentHost.importAck = false;
    document.querySelectorAll('.agent-host-report').forEach((el) => el.classList.add('is-stale'));
    document.querySelectorAll('[data-agent-host-import-apply], [data-agent-host-import-ack]').forEach((el) => { el.disabled = true; });
    return;
  }
  if (target.matches('[data-export-password]')) {
    if (!state.export) return;
    state.export.password = target.value;
    syncExportPasswordUI();
    return;
  }
  if (target.id === 'handoffText') {
    if (!state.handoff) return;
    state.handoff.text = target.value;
    updateHandoffMeta();
  }
}

function onKeyDown(event) {
  const key = event.key;
  if ((event.ctrlKey || event.metaKey) && key.toLowerCase() === 'k' && !state.overlay) {
    event.preventDefault();
    const search = document.getElementById('globalSearch');
    if (search) {
      search.focus();
      search.select();
    }
    return;
  }

  if (key === 'Escape') {
    if (state.overlay) {
      if (!(state.export && state.export.busy)) closeOverlay();
      return;
    }
    const active = document.activeElement;
    if (active && active.id === 'globalSearch' && active.value) {
      state.query = '';
      active.value = '';
      if (state.view === 'sessions') renderMain(true);
    }
    return;
  }

  if (key === 'Tab' && state.overlay) {
    const modal = document.querySelector('#overlayRoot .modal');
    if (!modal) return;
    const focusables = Array.from(modal.querySelectorAll('button:not([disabled]), [href], input:not([disabled]), textarea:not([disabled]), select:not([disabled])'))
      .filter((el) => el.offsetParent !== null);
    if (!focusables.length) return;
    const first = focusables[0];
    const last = focusables[focusables.length - 1];
    if (event.shiftKey && document.activeElement === first) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first.focus();
    }
  }
}

function bindEvents() {
  document.addEventListener('click', onClick);
  document.addEventListener('change', onChange);
  document.addEventListener('input', onInput);
  document.addEventListener('keydown', onKeyDown);
  window.addEventListener('hashchange', handleRoute);
}

function markNativeUnavailable(error) {
  state.live = true;
  state.nativeReady = true;
  state.nativeError = String(error);
  SESSIONS.length = 0;
  state.sessionTotal = 0;
  state.packages.length = 0;
  state.tasks.length = 0;
  state.importPkg = null;
  state.sourceStats = { discovered: 0, note: '本地引擎不可用' };
  state.selected.clear();
  SOURCE_ORDER.forEach((id) => {
    SOURCES[id].count = 0;
    SOURCES[id].status = 'muted';
    SOURCES[id].statusLabel = '不可用';
    SOURCES[id].note = '连接失败';
  });
  if (window.SessionRelayNative && window.SessionRelayNative.updateChrome) {
    window.SessionRelayNative.updateChrome();
  }
}

async function init() {
  initTheme();
  bindEvents();
  if (window.SessionRelayNative && window.SessionRelayNative.available) {
    try {
      await window.SessionRelayNative.bootstrap();
    } catch (error) {
      markNativeUnavailable(error);
      showToast(`本地引擎连接失败：${error}`, 'warn');
    }
  }
  await handleRoute();
}

init();
