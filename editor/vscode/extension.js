// Minimal VS Code client for the abap-lsp language server.
// The server does all the work; this just launches it and routes .abap files.
const vscode = require('vscode');
const { LanguageClient } = require('vscode-languageclient/node');

let client;

function activate() {
  // Binary location: the `abap.serverPath` setting wins (most reliable on macOS,
  // where GUI-launched VS Code does not inherit the shell PATH), then $ABAP_LSP,
  // then a bare `abap-lsp` looked up on PATH.
  const configured = vscode.workspace.getConfiguration('abap').get('serverPath');
  const command = configured || process.env.ABAP_LSP || 'abap-lsp';

  const serverOptions = { run: { command }, debug: { command } };
  const clientOptions = {
    documentSelector: [{ scheme: 'file', language: 'abap' }],
  };
  client = new LanguageClient('abapWeb', 'ABAP (abap_web)', serverOptions, clientOptions);
  return client.start();
}

function deactivate() {
  return client ? client.stop() : undefined;
}

module.exports = { activate, deactivate };
