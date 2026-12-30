import { spawn } from 'node:child_process';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, '..', '..');
const entry = process.env.DEMO_ENTRY || path.join(root, 'ui-demo', 'index.html');
const edge = process.env.EDGE_PATH || 'C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe';
const port = 9800 + Math.floor(Math.random() * 300);
const profile = path.join(os.tmpdir(), `relay-layout-${Date.now()}`);
const url = pathToFileURL(entry).href;
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const failures = [];
const browserErrors = [];

function check(condition, label) {
  console.log(`${condition ? 'PASS' : 'FAIL'}  ${label}`);
  if (!condition) failures.push(label);
}

async function waitForTarget() {
  for (let i = 0; i < 80; i += 1) {
    try {
      const response = await fetch(`http://127.0.0.1:${port}/json/list`);
      const targets = await response.json();
      const page = targets.find((item) => item.type === 'page' && item.url.includes('ui-demo'));
      if (page) return page;
    } catch (error) { /* starting */ }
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
      browserErrors.push(message.params.exceptionDetails?.text || 'unknown exception');
    }
    if (message.method === 'Log.entryAdded' && message.params.entry?.level === 'error') {
      browserErrors.push(message.params.entry.text);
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
    const result = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
    if (result.exceptionDetails) throw new Error(result.exceptionDetails.text || 'evaluation failed');
    return result.result?.value;
  }

  async function setViewport(width, height) {
    await send('Emulation.setDeviceMetricsOverride', {
      width, height, deviceScaleFactor: 1, mobile: false
    });
    await sleep(120);
  }

  async function go(hash) {
    await evaluate(`location.hash = ${JSON.stringify(hash)}`);
    await sleep(170);
  }

  async function overflowAt(hash) {
    await go(hash);
    return evaluate(`(() => {
      const main = document.querySelector('.main');
      return {
        doc: document.documentElement.scrollWidth - innerWidth,
        body: document.body.scrollWidth - innerWidth,
        main: main ? main.scrollWidth - main.clientWidth : 0
      };
    })()`);
  }

  await send('Runtime.enable');
  await send('Page.enable');
  await send('Log.enable');
  await sleep(400);

  const sizes = [
    [1440, 900], [1280, 800], [1180, 760], [1024, 700], [900, 700], [760, 640]
  ];
  const routes = ['#/dashboard', '#/sessions', '#/session/s1', '#/imports', '#/import-plan', '#/packages', '#/tasks', '#/agent-host', '#/diagnostics'];

  for (const [width, height] of sizes) {
    await setViewport(width, height);
    for (const route of routes) {
      const overflow = await overflowAt(route);
      check(
        overflow.doc <= 1 && overflow.body <= 1 && overflow.main <= 1,
        `no horizontal overflow at ${width}x${height} ${route} (${JSON.stringify(overflow)})`
      );
    }
  }

  await setViewport(1280, 800);
  await go('#/dashboard');
  const tracksAt1280 = await evaluate(`getComputedStyle(document.querySelector('.content-grid')).gridTemplateColumns.split(' ').length`);
  check(tracksAt1280 === 2, '1280px dashboard keeps a two-column layout');

  await setViewport(1180, 760);
  await go('#/dashboard');
  const tracksAt1180 = await evaluate(`getComputedStyle(document.querySelector('.content-grid')).gridTemplateColumns.split(' ').length`);
  const navAt1180 = await evaluate(`getComputedStyle(document.querySelector('.nav-label')).display`);
  check(tracksAt1180 === 1, '1180px dashboard stacks its context rail');
  check(navAt1180 !== 'none', '1180px sidebar keeps its labels');

  await setViewport(1024, 700);
  await go('#/dashboard');
  const navAt1024 = await evaluate(`getComputedStyle(document.querySelector('.nav-label')).display`);
  check(navAt1024 === 'none', '1024px sidebar collapses to icons');

  await setViewport(760, 640);
  await go('#/dashboard');
  const statColumnsAt760 = await evaluate(`getComputedStyle(document.querySelector('.stats')).gridTemplateColumns.split(' ').length`);
  check(statColumnsAt760 === 3, '760px dashboard still fits three stat cards');

  /* Long real-world titles must truncate, not paint over the badge/time column. */
  await setViewport(1280, 800);
  await go('#/dashboard');
  const longTitleLayout = await evaluate(`(() => {
    const row = document.querySelector('.recent-row');
    const main = row.querySelector('.recent-main');
    const title = row.querySelector('.recent-title');
    const right = row.querySelector('.recent-right');
    title.textContent = '是否可以从检测数报告中整理一份JAVA端件号名义值公差的导入基础模板Excel我发给客户确认，并从里面整理每个件号的巡检记录与装配关系，最后输出可执行的导入模板';
    title.scrollWidth;
    const titleRect = title.getBoundingClientRect();
    const mainRect = main.getBoundingClientRect();
    const rightRect = right.getBoundingClientRect();
    return {
      display: getComputedStyle(title).display,
      titleRight: titleRect.right,
      mainRight: mainRect.right,
      rightLeft: rightRect.left,
      titleWidth: titleRect.width,
      mainWidth: mainRect.width,
      clipped: title.scrollWidth > title.clientWidth
    };
  })()`);
  check(longTitleLayout.display === 'block', 'recent title is a block so text-overflow applies');
  check(longTitleLayout.titleWidth <= longTitleLayout.mainWidth + 1, 'long recent title stays inside its column');
  check(longTitleLayout.titleRight <= longTitleLayout.rightLeft + 1, 'long recent title does not overlap source badge/time');
  check(longTitleLayout.clipped === true, 'long recent title is clipped with ellipsis');

  /* Dialog bounds at compact sizes */
  for (const [width, height] of [[1024, 700], [760, 640]]) {
    await setViewport(width, height);
    await go('#/session/s1?export=1');
    const bounds = await evaluate(`(() => {
      const modal = document.querySelector('.modal');
      if (!modal) return null;
      const rect = modal.getBoundingClientRect();
      const body = modal.querySelector('.modal-body');
      const foot = modal.querySelector('.modal-foot');
      return {
        top: rect.top, left: rect.left, right: rect.right, bottom: rect.bottom,
        innerWidth, innerHeight,
        bodyScrolls: body ? body.scrollHeight > body.clientHeight + 1 : false,
        footVisible: foot ? foot.getBoundingClientRect().bottom <= innerHeight + 1 : false
      };
    })()`);
    check(bounds !== null, `export dialog exists at ${width}x${height}`);
    if (bounds) {
      check(bounds.left >= 0 && bounds.right <= bounds.innerWidth + 1, `export dialog fits width at ${width}x${height}`);
      check(bounds.top >= 0 && bounds.bottom <= bounds.innerHeight + 1, `export dialog fits height at ${width}x${height}`);
      check(bounds.footVisible === true, `export dialog keeps footer visible at ${width}x${height}`);
    }
  }

  check(browserErrors.length === 0, 'browser reported no script errors');
  if (browserErrors.length) console.log(browserErrors);

  await send('Browser.close').catch(() => {});
  await sleep(300);
} catch (error) {
  console.error('LAYOUT TEST ERROR:', error.message);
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
  console.log('\nAll adaptive layout checks passed.');
}
