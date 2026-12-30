import fs from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, '..');
const source = path.join(root, 'ui-demo');
const target = path.join(root, 'dist');

const files = ['index.html', 'styles.css', 'data.js', 'views.js', 'dialogs.js', 'app.js', 'native-bridge.js'];

await fs.rm(target, { recursive: true, force: true });
await fs.mkdir(target, { recursive: true });

for (const file of files) {
  const input = path.join(source, file);
  try {
    await fs.copyFile(input, path.join(target, file));
  } catch (error) {
    if (file === 'native-bridge.js' && error.code === 'ENOENT') continue;
    throw error;
  }
}

console.log(`UI copied to ${path.relative(root, target)}`);
