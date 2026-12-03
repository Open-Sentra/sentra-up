'use strict';

const fs = require('node:fs/promises');
const path = require('node:path');
const engines = [
  { id: 'control-plane', name: 'Control Plane', dirs: ['sentra-control-plane'] },
  { id: 'physics', name: 'Physics', dirs: ['sentra-physics', 'sentra-pyhsics'] },
  { id: 'tap', name: 'TAP', dirs: ['sentra-tap'] },
  { id: 'cartograph', name: 'Cartograph', dirs: ['sentra-cartograph'] },
  { id: 'web', name: 'Sentra Web', dirs: ['sentra-web'] }
];

async function checkout(dir) {
  try {
    const stat = await fs.stat(path.join(dir, '.git'));
    return stat.isDirectory() || stat.isFile();
  } catch (error) {
    return ['ENOENT', 'ENOTDIR'].includes(error.code) ? false : undefined;
  }
}

async function inventory(root) {
  return Promise.all(engines.map(async engine => {
    const states = await Promise.all(engine.dirs.map(name => checkout(path.join(root, name))));
    const source = states.includes(true) ? 'available' : states.includes(undefined) ? 'unknown' : 'missing';
    return { ...engine, source };
  }));
}

async function discover(folders) {
  const roots = new Map();
  for (const folder of folders) {
    const name = path.basename(folder);
    const engine = engines.find(e => e.dirs.includes(name));
    const direct = engine || name === 'sentra-up';
    const root = direct ? path.dirname(folder) : folder;
    if (!roots.has(root)) roots.set(root, { root, selected: new Set(), all: false });
    const group = roots.get(root);
    if (direct && await checkout(folder)) {
      if (engine) group.selected.add(engine.id);
      else group.all = true;
    } else if (!direct && ((await inventory(root)).some(e => e.source === 'available')
                          || await checkout(path.join(root, 'sentra-up')))) {
      group.all = true;
    }
  }
  return [...roots.values()].filter(g => g.all || g.selected.size);
}

module.exports = { discover, inventory };
