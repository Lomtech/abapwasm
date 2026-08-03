# abapwasm — ABAP-Subset → WebAssembly

Ein Compiler, der einen ABAP-Dialekt direkt nach WebAssembly übersetzt — geschrieben
in Rust. Der Compiler ist **self-contained** (kein externes `wat2wasm` nötig) und
kann **selbst als WebAssembly im Browser** laufen: das Playground unter `web/`
kompiliert ABAP zu WASM und führt es aus, ganz ohne Server oder Build-Schritt.

```abap
DATA name TYPE string.
DATA gruss TYPE string.
name = 'Lom'.
gruss = 'Hallo, ' && name && '!'.
WRITE gruss.                 " -> Hallo, Lom!
```

## Unterstützter Sprachkern

| Konstrukt            | Beispiel                                            |
|----------------------|-----------------------------------------------------|
| Integer-Variablen    | `DATA n TYPE i.`                                     |
| String-Variablen     | `DATA s TYPE string.`                                |
| Zuweisung            | `n = 2 + 3 * 4.`                                     |
| Arithmetik           | `+  -  *  /` mit Vorrang und Klammern               |
| System-Felder        | `sy-index` (DO), `sy-tabix` (LOOP), `sy-subrc` (READ) |
| Zählschleife         | `DO 5 TIMES. ... ENDDO.`                             |
| Bedingte Schleife    | `WHILE <cond>. ... ENDWHILE.`                       |
| Verzweigung          | `IF ... ELSEIF ... ELSE. ... ENDIF.`                |
| Fallunterscheidung   | `CASE x. WHEN v1 OR v2. ... WHEN OTHERS. ... ENDCASE.` |
| Unterprogramme       | `FORM f USING a TYPE i CHANGING r TYPE i. ... ENDFORM.` + `PERFORM f USING 2 CHANGING x.` |
| Strukturen           | `TYPES BEGIN OF t. f1 TYPE i. f2 TYPE string. END OF t.` · `DATA s TYPE t.` · `s-f1 = 1.` |
| Interne Tabellen     | `DATA t TYPE TABLE OF i.` (auch `TABLE OF <struct>`) · `APPEND v TO t.` · `LOOP AT t INTO wa. ... ENDLOOP.` |
| Tabellen-Zugriff     | `READ TABLE t INDEX n INTO wa.` · `DESCRIBE TABLE t LINES c.` · `CLEAR t.` |
| Fehlerbehandlung     | `TRY. ... CATCH cx_x. ... ENDTRY.` · `RAISE.` (propagiert über `PERFORM`) |
| Built-in-Funktionen  | `strlen( s )` · `to_upper( s )` · `to_lower( s )` · `substring( s, off, len )` · `abs( i )` |
| Module               | `INCLUDE <name>.` (eigene Zeile) zieht `<name>.abap` ein (rekursiv) |
| Vergleiche           | `=  <>  <  >  <=  >=` (Integer **und** Strings)     |
| Bool'sche Logik      | `AND`, `OR` (AND bindet stärker)                    |
| String-Literale      | `'text'`, `''` als Escape für ein Hochkomma         |
| String-Konkatenation | `a && b`                                            |
| Ausgabe              | `WRITE <int>.` / `WRITE <string>.`                  |
| Kommentare           | `" bis Zeilenende`                                   |

Typen werden zur Compile-Zeit geprüft: `x = 'foo'.` bei `TYPE i` wird abgelehnt,
ebenso ein gemischter Vergleich `IF s = 1.`. String-Vergleiche sind lexikografisch
nach Byte-Wert (gemeinsamer Präfix → kürzerer String ist kleiner).

Fehler kommen mit Quellposition und einem Caret auf die betroffene Stelle:

```text
error: use of undeclared variable: summe
  --> Zeile 4, Spalte 3
  |
4 |   zaehler = zaehler + summe.
  |   ^
```

Der Parser bricht nicht beim ersten Syntaxfehler ab, sondern synchronisiert am
Statement-Ende und sammelt weiter — ein Lauf meldet **alle** Fehler auf einmal.

`FORM`/`PERFORM`: `USING` wird per Wert übergeben, `CHANGING` ist Ein-/Ausgabe
(der Compiler gibt die finalen Werte über ein wasm-Multi-Value-Result zurück und
weist sie den Argument-Variablen zu). Jede FORM ist eine eigene wasm-Funktion mit
eigenem lokalen Scope; Rekursion funktioniert. FORMs sehen nur ihre Parameter und
lokalen `DATA`, keine globalen Programmvariablen.

Interne Tabellen sind dynamische Arrays im linearen Speicher: eine Tabelle ist ein
Handle auf einen Header `[len][cap][data_ptr]`, der beim `APPEND` bei Bedarf die
Kapazität verdoppelt (der Bump-Allocator gibt nichts frei). Elementtypen: `i`,
`string` und Strukturen.

