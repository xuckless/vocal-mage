// Serves the package, the test clips and, from VOCAL_MAGE_MIRROR, a model mirror over localhost.
import { createReadStream } from 'node:fs';
import { stat } from 'node:fs/promises';
import { createServer } from 'node:http';
import { extname, join, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

const web = fileURLToPath(new URL('..', import.meta.url));
const roots = {
  '/mirror/': process.env.VOCAL_MAGE_MIRROR,
  '/clips/': join(web, '../../crates/vocal-mage/tests/data'),
  '/': web,
};
const types = {
  '.html': 'text/html',
  '.js': 'text/javascript',
  '.json': 'application/json',
  '.wasm': 'application/wasm',
};
const port = Number(process.env.PORT ?? 4173);

createServer(async (request, response) => {
  const path = decodeURIComponent(new URL(request.url, 'http://localhost').pathname);
  if (path === '/') return response.writeHead(200, { 'content-type': 'text/html' }).end('<!doctype html>');
  const [prefix, root] = Object.entries(roots).find(([p]) => path.startsWith(p));
  const file = root && resolve(root, path.slice(prefix.length) + (path.endsWith('/') ? 'index.html' : ''));
  const inside = file?.startsWith(resolve(root) + sep);
  if (!inside || !(await stat(file).catch(() => null))?.isFile()) return response.writeHead(404).end();
  response.writeHead(200, { 'content-type': types[extname(file)] ?? 'application/octet-stream' });
  createReadStream(file).pipe(response);
}).listen(port, 'localhost');
