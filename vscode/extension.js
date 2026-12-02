'use strict';

const vscode = require('vscode');
const { spawn } = require('node:child_process');
const { randomUUID } = require('node:crypto');
const os = require('node:os');
const path = require('node:path');
const { discover, inventory } = require('./workspace');

const prefix = 'sentraUp.';
const guide = 'https://github.com/Open-Sentra/sentra-up#vs-code';
const installed = '/usr/local/bin/sentra-up';

function controller() {
  // Read only the user's machine/remote setting. Never execute a repository setting.
  const configured = vscode.workspace.getConfiguration('sentraUp').inspect('controllerPath')?.globalValue;
  const file = configured || installed;
  if (!path.isAbsolute(file)) throw new Error('Select an absolute controller executable path in User Settings.');
  return file;
}

function requireHost() {
  if (!vscode.workspace.isTrusted) throw new Error('Trust this workspace to run Sentra Up.');
  if (process.platform !== 'linux' || (vscode.env.remoteName && vscode.env.remoteName !== 'ssh-remote'))
    throw new Error('Open a local Linux workspace or connect to a Linux host with Remote SSH.');
}

function argumentsFor(root, args) {
  return ['--source-root', root, ...args];
}

function query(root, args, output, token) {
  requireHost();
  const file = controller();
  return new Promise((resolve, reject) => {
    const child = spawn(file, argumentsFor(root, args), {
      cwd: root, env: { ...process.env, SENTRAUP_CLIENT: 'vscode' },
      stdio: ['ignore', 'pipe', 'pipe'], detached: true
    });
    let stdout = '', diagnostic = '', tooLarge = false;
    const cancel = () => {
      if (child.pid) {
        try { process.kill(-child.pid, 'SIGKILL'); } catch (e) { if (e.code !== 'ESRCH') throw e; }
      }
    };
    const sub = token?.onCancellationRequested(cancel);
    if (token?.isCancellationRequested) cancel();
    child.stdout.setEncoding('utf8').on('data', s => {
      if (!tooLarge) stdout += s;
      if (stdout.length > 8 * 1024 * 1024) { tooLarge = true; cancel(); }
    });
    child.stderr.setEncoding('utf8').on('data', s => {
      diagnostic = (diagnostic + s).slice(-6000);
      output?.append(s);
    });
    child.on('error', reject);
    child.on('close', code => {
      sub?.dispose();
      if (token?.isCancellationRequested) return reject(new vscode.CancellationError());
      if (tooLarge) return reject(new Error('Controller response exceeded the size limit.'));
      if (code !== 0) return reject(Object.assign(new Error(diagnostic.trim() || 'Controller exited with status ' + code), { exitCode: code }));
      try { resolve(JSON.parse(stdout)); } catch { reject(new Error('The controller returned an invalid JSON response.')); }
    });
  });
}

function row(label, description, context, data, action) {
  const item = new vscode.TreeItem(label);
  Object.assign(item, { description, contextValue: prefix + context, data });
  if (action) item.command = { command: prefix + action, title: label, arguments: [item] };
  return item;
}

function view(context, id) {
  const events = new vscode.EventEmitter();
  const model = {
    rows: [], getTreeItem: x => x, getChildren: () => model.rows,
    onDidChangeTreeData: events.event,
    set(rows) { model.rows = rows; events.fire(undefined); }
  };
  const tree = vscode.window.createTreeView(prefix + id, { treeDataProvider: model });
  context.subscriptions.push(tree, events);
  return { model, tree };
}

async function pick(items, title) {
  return (await vscode.window.showQuickPick(items, { title, ignoreFocusOut: true }))?.value;
}

async function showJson(data) {
  const document = await vscode.workspace.openTextDocument({ language: 'json', content: JSON.stringify(data, null, 2) });
  await vscode.window.showTextDocument(document, { preview: true });
}