Strukturen sind Heap-Records (jedes Feld 4 Byte, `s-feld` lädt/speichert per Offset).
ABAP-Werte­semantik gilt: `s2 = s1`, `APPEND s TO t` und `LOOP ... INTO s` **kopieren**
den Record, sodass keine ungewollten Aliase entstehen. Der Komponenten-Selektor `-`
ist whitespace-sensitiv wie in ABAP: `s-feld` (ohne Leerzeichen) ist Feldzugriff,
`a - b` (mit Leerzeichen) ist Subtraktion.

`TRY`/`CATCH`/`RAISE` werden auf **native wasm-Exceptions** abgebildet (ein
`(tag $exn)` plus `try`/`catch`/`throw`). Dadurch propagiert ein `RAISE` in einer
`FORM` ohne Zusatzaufwand bis zum `TRY` des Aufrufers. Exception-*Typen* sind noch
nicht modelliert: `CATCH` fängt jede Ausnahme (die Klassennamen sind kosmetisch).
Im Playground läuft das Programm in einem Web Worker, der eine unbehandelte Ausnahme
abfängt statt die Seite zu beenden.

`INCLUDE <name>.` (auf eigener Zeile) führt `<name>.abap` zur Compile-Zeit zu *einer*
Übersetzungseinheit zusammen — gut für FORM-/TYPES-Bibliotheken über mehrere Dateien.
Zyklen werden erkannt; eine Line-Map sorgt dafür, dass Fehler die echte Datei + Zeile
nennen, nicht die zusammengeführte Zeile. Die CLI löst Includes relativ zur Hauptdatei
auf; im Playground dient das Lib-Panel als Datei `lib`.

**Noch nicht enthalten:** Exception-Typhierarchie, verschachtelte Strukturen,
Strukturen als FORM-Parameter, Open SQL, OO-ABAP. Siehe Roadmap.

## Architektur

| Datei              | Stufe                                          |
|--------------------|------------------------------------------------|
| `src/lexer.rs`     | Text → positionierte Tokens                    |
| `src/ast.rs`       | AST-Definitionen (`Spanned<Stmt>`)             |
| `src/parser.rs`    | Tokens → AST (recursive descent + precedence)  |
| `src/codegen.rs`   | AST → WAT (WebAssembly Text)                    |
| `src/fmt.rs`       | Formatter (AST → kanonischer Quelltext)        |
| `src/include.rs`   | `INCLUDE`-Präprozessor + Line-Map              |
| `src/diag.rs`      | Quell-Diagnostik mit Caret-Renderer            |
| `src/lib.rs`       | Pipeline-API + In-Browser-`extern "C"`-Surface |
| `src/main.rs`      | `abapc`-CLI                                     |
| `src/bin/abap-lsp.rs` | Language Server (LSP über stdio)            |
| `web/index.html`   | Browser-Playground (Compiler läuft als WASM)   |
| `editor/`          | VS-Code-Extension + Neovim-Setup für `abap-lsp` |

**Speichermodell:** `TYPE i` ist ein wasm-`i32`-Local. `sy-index` ist ein dediziertes
Local, das am Schleifenkopf inkrementiert wird. Strings liegen im linearen Speicher
als `[len: i32][UTF-8-Bytes]`; ein String-„Wert" ist die i32-Adresse dieses Records.
String-nutzende Programme bekommen zusätzlich eine exportierte Memory, einen
Bump-Allocator (`$alloc`, gibt nie frei), einen `$concat`- und einen `$strcmp`-Helfer.
Integer-only-Programme bleiben minimal (keine Memory).

Die WAT wird in-process über die `wat`-Crate zu einem wasm-Binary assembliert —
kein externes `wat2wasm`.

## Bauen & Ausführen

### CLI

```bash
cargo build --release
./target/release/abapc example.abap                 # WAT nach stdout
./target/release/abapc example.abap -o main.wat     # WAT-Datei
./target/release/abapc example.abap -o main.wasm    # fertiges wasm-Binary
```

### Ausführen via Node

```bash
node run.mjs main.wasm        # liefert die WRITE-Ausgabe (z. B. 15 / 14)
```

### Browser-Playground

```bash
./build-web.sh                          # baut den Compiler nach web/abapc.wasm
python3 -m http.server -d web 8092      # dann http://localhost:8092/ öffnen
```

Der Compiler (~1,5 MB wasm, **null Imports**) wird im Browser geladen; „Ausführen"
kompiliert den Editor-Inhalt zu WASM, instanziiert ihn und zeigt die WRITE-Ausgabe.
Der WAT-Tab zeigt die erzeugte WebAssembly. Das kompilierte Programm läuft in einem
**Web Worker mit 3-s-Timeout**, damit eine Endlosschleife (`WHILE`) den Tab nicht
einfriert — die Sprache selbst erlaubt unbeschränkte Schleifen, die Begrenzung sitzt
nur im Playground.

## Web IDE

[`web/ide.html`](web/ide.html) ist eine vollwertige Browser-IDE auf Basis von
**Monaco** (der VS-Code-Editor-Engine), die denselben WASM-Compiler nutzt:

