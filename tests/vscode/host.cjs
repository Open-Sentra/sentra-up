// Exercise the installed VSIX, using a separate extension only to host the test suite.
const assert = require('node:assert/strict');
const vscode = require('vscode');
exports.run = async () => {
  const ext = vscode.extensions.getExtension('Open-Sentra.sentra-up');
  assert.ok(ext);
  await ext.activate();
  assert.deepEqual(ext.packageJSON.extensionKind, ["workspace"]);
  await vscode.commands.executeCommand('sentraUp.refresh');
  await vscode.commands.executeCommand('sentraUp.plan');
  const plan = JSON.parse(vscode.window.activeTextEditor.document.getText());
  assert.equal(plan.length, 1);
  assert.equal(plan[0].id, 'physics');
  await vscode.commands.executeCommand('sentraUp.operation');
  const log = JSON.parse(vscode.window.activeTextEditor.document.getText());
  assert.match(JSON.stringify(log), /"channel":"vscode"/);
  await vscode.commands.executeCommand('sentraUp.logs');
  const journal = JSON.parse(vscode.window.activeTextEditor.document.getText());
  assert.deepEqual(journal.units, []);
  await vscode.commands.executeCommand('sentraUp.preview');
  const preview = JSON.parse(vscode.window.activeTextEditor.document.getText());
  assert.equal(preview.engines.length, 5);
  assert.ok(preview.engines.every(e => typeof e.change === 'string'));
  console.log('Installed Sentra Up extension inspected Physics, previewed the host and read an operation and its journal.');
};
