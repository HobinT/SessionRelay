'use strict';

/* ==========================================================================
   Export wizard
   ========================================================================== */

function exportWizardSteps(step) {
  const labels = ['范围', '安全', '预检', '完成'];
  return `<div class="wizard-steps">${labels.map((label, index) => {
    const n = index + 1;
    const done = n < step;
    const active = n === step;
    return `<div class="wizard-step ${done ? 'done' : ''} ${active ? 'active' : ''}">
      <span class="num">${done ? icon('check') : n}</span>${esc(label)}
    </div>${n < labels.length ? '<span class="wizard-sep"></span>' : ''}`;
  }).join('')}</div>`;
}

function switchButton(kind, on, attrs) {
  return `<button class="switch ${on ? 'on' : ''}" type="button" role="switch" aria-checked="${on ? 'true' : 'false'}" ${attrs}> </button>`;
}

function renderExportStep1(exp, sessions) {
  const live = state.live;
  const purposes = ['backup', 'carry', 'share'].map((purpose) => {
    const meta = exportPurposeMeta(purpose);
    const selected = exp.purpose === purpose;
    const disabled = live && purpose !== 'backup';
    return `<button class="option-card ${selected ? 'selected' : ''}" type="button" data-export-purpose="${purpose}" ${disabled ? 'disabled title="当前桌面版本仅支持本机备份"' : ''}>
      <span class="option-tick">${icon('check')}</span>
      <span class="option-icon">${icon(meta.icon)}</span>
      <span class="option-title">${esc(meta.label)}</span>
      <span class="option-desc">${esc(meta.desc)}</span>
    </button>`;
  }).join('');
  const totalAttachments = sessions.reduce((n, s) => n + (s.attachments || 0), 0);
  const totalSubagents = sessions.reduce((n, s) => n + (s.subagents || 0), 0);
  const totalSize = sessions.reduce((n, s) => n + (s.sizeMB || 0), 0);
  return `
    <div class="export-selection">
      ${sessions.map((s) => `<span class="pill plain">${esc(s.title)}</span>`).join('')}
      <span class="selected-summary">${sessions.length} 个会话 · 约 ${formatMB(totalSize)}</span>
    </div>
    ${live ? `<div class="callout info">${icon('info')}<div><strong>当前离线桌面版导出未加密的原生包。</strong> 加密携带、脱敏与对外分享将在后续版本接入；本机备份只保留当前会话。</div></div>` : ''}
    <div class="export-section">
      <div class="export-section-title">这个包用来做什么</div>
      <div class="purpose-grid">${purposes}</div>
    </div>
    <div class="export-section">
      <div class="export-section-title">包含内容</div>
      <div class="setting-list">
        <div class="setting-row">
          <div class="setting-copy"><strong>包含子 Agent</strong><span>${live ? '当前版本总是包含适配器捕获的原生子 Agent 日志' : (totalSubagents ? `${totalSubagents} 个子 Agent 日志` : '当前会话没有子 Agent')}</span></div>
          ${switchButton('includeSubagents', exp.includeSubagents, `data-export-include="includeSubagents" ${!live && totalSubagents ? '' : 'disabled'}`)}
        </div>
        <div class="setting-row">
          <div class="setting-copy"><strong>包含附件</strong><span>${live ? '当前版本总是保留原生文件中的内联附件' : (totalAttachments ? `${totalAttachments} 个附件，随包保存` : '当前会话没有附件')}</span></div>
          ${switchButton('includeAttachments', exp.includeAttachments, `data-export-include="includeAttachments" ${!live && totalAttachments ? '' : 'disabled'}`)}
        </div>
      </div>
    </div>
    ${live ? `
      <div class="callout warn">${icon('alert')}<div><strong>本版本尚未启用导出密钥扫描。</strong> 原生快照可能包含会话中的密钥、文件内容和私有路径；请只保存在可信的本机位置。</div></div>` : (exp.purpose === 'share' ? `
      <div class="callout info">${icon('info')}<div><strong>分享包不包含原生快照。</strong> 它只带规范化内容和交接上下文，无法再无损恢复成原 Agent 会话。</div></div>` : `
      <div class="callout info">${icon('info')}<div><strong>原生快照会完整保留。</strong> 导出包可能包含会话中的密钥、文件内容和私有路径，请妥善保管或启用加密。</div></div>`)}`;
}

