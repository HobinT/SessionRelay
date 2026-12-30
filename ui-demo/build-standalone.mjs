import fs from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const read = (name) => fs.readFile(path.join(here, name), 'utf8');

const [template, css, dataJs, viewsJs, dialogsJs, nativeBridgeJs, appJs] = await Promise.all([
  read('index.html'),
  read('styles.css'),
  read('data.js'),
  read('views.js'),
  read('dialogs.js'),
  read('native-bridge.js'),
  read('app.js')
]);

const js = [dataJs, viewsJs, dialogsJs, nativeBridgeJs, appJs].join('\n\n');
if (js.includes('</script>')) {
  throw new Error('JavaScript contains a closing script tag; cannot inline safely.');
}

let html = template.replace(
  '  <link rel="stylesheet" href="styles.css">',
  `  <style>\n${css}\n  </style>`
);

const scriptBlock = `  <script src="data.js"></script>\n  <script src="views.js"></script>\n  <script src="dialogs.js"></script>\n  <script src="native-bridge.js"></script>\n  <script src="app.js"></script>`;
if (!html.includes(scriptBlock)) {
  throw new Error('Could not find the expected script block in index.html.');
}
html = html.replace(scriptBlock, `  <script>\n${js}\n  </script>`);
html = html.replace('<title>SessionRelay · Agent 会话导入导出与接力</title>', '<title>SessionRelay · UI Demo</title>');

const out = path.join(here, 'SessionRelay-UI-Demo.html');
await fs.writeFile(out, html, 'utf8');
const stat = await fs.stat(out);
console.log(`Built ${out} (${stat.size} bytes)`);