- **Syntax-Highlighting** für ABAP (Monarch-Grammatik)
- **Live-Fehler als Wellenlinien** direkt im Code (über `abap_diagnostics`, entprellt)
- **Hover** (Keyword-/Built-in-Doku) und **Completion** (Keywords, Built-ins, deklarierte Variablen)
- **Format Document** über den Formatter
- **Mehr-Datei** mit Sidebar; `INCLUDE` zieht andere Dateien ein (Fehler werden per
  Line-Map der richtigen Datei zugeordnet)
- **Ausführen** im Web-Worker (3-s-Timeout) + WAT-Ansicht
- **localStorage**-Persistenz

Monaco wird vom CDN geladen (jsdelivr); ansonsten läuft alles clientseitig. Vom
[Playground](web/index.html) führt ein Link „↗ Web IDE" dorthin.

## Web-App-Builder

[`web/app.html`](web/app.html) macht aus der Sprache **interaktive Browser-Apps**:
die WASM bekommt Host-Funktionen fürs DOM, die Instanz bleibt am Leben, und ein
Event-Dispatcher (`__event`) lässt DOM-Klicks `FORM`s aufrufen. Zustand lebt im DOM.

```abap
set_html( 'app', '<button id="b">+1</button> <b id="c">0</b>' ).
on_click( 'b', 'hoch' ).

FORM hoch.
  DATA n TYPE i.
  n = to_int( get_text( 'c' ) ).
  n = n + 1.
  set_text( 'c', to_str( n ) ).
ENDFORM.
```

App-Built-ins (über die normalen hinaus): `set_html`/`set_text`/`on_click`
(Anweisungen), `get_value`/`get_text`/`to_str`/`to_int` (Ausdrücke). Der Compiler
emittiert dafür Host-Imports + die Exports `__event` und `__str_new`; der Runner
[`web/app.html`](web/app.html) stellt die Imports bereit und hält die Instanz.

Das ist **nicht** „enterprise" (kein Backend/DB/Auth/Scale — dafür gibt es SAP
BTP/RAP/Fiori), aber echte clientseitige Web-Apps in ABAP-Syntax mit Live-Vorschau.

**Export:** Der Button „↓ Als .html exportieren" bündelt die kompilierte App-WASM
(base64-inline) plus eine schlanke Laufzeit in **eine eigenständige HTML-Datei** (~3 KB).
Kein Server, kein Compiler, kein `fetch` — per Doppelklick öffnen, mailen oder auf
GitHub Pages / Netlify hosten.

## Werkzeuge

- **Formatter** — `abapc <datei> --fmt` druckt kanonisch formatierten Quelltext
  (Keywords groß, 2-Space-Einrückung, präzedenzbewusste Klammern, Layout
  TYPES → Hauptprogramm → FORMs). Idempotent. Kommentare werden noch nicht erhalten.
  Im Playground: Button **Format**.
- **Live-Diagnostik** — das Playground prüft den Quelltext beim Tippen (entprellt)
  über den `abap_check`-Export und zeigt Fehler mit Zeile/Spalte unten an, ohne das
  Programm auszuführen.
- **Language Server** (`abap-lsp`) — ein eigenständiges Binary, das LSP über stdio
  spricht und denselben Compiler nutzt: **Diagnostik, Hover, Completion, Format** in
  jedem LSP-fähigen Editor (VS Code, Neovim, …). Setup: [`editor/README.md`](editor/README.md).
  Verifiziert mit `node tests/lsp_test.mjs` (geskripteter JSON-RPC-Dialog, kein Editor nötig).

## Tests

```bash
cargo test --release          # 9 Rust-Integrationstests (Pipeline, wasm-Header, Formatter)
node tests/e2e.mjs            # End-to-End: kompilieren, ausführen, Output prüfen
node tests/lsp_test.mjs       # Language Server: geskripteter JSON-RPC-Dialog
node tests/app_test.mjs       # Browser-App-Laufzeit: DOM-Mock, Events, Zustand
```

`tests/e2e.mjs` deckt Arithmetik, `DO`/`WHILE`-Schleifen, `IF`/`CASE`,
Vergleiche/`AND`/`OR`, Strings, `FORM`/`PERFORM` (inkl. Rekursion), interne Tabellen,
Strukturen und Tabellen von Strukturen (mit Wertesemantik), `TRY`/`CATCH`/`RAISE`,
Built-in-Funktionen, `INCLUDE`-Module, Multi-Fehler-Recovery und abgelehnte
Typfehler ab (87 Fälle, inkl. Mehr-Datei-Projekte).

## Nächste Schritte

Der imperative Kern und das Tooling (CLI, Playground, Formatter, Language Server)
stehen. Mögliche Erweiterungen:

1. **Eigener Binär-Encoder** statt `wat`-Crate — kleineres Compiler-wasm.
2. Kommentar-erhaltender Formatter, mehr Built-ins, `substring`-Bounds-Clamping,
   Strukturen/Tabellen als FORM-Parameter.
3. LSP-Ausbau: Goto-Definition (FORM/TYPES), variablen-bewusste Completion.
4. Die großen ABAP-Brocken: **OO-ABAP** (Klassen/Interfaces) und **Open SQL**.