// A process task provides a real terminal for sudo and preserves each argv element.
async function adminTask(root, args, title) {
  requireHost();
  const id = randomUUID();
  const task = new vscode.Task({ type: 'sentra-up', id }, vscode.TaskScope.Workspace, title, 'Sentra Up',
    new vscode.ProcessExecution(controller(), argumentsFor(root, args), { cwd: root, env: { SENTRAUP_CLIENT: 'vscode' } }));
  task.presentationOptions = { reveal: vscode.TaskRevealKind.Always, panel: vscode.TaskPanelKind.Dedicated, focus: true };
  let listener, ended;
  try {
    const finished = new Promise(resolve => {
      // A task that never starts a process can still emit its task-ended event.
      ended = vscode.tasks.onDidEndTask(e => {
        if (e.execution.task.definition.id === id) setTimeout(() => resolve(undefined), 100);
      });
      listener = vscode.tasks.onDidEndTaskProcess(e => {
        if (e.execution.task.definition.id === id) resolve(e.exitCode);
      });
    });
    await vscode.tasks.executeTask(task);
    const code = await finished;
    if (code !== 0) throw new Error(title + ' did not complete. See the task terminal for details.');
  } finally { listener?.dispose(); ended?.dispose(); }
}

function activate(context) {
  const out = vscode.window.createOutputChannel('Sentra Up');
  context.subscriptions.push(out);
  const views = Object.fromEntries(['engines', 'packages', 'operations'].map(id => [id, view(context, id)]));
  let roots = [], available = false, version = '', revision = 0;
  const setContext = (key, value) => vscode.commands.executeCommand('setContext', prefix + key, value);

  async function refresh() {
    const rev = ++revision;
    const folders = (vscode.workspace.workspaceFolders || []).filter(f => ['file','vscode-remote'].includes(f.uri.scheme));
    const groups = await discover(folders.map(f => f.uri.fsPath));
    if (revision !== rev) return;
    roots = groups;
    await setContext('workspace', !!groups.length);
    let ready = false, message;
    const rows = { engines: [], packages: [], operations: [] };
    try {
      if (groups.length) {
        requireHost();
        const info = await query(groups[0].root, ['vscode', 'info']);
        if (info.protocol !== 1) throw new Error('Incompatible controller on ' + os.hostname());
        version = info.version;
        ready = true;
        const services = await query(groups[0].root, ['services']);
        for (const g of groups) {
          for (const e of await inventory(g.root)) {
            if (!g.all && !g.selected.has(e.id)) continue;
            const unit = services.units.find(u => u.owner === e.id && u.primary);
            const service = unit?.properties?.LoadState === 'not-found' ? 'not installed' : unit?.properties?.ActiveState || 'unknown';
            const item = row(e.name, 'Source ' + e.source + ' · Service ' + service, 'engine', { root: g.root, engine: e.id }, 'engineMenu');
            item.tooltip = [g.root, unit?.unit, services.error].filter(Boolean).join('\n');
            if (groups.length > 1) item.description += ' · ' + g.root;
            item.iconPath = new vscode.ThemeIcon('server-process');
            rows.engines.push(item);
          }
          for (const p of await query(g.root, ['packages'])) {
            const item = row(p.id, p.error || p.kind, 'package', { root: g.root, pkg: p.path, releaseId: p.id }, 'packageMenu');
            item.tooltip = p.path;
            rows.packages.push(item);
          }
        }
        for (const op of await query(groups[0].root, ['operations'])) {
          const item = row(op.operation + ' ' + op.target, op.status + ' · ' + op.channel, 'operation', { root: groups[0].root, id: op.id }, 'operation');
          item.tooltip = new Date(op.started).toLocaleString();
          rows.operations.push(item);
        }
      }
    } catch (e) {
      message = 'Workspace host ' + os.hostname() + ' · ' + e.message;
      out.appendLine(message);
    }
    if (revision !== rev) return;
    available = ready;
    await setContext('ready', ready);
    for (const [id, v] of Object.entries(views)) v.model.set(rows[id]);
    // Keep the welcome actions visible when there is no compatible controller.
    views.engines.tree.message = ready ? message : undefined;
    views.engines.tree.description = groups.length ? os.hostname() : undefined;
  }

  async function target(item, kind) {
    requireHost();
    if (!available) { await refresh(); if (!available) throw new Error('Install a compatible controller on ' + os.hostname() + ' and select Retry.'); }
    if (item?.contextValue === prefix + kind) return item.data;
    const id = { engine: 'engines', package: 'packages', operation: 'operations' }[kind];
    const items = views[id].model.rows;
    if (!items.length) throw new Error('No ' + kind + ' is available in this workspace.');
    if (items.length === 1) return items[0].data;
    return pick(items.map(i => ({ label: i.label, description: i.data.root, detail: i.data.pkg, value: i.data })), 'Select ' + kind + ' and workspace');
  }

  const register = (id, fn) => context.subscriptions.push(vscode.commands.registerCommand(prefix + id, async (...args) => {
    try { return await fn(...args); } catch (e) {
      if (!(e instanceof vscode.CancellationError)) {
        out.appendLine(e.message);
        await vscode.window.showErrorMessage(e.message);
      }
    }
  }));
  register('refresh', refresh);
  register('guide', () => vscode.env.openExternal(vscode.Uri.parse(guide)));
  async function workspaceRoot() {
    requireHost();
    return roots.length === 1 ? roots[0].root : pick(roots.map(g => ({ label: g.root, value: g.root })), 'Select the source workspace');
  }
  async function workspaceTask(args, title) {
    const root = await workspaceRoot();
    if (root) { try { await adminTask(root, args, title); } finally { await refresh(); } }
  }
  register('doctor', () => workspaceTask(['doctor','--admin'], 'Run Engine Health Checks'));
  register('preview', async () => {
    const root = await workspaceRoot();
    if (!root) return;
    const args = ['configure', 'plan', '--json'];
    const plan = await query(root, args);
    const packages = plan.engines.some(e => e.candidates.length > 1) ? await query(root, ['packages']) : [];
    for (const engine of plan.engines.filter(e => e.candidates.length > 1)) {
      const proposals = engine.candidates.map(file => ({
        label: packages.find(p => p.path === file)?.version || 'Unknown version',
        description: path.basename(file), detail: file, value: file
      }));
      const selected = await pick(proposals, 'Preview package for ' + engine.id);
      if (!selected) return;
      args.push('--package', selected);
    }
    await showJson(args.length === 3 ? plan : await query(root, args));
  });
  register('logs', async item => {
    const t = await target(item,'operation');
    if (!t) return;
    const args = ['logs','--operation',String(t.id)];
    const report = await query(t.root,[...args,'--json']);
    if (report.restricted && await vscode.window.showInformationMessage(report.note,'Read with Administrator Access') === 'Read with Administrator Access') {
      await adminTask(t.root,[...args,'--admin'],'Read Service Logs');
    } else await showJson(report);
  });
  async function chooseFile(label) {
    return (await vscode.window.showOpenDialog({canSelectMany:false,canSelectFiles:true,canSelectFolders:false,openLabel:label}))?.[0]?.fsPath;
  }
  register('saveSet', async () => {
    const dest = await vscode.window.showSaveDialog({saveLabel:'Save Verified Release Set',filters:{JSON:['json']}});
    if (dest) await workspaceTask(['release-set','--output',dest.fsPath], 'Save Verified Release Set');
  });
  register('startSet', async () => {
    const set = await chooseFile('Select Verified Release Set');
    if (set) await workspaceTask(['configure','start','--set',set], 'Start Verified Release Set');
  });
  register('createKit', async () => {
    const set = await chooseFile('Select Verified Release Set');
    if (!set) return;
    const dest = await vscode.window.showSaveDialog({saveLabel:'Create Offline Kit',filters:{Tar:['tar']}});
    if (dest) await workspaceTask(['offline','create','--set',set,'--output',dest.fsPath], 'Create Offline Kit');
  });
  register('installKit', async () => {
    const kit = await chooseFile('Select Offline Kit');
    if (!kit) return;
    const hash = await vscode.window.showInputBox({title:'Trusted SHA-256 of the offline kit',validateInput:v=>/^[0-9a-f]{64}$/.test(v)?null:'Enter 64 lowercase hexadecimal characters.'});
    if (hash) await workspaceTask(['offline','install',kit,'--sha256',hash], 'Install Offline Kit');
  });
  register('configure', () => workspaceTask(['configure', 'start'], 'Prepare and Start All'));
  register('removeAllPackages', () => workspaceTask(['remove-package', 'all'], 'Remove All Prepared Packages'));
  register('console', async () => {
    const t = await target(undefined, 'engine');
    if (t) vscode.window.createTerminal({ name: 'Sentra Up', shellPath: controller(), shellArgs: argumentsFor(t.root, ['console']), cwd: t.root }).show();
  });
  for (const [id, actions] of [['engineMenu', ['Prepare Engine', 'Show Installation Plan', 'Start Engine', 'Stop Engine']], ['packageMenu', ['Verify Package', 'Install Package', 'Remove Prepared Package']]]) {
    register(id, async item => {
      const commands = id === 'engineMenu' ? ['prepare','plan','start','stop'] : ['verify','install','removePackage'];
      const command = await pick(actions.map((label, i) => ({ label, value: commands[i] })), item.label + ' · ' + item.data.root);
      if (command) await vscode.commands.executeCommand(prefix + command, item);
    });
  }
  register('plan', async item => {
    const t = await target(item, 'engine');
    if (t) { await showJson(await query(t.root, ['plan', t.engine])); await refresh(); }
  });
  register('operation', async item => {
    const t = await target(item, 'operation');
    if (t) await showJson(await query(t.root, ['operations', String(t.id)]));
  });
  register('verify', async item => {
    const t = await target(item, 'package');
    if (t) { try { await showJson(await query(t.root, ['verify', t.pkg], out)); } finally { await refresh(); } }
  });
  register('removePackage', async item => {
    const t = await target(item, 'package');
    if (t) { try { await adminTask(t.root, ['remove-package', t.releaseId], 'Remove Prepared Package'); } finally { await refresh(); } }
  });

  async function install(t) {
    const verified = await query(t.root, ['verify', t.pkg], out);
    const mode = await pick([{ label: 'Use existing configuration', value: 'existing' }, { label: 'Choose configuration file', value: 'file' }], 'Configure ' + verified.component);
    if (!mode) return;
    const args = ['install', t.pkg];
    if (mode === 'file') {
      const files = await vscode.window.showOpenDialog({ canSelectMany: false, canSelectFiles: true, canSelectFolders: false, openLabel: 'Use Configuration' });
      if (!files?.length) return;
      args.push('--config', files[0].fsPath);
    }
    if (await vscode.window.showWarningMessage('Install ' + verified.component + ' on ' + os.hostname() + '?',
      { modal: true, detail: t.pkg + '\nWorkspace: ' + t.root }, 'Install') !== 'Install') return;
    await adminTask(t.root, args, 'Install ' + verified.component);
    vscode.window.showInformationMessage('Installed ' + verified.component + ' on ' + os.hostname() + '.');
  }
  register('install', async item => {
    const t = await target(item, 'package');
    if (t) { try { await install(t); } finally { await refresh(); } }
  });
  for (const action of ['start', 'stop']) register(action, async item => {
    const t = await target(item, 'engine');
    const label = action === 'start' ? 'Start' : 'Stop';
    if (!t || await vscode.window.showWarningMessage(label + ' ' + t.engine + ' on ' + os.hostname() + '?',
      { modal: true, detail: t.root }, label) !== label) return;
    try { await adminTask(t.root, [action, t.engine], label + ' ' + t.engine); } finally { await refresh(); }
  });

  register('prepare', async item => {
    const t = await target(item, 'engine');
    if (!t) return;
    let from = await pick([{ label: 'Download release', value: 'release' }, { label: 'Build from source', value: 'source' }], 'Prepare ' + t.engine + ' · ' + t.root);
    try {
      while (from) {
        const args = ['prepare', t.engine, '--from', from];
        if (from === 'source') {
          const value = await vscode.window.showInputBox({ title: 'Source package version', value: version, ignoreFocusOut: true });
          if (!value) return;
          args.push('--version', value);
        }
        let result;
        try {
          result = await vscode.window.withProgress({ location: vscode.ProgressLocation.Notification, title: 'Preparing ' + t.engine, cancellable: true },
            (_, token) => query(t.root, args, out, token));
        } catch (e) {
          if (from !== 'release' || e.exitCode !== 3) throw e;
          if (await vscode.window.showWarningMessage('This engine release is unavailable. Build from source?', 'Build from source') !== 'Build from source') return;
          from = 'source'; continue;
        }
        await refresh();
        if (await vscode.window.showInformationMessage('Verified ' + result.release_id, { detail: result.path, modal: true }, 'Install Package') === 'Install Package')
          await install({ root: t.root, pkg: result.path });
        return;
      }
    } finally { await refresh(); }
  });
  const reload = () => refresh().catch(e => out.appendLine(e.message));
  context.subscriptions.push(vscode.workspace.onDidChangeWorkspaceFolders(reload),
    vscode.workspace.onDidChangeConfiguration(e => { if (e.affectsConfiguration('sentraUp.controllerPath')) reload(); }));
  return refresh();
}
module.exports = { activate };