function renderExportStep2(exp, sessions) {
  if (state.live) {
    return `
      <div class="callout warn">${icon('alert')}<div><strong>当前桌面版本未启用敏感信息扫描、脱敏与口令加密。</strong> 预检会列出实际写入内容；请把导出包保存在可信的本机位置。</div></div>
      <div class="export-section" style="margin-top:14px">
        <div class="export-section-title">安全选项（接入中）</div>
        <div class="setting-list">
          <div class="setting-row">
            <div class="setting-copy"><strong>导出时脱敏</strong><span>后续版本接入；当前不会替换会话文本。</span></div>
            ${switchButton('redact', false, 'disabled')}
          </div>
          <div class="setting-row">
            <div class="setting-copy"><strong>口令加密</strong><span>后续版本接入；当前导出包未加密。</span></div>
            ${switchButton('encrypt', false, 'disabled')}
          </div>
        </div>
      </div>
      <div class="callout info" style="margin-top:14px">${icon('info')}<div>加密携带与对外分享的完整界面将在后续版本接入。当前仅提供本机备份。</div></div>
    `;
  }
  const secrets = sessions.reduce((n, s) => n + (s.secrets || 0), 0);
  const canRedact = exp.purpose === 'share';
  return `
    ${secrets > 0 ? `
      <div class="callout warn">${icon('alert')}<div><strong>发现 ${secrets} 处疑似密钥。</strong> 本机备份或加密携带会保留这些内容；对外分享建议脱敏。</div></div>
      <div class="secret-list">
        <div class="secret-item">${icon('key')}<span>API Key</span><code>sk-••••••••••••</code><span class="secret-where">工具输出</span></div>
        <div class="secret-item">${icon('key')}<span>环境变量</span><code>GITHUB_TOKEN=••••</code><span class="secret-where">终端输出</span></div>
      </div>` : `
      <div class="callout ok">${icon('check-circle')}<div><strong>未发现明显的 API Key 或私钥。</strong> 会话仍可能包含敏感文本，请按需加密。</div></div>`}

    <div class="export-section" style="margin-top:14px">
      <div class="export-section-title">安全选项</div>
      <div class="setting-list">
        <div class="setting-row">
          <div class="setting-copy"><strong>导出时脱敏</strong><span>${canRedact ? '将疑似密钥替换为 [REDACTED]；仅分享模式可用。' : '仅“对外分享”模式可用；原生备份会保留原文。'}</span></div>
          ${switchButton('redact', exp.redact, `data-export-toggle="redact" ${canRedact ? '' : 'disabled'}`)}
        </div>
        <div class="setting-row">
          <div class="setting-copy"><strong>口令加密</strong><span>用 age 对整包加密；需要时再输入口令。</span></div>
          ${switchButton('encrypt', exp.encrypt, 'data-export-toggle="encrypt"')}
        </div>
      </div>
    </div>

    ${exp.encrypt ? `
      <div class="export-section">
        <div class="export-section-title">加密口令</div>
        <input id="exportPassword" class="text-input" type="password" data-export-password value="${esc(exp.password)}" placeholder="至少 8 位字符" autocomplete="new-password">
        <div class="input-hint">${exp.password.length > 0 && exp.password.length < 8 ? `还差 ${8 - exp.password.length} 位。` : '口令不会被保存；丢失后无法恢复此包。'}</div>
      </div>` : ''}

    ${exp.purpose === 'share' ? `
      <div class="callout info" style="margin-top:14px">${icon('info')}<div>分享包不包含 native/ 原始快照、原始索引和可恢复的会话 ID。</div></div>` : ''}
  `;
}

