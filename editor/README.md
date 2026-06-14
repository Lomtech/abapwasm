# Editor-Integration (`abap-lsp`)

`abap-lsp` ist ein Language-Server für den abap_web-ABAP-Subset. Er spricht LSP
über stdio und liefert **Live-Diagnostik, Hover, Completion und Format** in jedem
LSP-fähigen Editor.

## Server bauen

```bash
cargo build --release          # erzeugt target/release/abap-lsp
```

Lege das Binary auf den PATH (oder setze `ABAP_LSP` auf den vollen Pfad).

## VS Code

```bash
cd editor/vscode
npm install                    # zieht vscode-languageclient
# In VS Code diesen Ordner öffnen und F5 (Extension Development Host),
# oder den Ordner nach ~/.vscode/extensions/ kopieren.
```

`.abap`-Dateien werden automatisch erkannt; Fehler erscheinen als rote Wellenlinien,
„Format Document" ruft den Formatter, Hover/Completion liefern Keyword-Doku.

## Neovim (eingebauter LSP, kein npm nötig)

```lua
vim.filetype.add({ extension = { abap = 'abap' } })
vim.api.nvim_create_autocmd('FileType', {
  pattern = 'abap',
  callback = function()
    vim.lsp.start({
      name = 'abap-lsp',
      cmd = { vim.fn.expand('~/Developer/abap_web/target/release/abap-lsp') },
      root_dir = vim.fn.getcwd(),
    })
  end,
})
```

## Fähigkeiten

| LSP-Methode                     | Funktion                                   |
|---------------------------------|--------------------------------------------|
| `textDocument/publishDiagnostics` | alle Compiler-Fehler live (1 pro Fehler) |
| `textDocument/hover`            | Doku zu Keyword / Built-in unter dem Cursor |
| `textDocument/completion`       | Keywords + Built-in-Funktionen             |
| `textDocument/formatting`       | „Format Document" über den Formatter       |

Verifiziert ohne Editor mit `node tests/lsp_test.mjs` (geskripteter JSON-RPC-Dialog).
