const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs/promises');
const path = require('node:path');
const os = require('node:os');
const { discover, inventory } = require('../../vscode/workspace');

test('discover individual checkouts, parents and multi-root workspaces', async t => {
  const temp = await fs.mkdtemp(path.join(os.tmpdir(), 'sentra workspace '));
  t.after(() => fs.rm(temp, { recursive: true, force: true }));
  const a = path.join(temp, 'first tree'), b = path.join(temp, 'second tree');
  const legacy = path.join(a, 'sentra-pyhsics'), standard = path.join(b, 'sentra-physics');
  const tap = path.join(a, 'sentra-tap'), ctrl = path.join(b, 'sentra-up');
  for (const dir of [legacy, tap, ctrl]) await fs.mkdir(path.join(dir, '.git'), { recursive: true });
  await fs.mkdir(standard, { recursive: true });
  await fs.writeFile(path.join(standard, '.git'), 'gitdir: /fixture/worktrees/physics');
  assert.deepEqual(await discover([legacy, tap, standard]), [
    { root: a, selected: new Set(['physics','tap']), all: false },
    { root: b, selected: new Set(['physics']), all: false }
  ]);
  for (const folder of [a, b, ctrl]) assert.ok((await discover([folder]))[0].all);
  assert.deepEqual(await discover([temp]), []);
  assert.equal((await inventory(a)).find(e => e.id === 'physics').source, 'available');
  assert.equal((await inventory(b)).find(e => e.id === 'physics').source, 'available');
  assert.equal((await inventory(a)).find(e => e.id === 'cartograph').source, 'missing');
  assert.equal((await inventory(a)).find(e => e.id === 'web').dirs[0], 'sentra-web');
});