function renderNativeExportStep3(exp, sessions) {
  const first = sessions[0];
  const name = exportFileName(exp);
  const totalAttachments = sessions.reduce((n, s) => n + (s.attachments || 0), 0);
  const totalSubagents = sessions.reduce((n, s) => n + (s.subagents || 0), 0);
  const nativeFiles = 1 + totalSubagents;
  const size = formatMB(exportSizeMB(exp));
  const tree = [
    name,
    '├─ manifest.json',
    '├─ canonical/',
    `│  └─ 0-${first ? first.nativeId : 'session'}.json`,
    '└─ native/',
    `   └─ 0/  ${nativeFiles} 个原生文件`
  ].join('\n');
  return `
    <div class="metric-grid">
      <div class="metric"><div class="metric-label">会话</div><div class="metric-value">${sessions.length}<small> 个</small></div></div>
      <div class="metric"><div class="metric-label">文件</div><div class="metric-value">${3 + totalSubagents}<small> 个</small></div></div>
      <div class="metric"><div class="metric-label">预计体积</div><div class="metric-value">${esc(size)}</div></div>
    </div>
    <div class="export-section-title">包结构预览</div>
    <pre class="tree-preview">${esc(tree)}</pre>
    <div class="loss-box">
      <ul class="loss-list">
        <li class="loss-item ok">${icon('check-circle')}<span><strong>包含原生快照</strong><span class="loss-sub">，可用于 Claude Code 同源恢复。</span></span></li>
        <li class="loss-item ok">${icon('check-circle')}<span>保留原始会话 ID、工作目录与清单校验和。</span></li>
        <li class="loss-item info">${icon('unlock')}<span>未加密；任何拿到文件的人都能读取其中内容。</span></li>
        <li class="loss-item">${icon('alert')}<span><strong>未启用敏感信息扫描。</strong><span class="loss-sub">当前版本不会识别或替换密钥。</span></span></li>
        ${totalSubagents > 0 ? `<li class="loss-item info">${icon('layers')}<span>包含 ${totalSubagents} 个子 Agent 原生日志。</span></li>` : ''}
        ${totalAttachments > 0 ? `<li class="loss-item info">${icon('file')}<span>${totalAttachments} 个附件以内联形式保留在原生转录中，不单独拆文件。</span></li>` : ''}
      </ul>
    </div>
  `;
}

function renderExportStep3(exp, sessions) {
  if (state.live) return renderNativeExportStep3(exp, sessions);
  const meta = exportPurposeMeta(exp.purpose);
  const totalAttachments = sessions.reduce((n, s) => n + (s.attachments || 0), 0);
  const totalSubagents = sessions.reduce((n, s) => n + (s.subagents || 0), 0);
  const secrets = sessions.reduce((n, s) => n + (s.secrets || 0), 0);
  const name = exportFileName(exp);
  const fileCount = exportFileCount(exp);
  const size = formatMB(exportSizeMB(exp));
  const includeNative = meta.native;
  const tree = [
    name,
    '├─ manifest.json',
    '├─ canonical/',
    '│  ├─ meta.json',
    '│  └─ nodes.jsonl',
    `├─ blobs/                       ${exp.includeAttachments && totalAttachments ? `${totalAttachments} 个附件` : '不包含'}`,
    `├─ native/                      ${includeNative ? '原生快照' : '不包含'}`,
    '├─ reports/',
    '│  ├─ loss.json',
    '│  └─ redaction.json',
    '└─ README.md'
  ].join('\n');
  return `
    <div class="metric-grid">
      <div class="metric"><div class="metric-label">会话</div><div class="metric-value">${sessions.length}<small> 个</small></div></div>
      <div class="metric"><div class="metric-label">文件</div><div class="metric-value">${fileCount}<small> 个</small></div></div>
      <div class="metric"><div class="metric-label">预计体积</div><div class="metric-value">${esc(size)}</div></div>
    </div>
    <div class="export-section-title">包结构预览</div>
    <pre class="tree-preview">${esc(tree)}</pre>
    <div class="loss-box">
      <ul class="loss-list">
        ${exp.purpose === 'share'
          ? `<li class="loss-item">${icon('alert')}<span><strong>不包含原生快照</strong><span class="loss-sub">，无法无损恢复为 ${esc(SOURCES[sessions[0].source].name)} 会话。</span></span></li>`
          : `<li class="loss-item ok">${icon('check-circle')}<span><strong>包含原生快照</strong><span class="loss-sub">，可用于同源原样恢复。</span></span></li>`}
        ${exp.encrypt
          ? `<li class="loss-item ok">${icon('lock')}<span>整包使用 age 加密；口令丢失后无法恢复。</span></li>`
          : `<li class="loss-item info">${icon('unlock')}<span>未加密，任何拿到文件的人都能读取其中内容。</span></li>`}
        ${secrets > 0
          ? (exp.redact
            ? `<li class="loss-item info">${icon('eraser')}<span>${secrets} 处疑似密钥将替换为 [REDACTED]。</span></li>`
            : `<li class="loss-item"><span>${icon('alert')}</span><span>${secrets} 处疑似密钥将原样保留；请确认接收方可信。</span></li>`)
          : `<li class="loss-item ok">${icon('check-circle')}<span>未发现明显密钥。</span></li>`}
        ${totalSubagents > 0 && exp.includeSubagents ? `<li class="loss-item info">${icon('layers')}<span>包含 ${totalSubagents} 个子 Agent 日志。</span></li>` : ''}
        ${totalAttachments > 0 && exp.includeAttachments ? `<li class="loss-item info">${icon('file')}<span>包含 ${totalAttachments} 个附件。</span></li>` : ''}
      </ul>
    </div>
  `;
}

