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
  console.log('Installed Sentra Up extension activated, inspected Physics and read its IDE operation.');
};
