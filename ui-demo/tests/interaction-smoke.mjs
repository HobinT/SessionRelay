import { spawn } from 'node:child_process';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, '..', '..');
const entry = process.env.DEMO_ENTRY || path.join(root, 'ui-demo', 'index.html');
const edge = process.env.EDGE_PATH || 'C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe';
const port = 9300 + Math.floor(Math.random() * 500);
const profile = path.join(os.tmpdir(), `relay-cdp-${Date.now()}`);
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

async function waitForTarget() {
  for (let i = 0; i < 80; i += 1) {
    try {
      const response = await fetch(`http://127.0.0.1:${port}/json/list`);
      const targets = await response.json();
      const page = targets.find((item) => item.type === 'page' && item.url.includes('ui-demo'));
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
    '--user-data-dir=' + profile, '--window-size=1440,1000', url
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
    if (result.exceptionDetails) {
      throw new Error(result.exceptionDetails.text || 'evaluation failed');
    }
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

  async function waitFor(expression, label, timeout = 4000) {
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
  await waitFor("document.querySelector('.app-body') !== null", 'app boot');
  await sleep(300);

  check((await evaluate("document.querySelector('h1')?.textContent"))?.includes('把上下文'), 'dashboard renders');
  check((await evaluate("document.querySelectorAll('.recent-row').length")) === 4, 'dashboard shows four recent sessions');

  /* Search and source filters */
  await click('[data-nav="sessions"]');
  await waitFor("location.hash === '#/sessions'", 'navigate to sessions');
  await sleep(250);
  check((await evaluate("document.querySelectorAll('.session-row').length")) === 7, 'sessions table renders seven demo rows');
  await click('[data-filter-source="claude"]');
  check((await evaluate("document.querySelectorAll('.session-row').length")) === 1, 'source filter narrows rows');
  await click('[data-filter-source="all"]');
  await setInput('#globalSearch', '库存同步');
  await sleep(200);
  check((await evaluate("document.querySelectorAll('.session-row').length")) === 1, 'global search narrows rows');
  await click('[data-clear-search]');
  check((await evaluate("document.querySelectorAll('.session-row').length")) === 7, 'clear search restores rows');

  /* Session detail + tool disclosure */
  await click('[data-open-session="s1"]');
  await waitFor("location.hash === '#/session/s1'", 'navigate to session');
  await sleep(250);
  check((await evaluate("document.querySelector('h1')?.textContent"))?.includes('重构库存同步任务'), 'session detail opens');
  check((await evaluate("document.querySelectorAll('.tool-card').length")) >= 4, 'tool calls render');
  const toolOpened = await evaluate(`(() => {
    const el = document.querySelector('[data-toggle-tool]');
    const card = el.closest('.tool-card');
    el.click();
    return card.classList.contains('open') && !card.querySelector('.tool-output').hidden;
  })()`);
  check(toolOpened === true, 'tool output toggles open');

  /* Shared session surfaces */
  const dedupeText = await evaluate("document.querySelector('.banner')?.textContent || ''");
  check(dedupeText.includes('跨来源已去重'), 'VS Code Claude session is deduped');

  /* Export wizard */
  await click('[data-open-export="s1"]');
  await waitFor("document.querySelector('.modal-export') !== null", 'export dialog opens');
  await click('[data-export-purpose="carry"]');
  await sleep(200);
  await click('[data-export-next]');
  await waitFor("document.querySelector('#exportPassword') !== null", 'export step 2 opens');
  check((await evaluate("document.querySelector('.modal-export [data-export-next]').disabled")) === true, 'encrypted export waits for password');
  await setInput('#exportPassword', 'relay-demo-pass');
  check((await evaluate("document.querySelector('.modal-export [data-export-next]').disabled")) === false, 'password enables next');
  await click('[data-export-next]');
  await waitFor("document.querySelector('.tree-preview') !== null", 'export step 3 opens');
  check((await evaluate("document.querySelector('.tree-preview').textContent"))?.includes('native/'), 'preflight previews package tree');
  await click('[data-export-next]');
  await waitFor("document.querySelector('.modal-export .success-page, .modal-export .success-panel') !== null", 'export completes');
  check((await evaluate("document.querySelector('.modal-export .success-panel h1')?.textContent"))?.includes('导出包已生成'), 'export success appears');
  await sleep(100);
  check((await evaluate("document.querySelector('[data-count=\"packages\"]')?.textContent")) === '4', 'new package updates nav count');
  await click('[data-export-goto-packages]');
  await waitFor("location.hash === '#/packages'", 'navigate to packages');
  await sleep(250);
  check((await evaluate("document.querySelectorAll('.pack-card').length")) === 4, 'exported package appears in library');

  /* Handoff */
  await click('[data-nav="sessions"]');
  await waitFor("location.hash === '#/sessions'", 'return to sessions');
  await sleep(200);
  await click('[data-open-session="s1"]');
  await waitFor("location.hash === '#/session/s1'", 'back to session');
  await sleep(200);
  await click('[data-open-handoff="s1"]');
  await waitFor("document.querySelector('.modal-handoff') !== null", 'handoff dialog opens');
  const briefLength = await evaluate("document.querySelector('#handoffText').value.length");
  await click('[data-handoff-scope="full"]');
  await sleep(200);
  const fullLength = await evaluate("document.querySelector('#handoffText').value.length");
  check(fullLength > briefLength, 'full transcript produces more handoff text');
  await click('[data-handoff-target="dsh"]');
  await sleep(200);
  check((await evaluate("document.querySelector('#handoffMetaText').textContent"))?.includes('DeepSeek Harness'), 'handoff target updates meta');
  await click('.modal-handoff .modal-close');
  await waitFor("document.querySelector('#overlayRoot').innerHTML === ''", 'handoff dialog closes');

  /* Import plan: L2 default, L0 switch, ack gate, success */
  await click('[data-nav="imports"]');
  await waitFor("location.hash === '#/imports'", 'navigate to imports');
  await sleep(200);
  await click('[data-open-import-plan]');
  await waitFor("location.hash === '#/import-plan'", 'import plan opens');
  await sleep(250);
  check((await evaluate("document.querySelector('.method-option.selected .method-title')?.textContent.includes('新建交接会话')")) === true, 'import plan defaults to L2');
  check((await evaluate("document.querySelector('[data-confirm-import]').disabled")) === true, 'import confirm is gated');
  await click('[data-import-target="claude"]');
  await sleep(200);
  check((await evaluate("document.querySelector('.method-option.selected .method-title')?.textContent.includes('原样恢复')")) === true, 'same-source target selects L0');
  await click('[data-ack-import]');
  await sleep(200);
  check((await evaluate("document.querySelector('[data-confirm-import]').disabled")) === false, 'acknowledgement enables confirm');
  await click('[data-confirm-import]');
  await waitFor("document.querySelector('.success-panel h1') !== null", 'import success appears', 5000);
  check((await evaluate("document.querySelector('.success-panel h1')?.textContent"))?.includes('已原样恢复'), 'L0 success copy');
  check((await evaluate("document.querySelector('[data-count=\"tasks\"]')?.textContent")) === '0', 'completed import clears waiting count');

  /* VS Code Agent Host demo */
  await click('.nav-item[data-nav="packages"]');
  await waitFor("location.hash === '#/packages'", 'navigate to packages');
  await sleep(200);
  await click('#main [data-nav="agent-host"]');
  await waitFor("location.hash === '#/agent-host'", 'navigate to agent host');
  await waitFor("document.querySelectorAll('.agent-host-project').length === 1", 'agent host project renders');
  check((await evaluate("document.querySelector('h1')?.textContent"))?.includes('Agent Host'), 'agent host page title renders');
  check((await evaluate("document.querySelectorAll('.agent-host-session').length")) === 0, 'agent host tree starts collapsed');
  await click('[data-agent-host-project-toggle="0"]');
  await waitFor("document.querySelectorAll('.agent-host-session').length === 2", 'agent host tree expands');
  check((await evaluate("document.querySelectorAll('.agent-host-chat').length")) === 4, 'agent host shows default and peer chats');
  check((await evaluate("document.querySelector('#agentHostImportPack') === null && document.querySelector('#agentHostImportTarget') === null")) === true, 'agent host import form is not duplicated on the export page');

  /* Theme */
  const beforeTheme = await evaluate("document.documentElement.dataset.theme");
  await click('#themeToggle');
  const afterTheme = await evaluate("document.documentElement.dataset.theme");
  check(beforeTheme !== afterTheme, 'theme toggle changes theme');

  check(browserErrors.length === 0, 'browser reported no script errors');
  if (browserErrors.length) console.log('Browser errors:', browserErrors);

  await send('Browser.close').catch(() => {});
  await sleep(300);
} catch (error) {
  console.error('SMOKE TEST ERROR:', error.message);
  failures.push(error.message);
} finally {
  if (browser && !browser.killed) {
    try { browser.kill(); } catch (error) { /* ignore */ }
  }
  try { await fs.rm(profile, { recursive: true, force: true }); } catch (error) { /* ignore */ }
}

if (failures.length) {
  console.error(`\n${failures.length} check(s) failed.`);
  process.exit(1);
} else {
  console.log('\nAll interaction checks passed.');
}