function renderExportDone(exp) {
  const meta = exportPurposeMeta(exp.purpose);
  const saved = exp.savedPackage || {};
  const name = saved.name || exportFileName(exp);
  const size = saved.size || formatMB(exportSizeMB(exp));
  return `
    <div class="success-wrap">
      <div class="success-panel">
        <div class="success-icon">${icon('check-circle')}</div>
        <div class="eyebrow"><span class="dot"></span>Export ready</div>
        <h1>${exp.purpose === 'share' ? '分享包已生成' : '导出包已生成'}</h1>
        <p class="success-sub">${exp.purpose === 'share' ? '它已加入本机导出包列表，可以发送给他人，但不能无损回导。' : '它已加入本机导出包列表，可用于换机备份或原样恢复。'}</p>
        <div class="result-grid">
          <div class="result-cell"><div class="result-label">文件</div><div class="result-value mono">${esc(name)}</div></div>
          <div class="result-cell"><div class="result-label">大小</div><div class="result-value">${esc(size)}</div></div>
          <div class="result-cell"><div class="result-label">方式</div><div class="result-value">${esc(meta.label)}</div></div>
          <div class="result-cell"><div class="result-label">加密</div><div class="result-value">${exp.encrypt ? 'age 口令加密' : '未加密'}</div></div>
          ${saved.path ? `<div class="result-cell" style="grid-column:1/-1"><div class="result-label">保存位置</div><div class="result-value mono">${esc(saved.path)}</div></div>` : ''}
        </div>
      </div>
    </div>`;
}

function renderExportModal() {
  const exp = state.export;
  if (!exp) return '';
  const sessions = getExportSessions(exp);
  if (!sessions.length) return '';
  const step = exp.step;
  const busy = exp.busy;
  const subtitles = {
    1: '先选择包的用途和包含内容。',
    2: state.live ? '当前桌面版本未提供加密或脱敏选项，请继续到预检。' : '检查敏感信息，并决定是否脱敏或加密。',
    3: '确认文件清单与限制，然后开始导出。',
    4: '包已经生成并加入本机导出包列表。'
  };
  let body = '';
  let footLeft = '';
  let footRight = '';

  if (step === 1) {
    body = renderExportStep1(exp, sessions);
    footLeft = '本机处理 · 无账号 · 无上传';
    footRight = `<button class="btn btn-ghost" type="button" data-close-overlay>取消</button>
      <button class="btn btn-primary" type="button" data-export-next>${icon('arrow-right')}${state.live ? '下一步：安全说明' : '下一步：安全检查'}</button>`;
  } else if (step === 2) {
    body = renderExportStep2(exp, sessions);
    const needPassword = exp.encrypt && exp.password.length < 8;
    footLeft = needPassword ? '请输入至少 8 位口令后继续' : '本机处理 · 无账号 · 无上传';
    footRight = `<button class="btn btn-ghost" type="button" data-export-back>${icon('arrow-left')}上一步</button>
      <button class="btn btn-primary" type="button" data-export-next ${needPassword || busy ? 'disabled' : ''}>${icon('arrow-right')}下一步：预检</button>`;
  } else if (step === 3) {
    body = renderExportStep3(exp, sessions);
    footLeft = busy ? '正在写入临时文件并计算校验和…' : '尚未生成文件 · 点击开始后写入';
    footRight = `<button class="btn btn-ghost" type="button" data-export-back ${busy ? 'disabled' : ''}>${icon('arrow-left')}上一步</button>
      <button class="btn btn-primary" type="button" data-export-next ${busy ? 'disabled' : ''}>${busy ? '<span class="spinner"></span>生成中…' : `${icon('download')}开始导出`}</button>`;
  } else {
    body = renderExportDone(exp);
    footLeft = '已加入导出包 · 校验和已记录';
    footRight = `<button class="btn btn-secondary" type="button" data-close-overlay>完成</button>
      <button class="btn btn-primary" type="button" data-export-goto-packages>${icon('package')}查看导出包</button>`;
  }

  return `
    <div class="overlay" role="presentation">
      <div class="modal modal-export" role="dialog" aria-modal="true" aria-labelledby="exportTitle">
        <div class="modal-head">
          <div class="modal-heading">
            <div class="modal-title" id="exportTitle">导出会话</div>
            <div class="modal-sub" id="exportSub">${esc(subtitles[step])}</div>
          </div>
          <button class="modal-close" type="button" data-close-overlay aria-label="关闭导出窗口" ${busy ? 'disabled' : ''}>${icon('x')}</button>
        </div>
        <div class="modal-body" id="exportBody">
          ${exportWizardSteps(step)}
          ${body}
        </div>
        <div class="modal-foot">
          <span class="foot-left">${esc(footLeft)}</span>
          <div class="foot-right">${footRight}</div>
        </div>
      </div>
    </div>`;
}

