# ABAP (abap_web) — VS Code Extension

Verbindet `.abap`-Dateien mit dem `abap-lsp` Language Server: Live-Diagnostik,
Hover, Completion und „Format Document".

**Voraussetzung:** der Server muss gebaut sein —
`cargo build --release` im Projekt erzeugt `target/release/abap-lsp`.
Den Pfad stellt die Einstellung `abap.serverPath` ein (Default ist der Build-Pfad
dieses Projekts).

Siehe `../README.md` für Installation und Neovim-Setup.