/* ==========================================================================
   Handoff dialog
   ========================================================================== */

function renderHandoffModal() {
  const handoff = state.handoff;
  if (!handoff) return '';
  const session = getSession(handoff.sessionId);
  if (!session) return '';
  const target = TARGETS[handoff.target] || TARGETS.codex;
  const text = handoff.text == null ? buildHandoffText(session, handoff) : handoff.text;
  const targets = TARGET_ORDER.map((id) => {
    const t = TARGETS[id];
    return `<button class="chip ${handoff.target === id ? 'active' : ''}" type="button" data-handoff-target="${id}" style="--src:${t.color}">
      <span class="src-dot">${esc(t.short)}</span>${esc(t.name)}
    </button>`;
  }).join('');
  const scopes = `<div class="seg" role="group" aria-label="交接范围">
    <button class="seg-btn ${handoff.scope === 'brief' ? 'active' : ''}" type="button" data-handoff-scope="brief">摘要 + 关键轮次</button>
    <button class="seg-btn ${handoff.scope === 'full' ? 'active' : ''}" type="button" data-handoff-scope="full">完整转录</button>
  </div>`;
  const toggle = (key, label) => `<button class="handoff-toggle" type="button" data-handoff-toggle="${key}">
    <span class="switch ${handoff[key] ? 'on' : ''}" role="switch" aria-checked="${handoff[key] ? 'true' : 'false'}"></span>${label}
  </button>`;

  return `
    <div class="overlay" role="presentation">
      <div class="modal modal-handoff" role="dialog" aria-modal="true" aria-labelledby="handoffTitle">
        <div class="modal-head">
          <div class="modal-heading">
            <div class="modal-title" id="handoffTitle">交接给另一个 Agent</div>
            <div class="modal-sub">生成一段可审阅的上下文，带到新的目标会话；不会修改源会话。</div>
          </div>
          <button class="modal-close" type="button" data-close-overlay aria-label="关闭交接窗口">${icon('x')}</button>
        </div>
        <div class="modal-body">
          <div class="export-selection">
            ${sourceBadge(session.source)}
            <span class="pill plain">${esc(session.title)}</span>
            <span class="selected-summary">${esc(session.workspace)}</span>
          </div>

          <div class="handoff-targets">
            <div class="export-section-title">目标 Agent</div>
            <div class="chips">${targets}</div>
          </div>

          <div class="handoff-controls">
            <div class="handoff-field">
              <div class="field-label">交接范围</div>
              ${scopes}
            </div>
            <div class="handoff-field">
              <div class="field-label">带入内容</div>
              <div class="handoff-toggles">
                ${toggle('includeTools', '包含工具调用摘要')}
                ${toggle('stripToolOutputs', '剥离工具输出')}
              </div>
            </div>
          </div>

          <textarea id="handoffText" class="handoff-textarea" spellcheck="false" aria-label="交接内容预览">${esc(text)}</textarea>
          <div class="handoff-meta">
            <span>可直接在上方编辑；复制时以文本内容为准。</span>
            <span id="handoffMetaText">约 ${formatChars(text.length)} 字符 · 目标：${esc(target.name)}</span>
          </div>
        </div>
        <div class="modal-foot">
          <span class="foot-left">这是交接内容，不会自动写入目标会话。</span>
          <div class="foot-right">
            <button class="btn btn-ghost" type="button" data-close-overlay>取消</button>
            <button class="btn btn-secondary" type="button" data-handoff-download>${icon('download')}下载 .md</button>
            <button class="btn btn-primary" type="button" data-handoff-copy>${icon('copy')}复制交接内容</button>
          </div>
        </div>
      </div>
    </div>`;
}
