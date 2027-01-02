# MiniBook Toolkit

[English](README.md) · [Русский](README.ru.md) · **Deutsch** · [Español](README.es.md) · [Français](README.fr.md) · [Português](README.pt-BR.md) · [中文](README.zh.md) · [日本語](README.ja.md)

[![Latest release](https://img.shields.io/github/v/release/geladons/minibook-toolkit?logo=github&label=release&color=2878d0)](https://github.com/geladons/minibook-toolkit/releases/latest)
[![Total release downloads](https://img.shields.io/github/downloads/geladons/minibook-toolkit/total?label=downloads&color=13865c&cacheSeconds=300)](https://github.com/geladons/minibook-toolkit/releases)
[![GitHub stars](https://img.shields.io/github/stars/geladons/minibook-toolkit?logo=github&label=stars&color=e5aa24&cacheSeconds=300)](https://github.com/geladons/minibook-toolkit/stargazers)

[![Lizenz: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Plattform: Windows · Linux](https://img.shields.io/badge/platform-Windows%20%C2%B7%20Linux-lightgrey.svg)](#status)
[![Rust: Edition 2021](https://img.shields.io/badge/rust-edition%202021-orange.svg)](#technologie)

**Das Kontrollzentrum, das das CHUWI MiniBook X ab Werk nie bekommen hat — Energiemodi, Forensik der Akkuentladung im Standby, Lüfter- und Akku-Telemetrie, Display-Pflege — in einem einzigen winzigen Tray-Dienstprogramm ohne Treiber. Auf jedem anderen Windows-PC arbeitet es als schneller Umschalter für die Energiemodi Eco / Normal / Max.**

<p><img src="docs/screenshots/panel.png" height="540" alt="Flyout-Panel: Moduskarten, Schnellzugriffe, Live-Telemetrie für Akku/CPU/Lüfter"></p>

## Status

Clean-Room-Implementierung von Grund auf, `0.19.0`, MIT-lizenziert, ohne fremden Code oder fremde Assets. Windows ist die primäre, verifizierte Plattform: Entwicklung und Validierung erfolgten auf einem realen, alltäglich genutzten CHUWI MiniBook X (Intel U300), und jede extern beobachtbare Messung ist in [`AGENT_LOG.md`](AGENT_LOG.md) dokumentiert. Das Linux-Backend ist gegen `power-profiles-daemon` implementiert und kompiliert geprüft, wurde aber noch nicht auf physischer Linux-Hardware ausgeführt. **527 automatisierte Tests bestanden.** Der 0.19.0-Installer wurde über einer laufenden Kopie der App getestet.

## Screenshots

Das Flyout-Panel dockt über den dokumentierten `Shell_NotifyIconGetRect` an der Tray-Kante an — Rechtsklick auf das Symbol. Linksklick öffnet das Kontrollzentrum; Umschalt+Rechtsklick öffnet das klassische Fallback-Menü. Live-Telemetrie (Akku-Watt, CPU, Lüfterdrehzahl) aktualisiert sich nur, solange das Panel sichtbar ist; auf kurzen, breiten Displays legt sich das Panel beim aktuellen Windows-Textskalierungsfaktor in zwei Spalten um:

<table>
<tr>
<td><img src="docs/screenshots/widget.png" alt="Schwebendes Widget"></td>
<td><img src="docs/screenshots/settings-overview.png" alt="Einstellungen-Übersicht mit Live-Maschinenzustand" width="510"></td>
</tr>
<tr>
<td align="center"><em>Randloses schwebendes Widget: drei Modustasten, kompakte Telemetriezeile, Agent-/Screen-/Display-off-Chips.</em></td>
<td align="center"><em>Einstellungen → Übersicht: Live-Maschinenzustand, Autostart, Sprache — ein Fenster für alles, kein TOML-Editieren nötig.</em></td>
</tr>
</table>

![Assistent für den ersten Start](docs/screenshots/onboarding.png)

*Wirklich neue Installationen erhalten einen einmaligen First-Run-Assistenten: einen ehrlichen Read-only-Scan der Maschine, der nichts heimlich aktiviert und jederzeit übersprungen werden kann. Er erscheint nie ein zweites Mal — und nicht auf aktualisierten Installationen.*

## Was es tut

**Energieverwaltung — ohne Treiber, ohne Dienste, ohne Adminrechte**

- **Drei Modi — Eco / Normal / Max** — mit einem Klick aus dem Tray-Flyout, dem schwebenden Widget, per Hotkeys oder klassischem Menü. Sie schalten sowohl das klassische Energieschema *als auch* den modernen Windows-11-Schieberegler; latenzempfindliche Aufrufe laufen prozessintern, außerhalb des UI-Threads.
- **Ehrlicher effektiver Zustand.** Externe Schema-Umschaltungen (durch Windows selbst oder ein anderes Werkzeug) werden in ~2 Sekunden über die dokumentierte Registrierungsbenachrichtigung erkannt — alle Oberflächen zeigen, was die Maschine tatsächlich ausführt, nicht den letzten Klick.
- **Agentenmodus** — Leerlauf-Standby und Standby beim Schließen des Deckels sind deaktiviert, während der Bildschirm zum Stromsparen trotzdem dunkel werden darf. Der Agentenmodus überschreibt keine ausdrückliche Aktion der Ein-/Aus-Taste. **Bildschirm wach halten** — das Display wird nie abgeschaltet. Beide Schalter sind persistent, werden beim Start wiederhergestellt, erfassen den ursprünglichen Systemzustand vor der ersten Schreiboperation und stellen ihn beim Deaktivieren wieder her — ein Absturz an beliebiger Stelle der Sequenz kann die eigenen Schreibwerte der App nicht für Benutzerdaten halten.
- **Bildschirm jetzt ausschalten** — der Monitor schaltet sofort ab, während alles weiterläuft; Menüpunkt, Panel-Taste, Widget-Chip und Hotkey.
- **Ein-/Aus-Taste- und Deckelschließ-Aktionen** — der volle dokumentierte Aktionsbereich mit unabhängigen Netz-/Akku-Zweigen, gespiegelt an der Granularität von Windows selbst — plus **benutzerdefinierte Deckelverhalten, die Windows gar nicht kennt**: Modus zyklisch wechseln, fester Modus, Befehl ausführen oder die fehlende native *Bildschirm-aus*-Aktion.
- **App-Automatisierung** (opt-in): Regeln wie „game.exe im Fokus → Max" mit einem bewusst strengen Vertrag — nur Fokuswechsel, niemals dazwischen aufgezwungen, jede manuelle Wahl gewinnt sofort, beim Verlassen des Fokus wird der vorherige Modus wiederhergestellt.
- **Energiespar-Synchronisation** — Eco aktiviert den systemeigenen Energiesparmodus von Windows 11, Max deaktiviert ihn, Normal lässt ihn unangetastet; genau einmal pro Umschaltung angewendet, niemals gegen den Benutzer erzwungen.

**Standby- und Akku-Forensik**

- **Messung der Standby-Entladung** in Milliwattstunden mit Append-only-Journal, Wake-Quellen-Forensik aus dem Power-Troubleshooter-Ereignisprotokoll und ehrlicher Statistik unter Berücksichtigung der Quantisierung des Kapazitätszählers — eine Sitzung ohne gemessenen Rückgang wird als *kein gemessener Rückgang* gemeldet, nicht als Beweis für null Verbrauch.
- **Journal der aktiven Akkulaufzeit** — Sitzungen vom Trennen des Ladegeräts bis zum erneuten Anschließen mit Gesamt-, Aktiv-, Standby- und nicht beobachteter Zeit, minütlichem Kontext zu Watt, Helligkeit, CPU, Vordergrund-App und Energiemodus sowie gewichteten aktiven Entladeraten. Die Kapazitätszuschreibung ist bewusst konservativ: Beobachtungslücken und Minutenketten über Standby werden ausgeschlossen, statt zu falschen Wattmessungen pro App oder Modus zu werden.
- **Sleep-Guardian** — eskaliert langen unbeaufsichtigten Standby optional in den Ruhezustand: einmalige Wake-Timer beim Standby-Eintritt, Anwesenheits-Veto, Unterdrückung der Katastrophenschleife „Standby → Wake → Ruhezustand → Wake", exakte Wiederherstellung der ursprünglichen `RTCWAKE`-Richtlinie bei vollständiger Deaktivierung.
- **Ein-Klick-Reparaturen** — Ruhezustand aktivieren, Schnellstart umschalten, `PlatformAoAcOverride` dort, wo es tatsächlich anwendbar ist — jede mit Maschinenfähigkeits-Erkennung, einer interaktiven UAC-Zustimmung und exaktem Rollback genau dieser Einstellung. Hardware-Grenzen (Entladung im ausgeschalteten Zustand, Laden nur mit 12 V) werden in der UI *erklärt* statt als behebbar dargestellt.

**MiniBook-X-Hardwarepflege** — ein optionaler Dienst mit strenger Einwilligung

- **Live-Maschinentelemetrie** — Akku-Prozent/Gesundheit/Verschleiß/Zyklen, Lade-/Entlade-Watt, CPU-Last/Takt/Temperatur, Paketleistung, Lüfterdrehzahl und -tastverhältnis — im Panel und in der Einstellungen-Übersicht.
- **RAPL-Leistungslimits und Lüfterrichtlinien** über ein versioniertes Whitelist-IPC-Protokoll in einen privilegierten Dienst, der nur hash-pinnierte, signaturgeprüfte PawnIO-Module lädt. Baseline-Erfassung vor dem Schreiben, Readback-Verifizierung, Konfliktverweigerung bei fremden Schreibern und nachgewiesene Rückkehr zum Werkszustand — im Code erzwungen; was genau die „Validierung" abdeckt, steht im [Dienst-Abschnitt](#hardwarekontrolldienst-architektur-aus-runde-9-gehärtetes-deployment-aus-runde-11) und in [`docs/HW_VALIDATION_VERDICT.md`](docs/HW_VALIDATION_VERDICT.md).
- **Treiber-Hub** — Scan des Gerätezustands mit Erklärungen zu Problem-Codes, Risikobewertung des Grafiktreibers und zwei validierte Download-Wege (Microsoft Update Catalog mit SHA-256-Prüfung; Werkseitiges Treiberpaket über das eigene Herstellerportal per Seriennummer). Downloads werden vor jeder Installationsentscheidung verifiziert; die Installation ist ein separater, ausdrücklich eingewilligter Schritt.
- **Experimentelles 60-Hz-Displayprofil** — nutzt die werksseitigen Panel-Timings und erfordert, dass das interne Panel das einzige aktive Display ist. Ein separater Prozess übernimmt den 15-sekündigen Probelauf und versucht bei Ablauf die Rückkehr zu 50 Hz. Details und ehrliche Grenzen im [Display-Abschnitt](#display-aktualisierungsratenprofil-experimentell-windows-chuwi-minibook-x).

**Alltagsqualität**

- **Schnellzugriffe im Panel** — Wi-Fi-/Bluetooth-Schalter, Helligkeits- und Lautstärkeregler; jede Zeile erscheint nur, wenn die Fähigkeit auf der Maschine tatsächlich existiert.
- **Globale Hotkeys** — Aufzeichnung durch einfaches Drücken, Konflikterkennung sowohl für interne Duplikate als auch für Kombinationen anderer Apps; jede Belegung ist anfangs leer.
- **Russische und englische UI** mit automatischer Erkennung der Systemsprache.
- **Screenreader-Zugänglichkeit by design** — das Widget legt seinen vollständigen Steuerungsbaum über accesskit offen, und jede Panel- und Einstellungsfunktion ist im nativen Tray-Menü gespiegelt, das Windows selbst barrierefrei rendert.
- **ThrottleStop-Begleiter** — konfiguriert eine *bereits vom Benutzer installierte* ThrottleStop-Kopie für unsichtbaren Start. Wird niemals heruntergeladen oder mitgeliefert, eine einwilligte UAC-Erhöhung pro Lauf.
- **Prozedural generierte Icons** — keinerlei Drittanbieter-Grafiken im Produkt.
- **Klein und leise** — eine einzige ausführbare Datei, größenoptimierter Release-Build, gemessene null CPU im Leerlauf, Append-only-Diagnose im Kilobyte-Bereich.

Alles oben Genannte ist in der aktuellen Build vorhanden. Die genauen Mechanismen, Negativnachweise und die Messkette stehen in den Vertiefungsabschnitten unten und in `AGENT_LOG.md`: Dieses Projekt behandelt das Wort „verifiziert" als Aussage, die Belege braucht.

## Download und Installation (Windows)

Releases werden als [Inno-Setup](https://jrsoftware.org/)-Installer verbreitet, z. B. `minibook-toolkit-0.19.0-setup.exe`. Die Installation gilt nur für den aktuellen Benutzer — keine Adminrechte und keine UAC-Abfragen:

- Dateien unter `%LOCALAPPDATA%\Programs\minibook-toolkit`,
- Startmenü-Eintrag unter `Programs\MiniBook Toolkit`,
- die übliche benutzerbezogene Deinstallationsregistrierung („Installierte Apps" in den Windows-Einstellungen).

Der Installer erstellt bewusst **keinen** Autostart: MiniBook Toolkit verwaltet seinen eigenen `Run`-Schlüssel aus dem Einstellungsfenster (standardmäßig aktiviert, selbstheilend), sodass die Entscheidung bei einem für den Benutzer sichtbaren Schalter bleibt statt bei einem versteckten Installer-Schritt.

**SmartScreen-Warnung.** Die Binärdateien sind nicht codesigniert (kein Zertifikat — Null-Budget-Projekt), daher zeigen Windows SmartScreen und einige Browser beim ersten Download/Lauf eine Warnung („Windows hat Ihren PC geschützt" / „unbekannter Herausgeber"). Das ist bei unsignierter Software erwartbar und kein Manipulationszeichen: Prüfen Sie den mit dem Release veröffentlichten SHA-256 oder bauen Sie aus dem Quellcode — für den Build genügen rustup und MinGW-binutils, siehe unten. Eine Signatur kann kommen, wenn das Projekt je ein Zertifikat erhält.

**Smart-App-Control-Grenze.** Wenn Windows Smart App Control im Erzwingungsmodus läuft, können unsignierte und bislang unbekannte ausführbare Dateien vollständig blockiert werden statt nur eine Warnung zu zeigen. Das betrifft den Installer ebenso wie frisch kompilierte Rust-Build-Skripte auf einem Entwicklungsrechner. Es gibt keine unterstützte Ausnahme pro Anwendung; bis das Projekt vertrauenswürdig signiert ist, können solche Systeme das Release vollständig ablehnen. Das ist eine bekannte Distributionsgrenze — der Installer versucht nicht, den Schutz zu umgehen.

Stille Automatisierung wird über die üblichen Inno-Setup-Schalter unterstützt (`/VERYSILENT /SUPPRESSMSGBOXES /NORESTART`). Wenn MiniBook Toolkit während Installation, Update oder Deinstallation läuft, beendet der Installer zuerst genau die Prozesse seiner eigenen Installation — ein elegantes Schließen ist unmöglich, weil die App das Fensterschließen als Rückkehr in den Tray übersteuert, und ein sicheres Beenden, weil die Dateischreibzugriffe der App atomar/auf Datenträger synchronisiert sind und abgebrochene Energiekonfigurationssequenzen über persistente Backups wiederhergestellt werden. Eine zweite MiniBook-Toolkit-Kopie an anderer Stelle der Maschine wird niemals angefasst. Die interaktive Deinstallation fragt, ob die Konfiguration ebenfalls entfernt werden soll; die Standardantwort (Nein) bewahrt `%APPDATA%\minibook-toolkit\config.toml` einschließlich der Crash-Backups der ursprünglichen Energieeinstellungen. Für ein vollständig wiederhergestelltes System deaktivieren Sie vor der Deinstallation zuerst die persistenten Funktionen innerhalb von MiniBook Toolkit — setzen Sie beide Sleep-Guardian-Schwellen auf null, damit das RTCWAKE-Backup wiederhergestellt wird, und entfernen Sie das Display-Aktualisierungsratenprofil, falls eines installiert war (das EDID-Override lebt in der Registry und überlebt die Programmentfernung); das Deinstallationsprogramm kann diese anwendungsspezifischen Konvergenzschritte nach Entfernung des Programms nicht ausführen.

## Upgrade von power-mode 0.10.x

MiniBook Toolkit ist dasselbe Clean-Room-Produkt unter seinem Runde-11-Namen, und der Installer behält bewusst die bisherige Windows-AppId bei, sodass Windows das Rebranding als eine einzige Update-/Deinstallationskette behandelt statt als zwei Apps. Neue Dateien landen unter `%LOCALAPPDATA%\Programs\minibook-toolkit`; nach erfolgreicher Installation entfernt der Installer die ausführbaren Dateien, Deinstallationsdateien und Startmenü-Verknüpfungen des früheren `%LOCALAPPDATA%\Programs\power-mode`, ohne fremde Benutzerdateien anzufassen.

Die Datenmigration ist verlustfrei und absturzsicher statt eine Umbenennung der einzigen Benutzerkopie. Beim ersten Start wird der Baum `%APPDATA%\power-mode` nach `%APPDATA%\minibook-toolkit` zusammengeführt:

- bestehende Zieldateien gewinnen immer — die Migration überschreibt niemals neueren Zustand;
- Verzeichnisse werden rekursiv zusammengeführt, kopierte Quelldateien erst gelöscht, nachdem die Zielbytes auf Datenträger synchronisiert und verifiziert sind;
- Kollisionsüberlebende bleiben im alten Baum, statt lautlos vernichtet zu werden;
- Zustandsdateien behalten Namen und Bytes wörtlich bei; die einzige bewusste Umbenennung ist `power-mode.log` → `minibook-toolkit.log`;
- der HKCU-Autostart-Wert `PowerMode` wird zu `MiniBookToolkit`, nachdem der neue Wert geschrieben ist;
- die drei Windows-Energieschemata werden vor Ort in `MiniBook Toolkit Eco/Normal/Max` umbenannt, unter Beibehaltung von GUIDs, Backup-Schlüsseln und allen Einstellungsinhalten.

Ein migrierender Benutzer ist ein Upgrade, kein Erststart: Der Onboarding-Assistent wird automatisch unterdrückt, wenn früherer Zustand migriert wurde.

Der optionale Hardware-Dienst kann nicht still migrieren, weil Dienstverwaltung zu Recht erhöhte Rechte verlangt. Einstellungen → Hardware erkennt die verwaiste `power-mode-hw`-Registrierung und bietet eine ausdrückliche Migrations-/Reparaturtaste. Das Deployment stoppt/entfernt die alte Registrierung, zieht den Dienstzustand `%ProgramData%\power-mode` nach denselben Baum-Merging-Regeln um und installiert den gehärteten Runde-11-Dienst. Sein SCM-Ausführungsdateipfad ist eine gestagte Kopie unter `%ProgramData%\minibook-toolkit\bin\minibook-toolkit-hw.exe`, niemals die benutzerbeschreibbare App-Installationskopie.

## Wie die Modi funktionieren

### Windows

Die Modusumschaltung nutzt keine Treiber, Dienste, MSRs oder Adminrechte. (Separate, ausdrücklich benutzerinitiierte Sleep-Reparatur- und Diagnose-Wiederholungspfade können eine übliche UAC-Zustimmung anfordern; die normale Modusumschaltung niemals.) Beim ersten Start dupliziert die App das werksseitige Schema „Ausbalanciert" idempotent dreimal:

- `MiniBook Toolkit Eco`
- `MiniBook Toolkit Normal`
- `MiniBook Toolkit Max`

`Normal` bleibt ein Klon von Balanced und dient als Rollback-/Referenzprofil. Eco und Max werden über dokumentierte `powercfg`-Einstellungen angepasst. Insbesondere deaktiviert Eco den Prozessor-Boost (`PERFBOOSTMODE = 0`), während Max aggressiven Boost aktiviert (`PERFBOOSTMODE = 2`). Sowohl die AC- als auch die DC-Zweige werden geschrieben. Diese Schema-Inhaltsschreibvorgänge laufen nur, wenn das Schema fehlt oder seine GUID nicht der in der MiniBook-Toolkit-Konfiguration entspricht; normale Starts und normale Schema-Umschaltungen schreiben sie nicht erneut.

Windows hat zwei verwandte, aber unterschiedliche Energiesteuerungen:

1. das klassische aktive Energieschema und
2. das moderne Windows-11-Overlay **Energiemodus** unter Einstellungen → System → Stromversorgung und Akku.

Eine Modusumschaltung aktualisiert beide. Das klassische Schema wird prozessintern über `PowerSetActiveScheme` aus `powrprof.dll` aktiviert (mit verstecktem `powercfg /setactive`-Fallback), und das Overlay wird über `PowerSetUserConfiguredACPowerMode` und `PowerSetUserConfiguredDCPowerMode` geschrieben, damit Netz- und Akkuverhalten konsistent bleiben:

| MiniBook Toolkit | klassisches Schema | Windows-11-Overlay |
|---|---|---|
| Eco | `MiniBook Toolkit Eco` | Beste Energieeffizienz (`961cc777-2547-4f9d-8174-7d86181b8a7a`) |
| Normal | `MiniBook Toolkit Normal` | Balanced (`00000000-0000-0000-0000-000000000000`) |
| Max | `MiniBook Toolkit Max` | Beste Leistung (`ded574b5-45a0-4f42-8737-46345c09c238`) |

Die `powrprof`-Einstiegspunkte werden zur Laufzeit über `LoadLibraryA`/`GetProcAddress` aufgelöst; es werden keine Treiber, Dienste, MSRs, Rechteerhöhung, `windows-sys`-Abhängigkeit oder gebündelter Microsoft-Code verwendet. Die Umschaltung läuft auf einem kurzlebigen Worker-Thread, sodass Tray und Widget reaktionsfähig bleiben, während der Windows-Energiedienst den Aufruf verarbeitet. Die verbleibenden Konsolen-Unterprozesse (`powercfg`, Hook-Shells) werden mit dem Win32-Flag `CREATE_NO_WINDOW` gestartet, ohne dass Konsolenfenster aus dem GUI-Prozess aufblitzen.

Maschinenspezifische Verifizierungsmessungen stehen in [`AGENT_LOG.md`](AGENT_LOG.md).

### Agentenmodus und „Bildschirm wach halten" (Windows)

Die beiden Schalter sind orthogonal zu den drei Energiemodi und zueinander. Beide werden in der Konfiguration gespeichert und bei jedem App-Start erneut gesetzt.

**Agentenmodus** kombiniert zwei Mechanismen:

1. `SetThreadExecutionState` mit `ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_AWAYMODE_REQUIRED`, angewendet auf den langlebigen UI-Thread der App. Der Execution-State ist ein Thread-Zustand, daher würde die Anwendung von einem der kurzlebigen Worker-Threads die Assertion beim Threadende still verlieren; die Platzierung ist lebensdauerbewusst für den Prozess. Die Assertion ist dynamisch: Windows räumt sie beim Prozessende automatisch ab, selbst bei einem Absturz, sodass nichts auslaufen kann. `ES_SYSTEM_REQUIRED` verhindert den Leerlauf-Standby. Away-Mode ist eine Best-effort-Semantik für extern eingeleiteten Standby (Bildschirm aus, System läuft); er kann nicht aus der Ferne verifiziert werden und ist entsprechend dokumentiert.
2. Persistente `LIDACTION = 0`-Schreibvorgänge („nichts unternehmen") in der versteckten Energieuntergruppe `SUB_BUTTONS`, weil das Deckelschließen eine Hardwaretaste ist, die Execution-State nicht abfangen kann. Die Werte werden für AC und DC in allen drei `MiniBook Toolkit *`-Schemata geschrieben — das Verhalten übersteht Moduswechsel — plus in ein fremdes aktives Schema, falls eines in Verwendung ist. Vor der ersten Schreiboperation werden die ursprünglichen schemaabhängigen Werte in der Konfiguration erfasst (`windows.lid_backup` — seit Schemaversion 2 eine einzige gemeinsame Tabelle mit den benutzerdefinierten Deckelverhalten); das Ausschalten des Schalters schreibt sie zurück und räumt das Backup ab. Backup-Einträge werden nach der Erfassung niemals überschrieben, sodass ein Absturz an beliebiger Stelle die eigenen Nullen der App nicht für Benutzerdaten halten kann; die Start-Konvergenz vollendet oder setzt den von der Konfiguration beschriebenen Zustand erneut. Die Schreibvorgänge laufen über `powercfg` auf Worker-Threads mit `CREATE_NO_WINDOW`, und das aktive Schema wird danach erneut aktiviert, damit die Änderung sofort greift.

**Bildschirm wach halten** ist rein `SetThreadExecutionState` mit zusätzlichem `ES_DISPLAY_REQUIRED` (plus `ES_SYSTEM_REQUIRED`, weil eine schlafende Maschine den Bildschirm nicht anhalten kann). Es werden keine persistenten Energieeinstellungen geschrieben, also gibt es nichts wiederherzustellen.

**Bildschirm jetzt ausschalten** sendet `WM_SYSCOMMAND`/`SC_MONITORPOWER` mit lparam 2 — das dokumentierte sofortige Display-Ausschalten — ohne das System schlafen zu legen.

Die Validierungsmaschine ist klassisches S3 (`Standby (S3)`); `Standby (S0 Low Power Idle)` wird von ihrer Firmware nicht unterstützt, daher ist Modern-Standby-Semantik nicht anwendbar. Die Verhaltensvalidierungskette (Experimente mit Display-Leerlauf-Timeouts bei Überwachung von Power-Setting-Benachrichtigungen) ist in `AGENT_LOG.md` dokumentiert.

### Ein-/Aus-Tastenaktion (Windows)

Das Einstellungsfenster steuert, was Windows beim Drücken der physischen Ein-/Aus-Taste tut (`PBUTTONACTION` in der versteckten Untergruppe `SUB_BUTTONS`): **Systemstandard**, **Nichts unternehmen** (0), **Energie sparen** (1), **Ruhezustand** (2), **Herunterfahren** (3) oder **Bildschirm ausschalten** (4) — der volle dokumentierte Bereich 0–4, nachweislich schreibbar auf der Validierungsmaschine. Netz und Akku werden **pro Zweig unabhängig** gesteuert, gespiegelt an der Granularität der Windows-Energieoptionen; jede Zweigaktion wird in alle drei `MiniBook Toolkit *`-Schemata geschrieben, sodass das Verhalten Moduswechsel übersteht, und das aktive Schema wird für sofortige Wirkung erneut aktiviert.

Userspace kann den Tastendruck selbst nicht abfangen; das Produkt steuert nur die dokumentierte Aktion des Energiemanagers, die darauf folgt. Multiklick- oder Druckmusterverhalten ist in Windows unmöglich, und langes Drücken bleibt unabhängig von der Konfiguration ein Firmware-/EC-Force-off. Eine benutzerdefinierte App-Aktion beim Ein-/Aus-Tastendruck wurde in Runde 7 entworfen und experimentell bewertet („Systemaktion = Bildschirm ausschalten, die App fängt den Display-Zustandsübergang ab und führt stattdessen ein benutzerdefiniertes Verhalten aus") und ist **nicht realisierbar**: `GUID_CONSOLE_DISPLAY_STATE`-Benachrichtigungen wurden in sechs Experimentvarianten weder an message-only noch an Top-Level-Fenster zugestellt, selbst wenn sich der Display-Energiezustand sichtbar änderte, und die ergänzenden `NtPowerInformation`-Abfragen des Displayzustands liefern auf aktuellem Windows 11 `STATUS_INVALID_PARAMETER` — der vollständige Negativnachweis steht in `AGENT_LOG.md`, und die Probequelle (`examples/displaystate_probe.rs`) ist im Repository als Experimentdokumentation aufbewahrt.

`Systemstandard` ist kein fest codierter Index: Es ist der Wiederherstellungs-/Nicht-verwaltet-Zustand. Vor der ersten verwalteten Schreiboperation werden die ursprünglichen schemaabhängigen AC/DC-Werte in `windows.power_button_backup` der Konfiguration erfasst (nach Erfassung nie überschrieben), und die Auswahl von Systemstandard schreibt sie zurück. Das Backup wird erst nach erfolgreicher Wiederherstellung aufgeräumt, und die Start-Konvergenz vollendet eine unterbrochene Wiederherstellung — dieselbe absturzsichere Choreografie wie bei der Deckelbehandlung im Agentenmodus. Schemata, deren Originale nicht lesbar sind, werden niemals beschrieben.

### Deckelschließ-Aktion (Windows)

Zwei unabhängige Schichten, beide im Einstellungsfenster konfigurierbar:

**Native Deckelaktion** (`LIDACTION`, dieselbe versteckte `SUB_BUTTONS`-Untergruppe): Systemstandard, Nichts unternehmen (0), Energie sparen (1), Ruhezustand (2) oder Herunterfahren (3), wieder mit unabhängigen Netz-/Akku-Zweigen, die in alle drei MiniBook-Toolkit-Schemata geschrieben werden. Hier gibt es bewusst **keinen Bildschirm-aus-Eintrag**: `powercfg` weist Index 4 für den Deckel auf Windows 11 26H2 als fehlerhaft zurück (gemessen) — verwenden Sie dafür das benutzerdefinierte Verhalten unten.

**Benutzerdefiniertes Deckelverhalten** — was Windows gar nicht kann, implementiert im Userspace über die dokumentierte Benachrichtigung `GUID_LIDSWITCH_STATE_CHANGE` (Registrierung beim Start nachgewiesen; physische Deckelereignisse folgen der dokumentierten Semantik):

- **Nichts unternehmen** — ein explizites No-op der Vollständigkeit halber;
- **Energiemodi zyklisch wechseln** — jedes Deckelschließen schaltet Eco → Normal → Max weiter;
- **In Modus wechseln** — Deckelschließen wählt immer einen konfigurierten Modus;
- **Befehl ausführen** — Deckelschließen führt einen benutzerdefinierten Shell-Befehl aus (`CREATE_NO_WINDOW`, wie Hooks);
- **Bildschirm ausschalten** — die fehlende native Aktion, über das dokumentierte `SC_MONITORPOWER`-Broadcast.

Jedes aktive benutzerdefinierte Verhalten erzwingt die native Deckelaktion „Nichts unternehmen" in jedem verwalteten Schema, damit sich beide nie summieren; die Originale werden zuerst in der gemeinsamen Tabelle `windows.lid_backup` erfasst und beim Aufheben der Verwaltung wiederhergestellt — dieselbe Backup-Tabelle, die der Agentenmodus nutzt, sodass beide Schutzmechanismen koexistieren und sauber wiederherstellen. Benutzerdefinierte Verhalten funktionieren nur, solange MiniBook Toolkit selbst läuft (es sind Userspace-Funktionen, im Einstellungstext ehrlich als solche bezeichnet).

### Sleep-/Akku-Guardian (Windows)

Runde 8 fügt eine nachweisbare Funktion gegen Standby-Akkuentladung hinzu. Sie prüft die Plattformfähigkeiten (`powercfg /a`, Ruhezustandszustand, Schnellstart, Akkuvorhandensein und relevante Energieeinstellungen) und codiert niemals eine MiniBook-Revision oder -Modell fest. Derselbe Code unterscheidet klassische S3-Maschinen und S0-Low-Power-Idle-/Modern-Standby-Maschinen; Reparaturzeilen werden nur gezeigt, wenn ihre Voraussetzungen tatsächlich zutreffen.

**Entladungsmessung.** Ein verstecktes Top-Level-Power-Broadcast-Fenster zeichnet Suspend/Resume-Enden synchron in Append-only-JSON-Lines in `sleep-journal.jsonl` im Konfigurationsverzeichnis auf. Der Suspend-Datensatz wird auf Datenträger synchronisiert, bevor die Maschine einfrieren kann. Akku-Enden nutzen die Kernel-Kapazität in mWh statt ganzzahliger Prozente. Das Power-Troubleshooter-EventID-1 wird als forensische Vergangenheit importiert, weil ein Ereignis beide Enden plus den Wake-Besitzer enthält; fehlerhafte Zeilen/Ereignisse werden gezählt und isoliert statt erraten. Der gleitende Entladewert ist dauer-/energiegewichtet, netzversorgte und ladende Sitzungen sind aus Akku-Entladedurchschnitten ausgeschlossen, Sitzungen der Ruhezustandsklasse sind aus der S3-Entladestatistik ausgeschlossen, und `NoMeasuredDrop` wird nie als Beweis für null Verbrauch dargestellt, weil das Kapazitätsregister quantisiert ist.

**Eskalation.** `hibernate_after_sleep_minutes_ac` und `hibernate_after_sleep_minutes_dc` sind unabhängig konfigurierbar; null bedeutet „nie". Die Vorgaben sind 0 bei Netz und 120 Minuten bei Akku. Wenn MiniBook Toolkit läuft und `PBT_APMSUSPEND` beobachtet, armiert es synchron einen einmaligen prozesslokalen Wake-Timer für die konfigurierte Frist und schreibt dann den dauerhaften Journaldatensatz. Nach dem Aufwachen wartet es ein kurzes Karenzfenster, korreliert das Power-Troubleshooter-Ereignis, nutzt direkte Waiter-Thread-Nachweise, wo verfügbar, und versetzt nur dann in den Ruhezustand, wenn die Frist ohne Anwesenheit ablief. Jede Benutzerrückkehr-Broadcast oder Tastatur-/Mauseingabe nahe/nach dem Aufwachen bricht die Eskalation ab. Ein Aufwachen aus dem Ruhezustand ohne Benutzereingabe versetzt als `preserve_hibernate_intent` erneut in den Ruhezustand, weil der Usermode beim Armieren nicht wissen kann, ob der Eintritt in S3 oder S4 erfolgt; das eigene Ruhezustandsarmieren des Guardians unterdrückt das erneute Armieren einmalig und verhindert die Schleife „Standby → Wake → Ruhezustand → Wake". Jede Entscheidung wird mit stabilen maschinenlesbaren action/reason-Schlüsseln journalisiert.

Windows erlaubt prozesslokale Wake-Timer nur gemäß der `RTCWAKE`-Einstellung des aktiven Schemas (`0` aus, `1` aktiviert, `2` nur wichtige Timer; normale App-Timer brauchen `1`). Wenn der Guardian aktiviert ist, erfasst MiniBook Toolkit zuerst die ursprünglichen schemaabhängigen AC/DC-Werte, schreibt die benötigten und konvergiert abgestürzte/unterbrochene Sequenzen beim Start. Wenn er vollständig deaktiviert ist (beide Schwellen null), wird das Backup wiederhergestellt und erst nach Erfolg aufgeräumt; Backups werden niemals durch neueren, MiniBook Toolkit gehörenden Zustand überschrieben.

**Aktivitätsgrenze.** Es gibt keine dokumentierte unprivilegierte Windows-API, die die Power-Availability-Anforderungen anderer Anwendungen auflistet. `powercfg /requests` verlangte auf der Validierungsmaschine Adminrechte, und das Parsen seines lokalisierten Texts wäre fragil; undokumentierte native Alternativen sind für eine benutzersichere kritische Entscheidung ungeeignet. Daher verwendet der Guardian bewusst die Benutzeranwesenheit als einziges automatisches Veto, statt vorzutäuschen, er wisse, ob ein Download oder eine Hintergrundaufgabe wichtig ist. Der Ruhezustand bewahrt die App-Sitzung, aber Netzwerkübertragungen und Berechnungen laufen während des Ruhezustands nicht weiter; Benutzer unbeaufsichtigter Aufgaben sollten die entsprechende Schwelle auf null halten. Dieser Kompromiss ist explizit statt hinter einem gefälschten Aktivitätsdetektor versteckt.

**Forensik und Berichte.** Das Flyout fasst die durchschnittliche Entladung, den Guardian-Zustand/die Aktivierungszahlen und eine ausdrücklich kontrafaktische Ersparnisschätzung zusammen; die Einstellungen zeigen die letzten Sitzungen plus den rohen Diagnosetext von `powercfg /lastwake`, `/waketimers` und `/devicequery wake_armed`, als Windows-Ausgabe gekennzeichnet. Die Detailbericht-Taste versucht zuerst `powercfg /sleepstudy` und die fünfsekündige `powercfg /energy`-Aufzeichnung ohne Erhöhung. Sleep Study wird nur übersprungen, wenn die Fähigkeitsprobe positiv beweist, dass S0 Low Power Idle nicht verfügbar ist; eine unbekannte Probe wird nicht als nicht unterstützt umdeklariert, sodass der Read-only-Bericht es trotzdem versucht. Wenn die Berichtserstellung fehlschlägt, fragt MiniBook Toolkit über eine übliche UAC-Abfrage und versucht es erneut über eine geschlossene Helferoperation in derselben ausführbaren Datei. Die Berichtsausgabepfade sind unter dem `reports`-Konfigurationsverzeichnis fixiert statt vom Aufrufer kontrolliert, erfolgreiche HTML-Dateien werden im Standardbrowser geöffnet, und nicht unterstütztes Sleep Study wird als nicht unterstützt gemeldet statt gefälscht.

**Ein-Klick-Reparatur.** Der Ruhezustand kann aktiviert werden, wenn deaktiviert; der Schnellstart kann in beide Richtungen umgeschaltet werden; `PlatformAoAcOverride=0` wird nur auf Maschinen mit S0 Low Power Idle ohne klassisches S3 angeboten. Jede zustandsändernde Reparatur liest den ursprünglichen Zustand, persistiert ihn in der Konfiguration, fragt eine interaktive UAC-Zustimmung ab, führt die geschlossene Operation in einer kurzlebigen Kopie derselben ausführbaren Datei aus und liest das Ergebnis erneut ein. Das Rollback stellt genau den ursprünglichen Zustand dieses einen Reparatur-Controls wieder her — einschließlich der ursprünglichen Nichtexistenz des AoAc-Registry-Werts — und erfasst niemals den eigenen Schreibwert von MiniBook Toolkit als Original des Benutzers. Ruhezustandsverfügbarkeit und der Schnellstart-DWORD sind verwandt, werden aber unabhängig geschrieben; das Rollback ist kein Gesamtmaschinenschnappschuss nicht verwandter abhängiger Einstellungen. Wenn die dokumentierte Microsoft-Richtlinie `Require use of fast startup` administrativ aktiviert ist, zeigt die Zeile dieses Override und bietet keinen nutzlosen lokalen Ausschalt-Schreibvorgang an; ein bestehendes Rollback kann den gespeicherten lokalen DWORD weiterhin wiederherstellen. MiniBook Toolkit selbst bleibt in allem anderen unprivilegiert.

**Hardware-Grenzen.** Akkuentladung bei vollständig ausgeschalteter Maschine und das Nur-12-V-Ladeverhalten sind Hardware-/Plattformeigenschaften. MiniBook Toolkit kann sie messen und ehrlich erklären; softwareseitig sind sie nicht behebbar, und die UI sagt das, statt etwas anderes anzudeuten.

### ThrottleStop-Begleiter (Windows)

ThrottleStop ist ein separates Freeware-Dienstprogramm von TechPowerUp. Es ist nicht Open Source, daher lädt, bündelt, kopiert oder erfindet dieses Clean-Room-MIT-Repository es niemals neu. Was MiniBook Toolkit anbietet, ist die Konfiguration einer Installation, die der Benutzer bereits hat: Tray → Einstellungen → **ThrottleStop für unsichtbaren Start konfigurieren** setzt die Optionen „Start minimized" und „Minimize on close" in der eigenen `ThrottleStop.ini` des Benutzers, sodass spätere Starts weder Fenster noch Taskleisten-Schaltfläche zeigen — nur das Tray-Symbol — und das Schließen des Fensters minimiert statt beendet.

Fakten und Grenzen:

- Die Optionen leben im Bit `0x80` („Start minimized") und Bit `0x800` („Minimize on close") der hexadezimalen Masken `Options1..Options4` in `ThrottleStop.ini`. Diese Abbildung ist nur gegen **ThrottleStop 9.7** verifiziert, statisch und verhaltensbasiert (Validierungsnachweise in `AGENT_LOG.md`); die Konstanten sind in `src/throttlestop.rs` parametrisiert, damit eine zukünftige ThrottleStop-Version revalidiert und angepasst werden kann.
- ThrottleStop überschreibt seine ini beim Beenden, sodass das Bearbeiten der Datei im laufenden Betrieb unzuverlässig ist. Der Begleiter führt daher einen Stopp → Patch → Neustart-Zyklus aus und bewahrt eine benachbarte Backup-Kopie der ini vor dem Patch. Wenn die Bits bereits korrekt sind, wird die Datei nicht überschrieben (`changed=false`), aber der Neustart erfolgt trotzdem für einen einheitlichen Endzustand.
- ThrottleStop läuft üblicherweise **erhöht**. Der normale MiniBook-Toolkit-Prozess kann es nicht zuverlässig stoppen oder neu starten, daher wird die Operation an eine kurzlebige Kopie desselben MiniBook-Toolkit-Binärdatei delegiert, die mit ShellExecute `runas` gestartet wird — eine interaktive UAC-Zustimmung pro Lauf, keine UAC-Umgehung, kein Dienst, keine Token-Manipulation. MiniBook Toolkit selbst braucht für nichts anderes Erhöhung.
- Die Erkennung scannt das benutzerbezogene winget-Paket-Layout (`%LOCALAPPDATA%\Microsoft\WinGet\Packages\TechPowerUp.ThrottleStop_*`); andere Installationsorte können explizit über `windows.throttlestop_path` in der Konfiguration angegeben werden.
- Verteilen Sie `ThrottleStop.exe` oder seine Treiberdateien nicht innerhalb dieses Repositorys oder seiner Release-Artefakte.

### Energiespar-Synchronisation (Windows)

Windows 11 hat einen systemeigenen **Energiesparmodus** (die Schnelleinstellungs-Kachel, Nachfolger des Akkusparmodus), unabhängig sowohl vom klassischen Schema als auch vom Energiemodus-Overlay. MiniBook Toolkit synchronisiert ihn mit den drei Modi: Der Wechsel zu **Eco aktiviert den Energiesparmodus**, der Wechsel zu **Max deaktiviert ihn**, und **Normal verwaltet ihn gar nicht**. Die Präferenz ist pro Modus konfigurierbar (`[modes.eco]`/`[modes.normal]`/`[modes.max]`, `es_preference = "on" | "off" | "none"`).

Semantik und Grenzen, ehrlich:

- Die Präferenz wird **genau einmal pro erfolgreicher Modusumschaltung** angewendet. Es gibt keine Endlosschleife des Erzwingens: Ein danach manuell vom Benutzer umgeschalteter Energiesparmodus wird bis zur nächsten Modusänderung niemals überschrieben. MiniBook Toolkit kämpft nicht gegen den Benutzer.
- Wenn die dokumentierte Microsoft-Gruppenrichtlinie „Enable Energy Saver to Always Be On" (`HKLM\Software\Policies\Microsoft\Power\EnergySaver`, `EnableEnergySaver`) aktiv ist, wird der Schreibvorgang bewusst übersprungen und die Tatsache protokolliert, weil Benutzerschreibvorgänge unter dieser Richtlinie bedeutungslos sind.
- Jede Anwendung wird mit dem erneut eingelesenen Vorher-Zustand über drei unabhängige Kanäle protokolliert, sodass das Protokoll zeigt, was das System tatsächlich tat, nicht was der Schreibvorgang erhoffte.

Der Schreibpfad nutzt die **undokumentierte** Windows-Notification-Facility-Zustandspublikation (`ntdll!RtlPublishWnfStateData` mit dem Zustandsnamen `0x41C6013DA3BC3075`, Payload u32 LE 1 = ein / 2 = aus) — derselbe Mechanismus, den die Windows-Schnelleinstellungs-Kachel ausführt, und dieselbe Interoperabilitätstatsache, auf die sich die Produktionsanwendung G-Helper im Feld verlässt. Es wurde kein Drittanbieter-Code kopiert; der Zustandsname und die Payload-Kodierung sind System-Interoperabilitätstatsachen. Da die API undokumentiert ist, kann sie sich in einem zukünftigen Windows-Build ändern; der Fehlermodus ist gutartig (protokollierter NTSTATUS ungleich null, alle anderen Funktionen unberührt). Lesekanäle und die vollständige Risikoanalyse sind in `src/energysaver.rs` und `AGENT_LOG.md` dokumentiert.

Linux hat keine systemeigene Energiespar-Oberfläche; die Präferenz wird dort geparst, ist aber inert.

### Display-Aktualisierungsratenprofil (experimentell, Windows, CHUWI MiniBook X)

Das Panel des MiniBook X wird mit einer werksseitigen 50-Hz-Konfiguration ausgeliefert. Einstellungen → Anzeige bieten ein optionales 60-Hz-Profil, das ausschließlich aus den **eigenen werkseitigen Timings des Panels** erzeugt wird (1200×1920 innerhalb von 1272×2174 Gesamtpixeln, umgetaktet auf 50 und 60 Hz) — fremde oder berechnete Timings werden niemals angeboten, nachdem das Panel dieser Maschine während der Entwicklung sichtbare Streifen auf einem berechneten „exakten" Modus zeigte.

Die Prozedur ist bewusst geschlossen:

1. **Die Eignung wird live geprüft.** Die Seite liest die aktive Display-Topologie über die dokumentierte `QueryDisplayConfig`-API und verlangt das werksseitige CHUWI-MiniBook-X-Panel (U300) als **einzigen** aktiven Pfad — Installations- und Probe-Controls sind deaktiviert, solange ein zweites Display gespiegelt oder erweitert ist, während der Remove-Wiederherstellungspfad verfügbar bleibt, damit ein Benutzer an einem externen Monitor immer zum Werkszustand zurückkehren kann.
2. **Die Installation ist eine ausdrückliche Zwei-Klick-Aktion** über eine kurzlebige UAC-eingewilligte Kopie derselben Binärdatei. Sie schreibt genau einen `EDID_OVERRIDE`-Block unter die eigene Panel-Instanz, verweigert, wenn dort bereits irgendein Override existiert, startet den Grafikadapter neu und re-verifiziert dann die geschriebenen Bytes — wobei sie das Override selbst zurückrollt, falls die Verifizierung fehlschlägt. Der Treiberneustart blendet **alle** angeschlossenen Bildschirme für einen Moment aus.
3. **Try 60 Hz** schließt Toolkit nach einer Bestätigung. Halten Sie nur das interne Display aktiv. Ein separates Windows-Dialogfenster gibt Ihnen 15 Sekunden für die Entscheidung. Ist das Bild instabil, wählen Sie **Revert to 50 Hz**. Ohne Antwort versucht die Schutzinstanz, 50 Hz wiederherzustellen. **This session only** setzt keine Startvorgabe, Windows kann sich den Modus aber merken. **After reboots too** lässt Toolkit 60 Hz beim Start wiederherstellen; die Wiederherstellung bei der Anmeldung erfordert den Autostart. Toolkit öffnet sich automatisch wieder.
4. **Remove the Toolkit profile** prüft das Registry-Layout und die ersten beiden Timing-Deskriptoren gegen bekannte Toolkit-Profile, nicht die gesamte EDID. Es entfernt ein erkanntes Override und fordert einen Treiberneustart an. Um zurück zu 50 Hz zu wechseln, nutzen Sie zuerst **Return to stock 50 Hz**.

Ehrliche Grenzen: Das EDID-Override **überlebt Neustarts und Programmentfernung**, bis es über Einstellungen → Anzeige entfernt wird; entfernen Sie es vor der Deinstallation, wenn Sie ein vollständig werksseitiges System wollen. Display-Modi sind Firmware-/Treiberterritorium, und kein Ergebnis ist garantiert — wenn das Panel bei 60 Hz Streifen oder Flimmern zeigt, kehren Sie zu 50 Hz zurück, entfernen Sie das Profil, und wenn das Bild immer noch falsch aussieht, führen Sie ein vollständiges Herunterfahren durch (Umschalt + Herunterfahren nach dem Speichern der Arbeit). Der Rest steht in der Einschränkungsliste.

### Linux

Das Backend ruft `powerprofilesctl` auf:

- Eco → `power-saver`
- Normal → `balanced`
- Max → `performance`

Laufzeitabhängigkeit ist `power-profiles-daemon` / `powerprofilesctl`.

## Technologie

- Rust, Edition 2021
- `tray-icon` / `muda` für plattformübergreifende Tray-Unterstützung
- `eframe` / `egui` mit `glow`-Renderer für das schwebende Widget
- `dirs` und `toml` für plattformgerechte Konfiguration
- `winreg` nur unter Windows für den benutzerbezogenen Run-Schlüssel und Read-only-/Remediations-Registry-Zugriff
- zur Laufzeit gebundenes Win32-`powrprof`-FFI unter Windows für Schemaaktivierung und Overlay; implementiert über `std`/`core`-FFI ohne zusätzliche Crates

Das Release-Profil nutzt `opt-level = "z"`, Thin-LTO, eine Codegen-Einheit, `panic = "abort"` und Symbol-Stripping. Größe ist wichtiger als Spitzen-UI-Rendergeschwindigkeit, weil die App ereignisgesteuert und rechnerisch trivial ist.

## Build

### Windows-Voraussetzungen

Das Projekt zielt auf `stable-x86_64-pc-windows-gnu` und **braucht kein Visual Studio**.
Es braucht jedoch einen hinreichend vollständigen Satz von MinGW-binutils im
`PATH`, und das ist eine echte, leicht zu übersehende Voraussetzung:

1. Installieren Sie rustup mit dem GNU-Toolchain:

   ```powershell
   rustup install stable-x86_64-pc-windows-gnu
   ```

2. **Das in rustup enthaltene MinGW-Verzeichnis allein reicht nicht.**
   Es enthält `dlltool.exe`, `ld.exe` und `gcc`, aber **kein `as.exe`**. `dlltool`
   ruft zur Laufzeit den Assembler auf, wenn es Importbibliotheken für
   `windows_x86_64_gnu` erzeugt, daher schlägt der Linkschritt auf einer frischen
   Maschine mit dem Fehler `dlltool ... CreateProcess` fehl. Man braucht eine
   vollständige binutils-Installation — die kanonische Quelle: das MSYS2-Paket
   `mingw-w64-x86_64-binutils`.

   Installieren Sie entweder [MSYS2](https://www.msys2.org/) und führen Sie
   `pacman -S mingw-w64-x86_64-binutils` aus (dessen `C:\msys64\mingw64\bin`
   enthält dann alles Nötige), **oder** verwenden Sie das Repository-Skript,
   das dieselben Pakete direkt von `repo.msys2.org` ohne MSYS2-Installation
   herunterlädt und in das git-ignorierte `target\tools\` entpackt:

   ```powershell
   powershell -ExecutionPolicy Bypass -File scripts\setup-windows-build.ps1
   ```

   Das Skript nutzt nur das in Windows eingebaute `tar.exe` (das zstd-komprimierte
   Pacman-Pakete liest) und cached die heruntergeladenen Pakete, sodass
   Wiederholungsläufe billig sind. Es ist exakt die Einrichtung, die auf der
   Entwicklungsmaschine verwendet wird; die genauen Paketversionen und die
   Analyse der Laufzeit-DLL-Abhängigkeiten sind in `AGENT_LOG.md` dokumentiert.
   Das Skript kompiliert außerdem einen winzigen Passthrough-Präprozessor
   (`scripts/rcpp-shim.rs`), den GNU `windres` auf einer Maschine ohne
   C-Compiler braucht, damit die Windows-Versionsressource (Dateieigenschaften
   → Details) eingebettet werden kann; ohne ihn gelingt der Build ebenfalls,
   nur ohne Versionsmetadaten.

3. Bauen Sie mit cargo und binutils im `PATH`:

   ```powershell
   $env:PATH = "$PWD\target\tools\rcpp-shim;" +
     "$env:USERPROFILE\.cargo\bin;" +
     "$PWD\target\tools\msys2-binutils\extracted\mingw64\bin;" +
     $env:PATH
   cargo build --release
   ```

   Mit einer vollständigen MSYS2-Installation verwenden Sie stattdessen
   `C:\msys64\mingw64\bin` statt des `target\tools\...`-Pfads. Jede Shell, die
   `as.exe`/`dlltool.exe` bereits auflöst, braucht nichts weiter als:

   ```powershell
   cargo build --release
   ```

Einzelne ausführbare Datei:

```text
target\release\minibook-toolkit.exe
```

### Linux-Kompilierungsprüfung

```bash
rustup target add x86_64-unknown-linux-gnu
cargo check --target x86_64-unknown-linux-gnu
```

Native Linux-GUI-Builds können zusätzlich die vom Plattform-Stack benötigten System-Dev-Bibliotheken erfordern. Das Crate wählt das reinrassige Rust-KSNI-Tray-Backend, daher werden GTK-Dev-Bibliotheken von `tray-icon` selbst nicht benötigt.

## Ausführen

```powershell
.\target\release\minibook-toolkit.exe
```

Die App ist ein Tray-Prozess. Sie braucht kein Terminal oder erhöhte Adminrechte.

## Tests und Asset-Erzeugung

```powershell
cargo test
cargo run --release --example generate_icons
```

Das Beispiel regeneriert die PNG-Dateien in `assets/` aus derselben Vektorgeometrie, die zur Laufzeit verwendet wird.

## Konfiguration

Der Standard-Konfigurationspfad folgt der Plattformkonvention. Unter Windows üblicherweise:

```text
%APPDATA%\minibook-toolkit\config.toml
```

Beispiel:

```toml
schema_version = 8
autostart = true
show_widget = false
widget_always_on_top = false
widget_x = 120.0
widget_y = 80.0
agent_mode = false
keep_screen_on = false

# Sleep-/Akku-Guardian-Eskalationsschwellen in Minuten. Null bedeutet „nie".
hibernate_after_sleep_minutes_ac = 0
hibernate_after_sleep_minutes_dc = 120

# Ein-/Aus-Taste und native Deckelaktionen pro Zweig. Systemstandard bedeutet
# „nicht verwaltet": nichts wird geschrieben, gesicherte Originale werden
# wiederhergestellt.
power_button_action_ac = "system_default"
power_button_action_dc = "system_default"
lid_action_ac = "system_default"
lid_action_dc = "system_default"

# Benutzerdefiniertes Deckelverhalten (Userspace, funktioniert solange
# MiniBook Toolkit läuft): system_default / do_nothing / cycle_modes /
# switch_mode / run_command / display_off. lid_custom_mode ist der Modus-Slug
# für switch_mode, lid_custom_command der Shell-Befehl für run_command.
lid_custom_action = "system_default"
lid_custom_mode = "normal"
lid_custom_command = ""

# Welche Live-Datenzeilen Panel und Widget rendern. Alle Vorgaben true.
# Die detaillierten Akku-/GPU-/Speicherzeilen sind Panel-only; das kompakte
# Widget hält bewusst eine kleinere Akku+CPU-Zusammenfassung.
[display]
battery_percent = true
watts = true
time_remaining = true
cpu_load = true
cpu_freq = true
battery_details = true
gpu = true
memory = true
effective_state = true
hardware_telemetry = true

# Pro-Modus-Energiespar-Synchronisation. Vorgaben gezeigt; „none" bedeutet,
# der Modus berührt den System-Energiesparmodus nie.
[modes.eco]
es_preference = "on"

[modes.normal]
es_preference = "none"

[modes.max]
es_preference = "off"

[windows]
eco_scheme = "..."
normal_scheme = "..."
max_scheme = "..."
# Optionaler expliziter Pfad zu ThrottleStop.exe, wenn es nicht im
# benutzerbezogenen winget-Paket-Layout installiert ist. Nur eine
# Erkennungs-Übersteuerung; niemals gebündelt.
# throttlestop_path = "C:\\Tools\\ThrottleStop\\ThrottleStop.exe"
# Automatisch befüllt, solange der Agentenmodus oder ein benutzerdefiniertes
# Deckelverhalten LIDACTION auf null erzwingt oder eine verwaltete native
# Deckelaktion in Kraft ist; die ursprünglichen schemaabhängigen AC/DC-
# Deckelwerte, die auf Wiederherstellung warten. Üblicherweise nicht
# vorhanden/leer.
# [windows.lid_backup]
# 05923c5a-.... = [1, 1]
# Dieselbe Idee für die verwaltete Ein-/Aus-Tastenaktion.
# [windows.power_button_backup]
# 05923c5a-.... = [4, 1]
# Und für die persistenten Agentenmodus-Sleep-Timeout-Schreibvorgänge.
# [windows.agent_sleep_backup]
# 05923c5a-.... = [900, 600]
# Ursprüngliche schemaabhängige RTCWAKE-AC/DC-Werte, solange der Sleep-
# Guardian normale Wake-Timer braucht. Üblicherweise nicht vorhanden/leer.
# [windows.rtcwake_backup]
# 05923c5a-.... = [1, 0]
# Display-Aktualisierungsratenprofil-Zustand, verwaltet über Einstellungen →
# Anzeige und üblicherweise nicht vorhanden. boot_hz = 60 wendet die
# bestätigte Rate nur beim Toolkit-Start erneut an — Windows kann sich den
# letzten Modus unabhängig merken.
# [display_unlock]
# installed_family = "factory"
# confirmed_rates = [60]
# boot_hz = 0
# Exakte Pre-write-Originale für Sleep-Remediations. Diese Felder werden
# durch das UI/Helfer-Protokoll verwaltet und sind üblicherweise nicht
# vorhanden. Das AoAc-Paar unterscheidet „kein Backup existiert" und
# „der Registry-Wert existierte ursprünglich nicht".
# remediation_hibernate_original_enabled = false
# remediation_fast_startup_original_enabled = true
# remediation_aoac_original_present = true
# remediation_aoac_original_value = 0

[hooks]
on_eco = "C:\\Tools\\quiet-profile.cmd"
on_normal = ""
on_max = "C:\\Tools\\cooling-profile.cmd high"
```

Hooks sind optionale benutzerdefinierte Shell-Befehle, die nach einer erfolgreichen Modusumschaltung ausgeführt werden. Sie sind der Erweiterungspunkt für OEM-Werkzeuge oder fortgeschrittene Utilities. Unter Windows wird die Hook-Shell mit `CREATE_NO_WINDOW` gestartet, sodass ein Hook kein aufblitzendes Konsolenfenster öffnet. (Hardware-Zugriff in MiniBook Toolkit selbst existiert nur über den separaten, ausdrücklich eingewilligten Hardware-Dienst aus Runde 9, unten beschrieben — niemals über Hooks, niemals ohne Erhöhung, niemals still.)

Ungültiges TOML wird nicht still ignoriert: Es wird als `config.toml.bad` beiseitegelegt und Vorgaben werden verwendet.

### Hooks mit ThrottleStop verwenden

Der oben beschriebene Begleiter deckt den üblichen Fall ab — eine bestehende ThrottleStop-Installation unsichtbar starten lassen. Modusabhängige Prozess-Orchestrierung bleibt über Hooks verfügbar, wenn gewünscht: Installieren Sie ThrottleStop selbst, halten Sie seine Konfiguration in der eigenen `ThrottleStop.ini` und lassen Sie MiniBook Toolkit diese separate Installation bei Moduswechseln starten oder stoppen.

Beispiel (passen Sie den Pfad an und wählen Sie die Modi selbst):

```toml
[hooks]
# Die separate ThrottleStop-Installation des Benutzers bei Eco starten.
on_eco = "start \"\" \"C:\\Tools\\ThrottleStop\\ThrottleStop.exe\""

# Sie in den anderen Modi stoppen. `exit /b 0` macht einen bereits
# fehlenden Prozess zum No-op statt zum Hook-Fehler.
on_normal = "taskkill /IM ThrottleStop.exe /F >nul 2>&1 & exit /b 0"
on_max = "taskkill /IM ThrottleStop.exe /F >nul 2>&1 & exit /b 0"
```

Anmerkungen:

- Dies ist nur ein Prozess-Orchestrierungsbeispiel, kein empfohlenes thermisches oder Spannungsprofil.
- Hooks laufen unprivilegiert wie MiniBook Toolkit selbst. Das Starten oder Beenden eines erhöhten ThrottleStop aus einem Hook ist durch Windows-Rechte begrenzt; der eingewilligte erhöhte Helfer des Begleiters existiert genau wegen dieser Grenze. Für unbeaufsichtigte Erhöhung verwenden Sie die offiziellen Task-Scheduler-Anleitungen außerhalb von MiniBook Toolkit.

## Hardwarekontrolldienst (Architektur aus Runde 9, gehärtetes Deployment aus Runde 11)

Runde 9 fügt eine optionale, streng einwilligungsbasierte Hardware-Kontrollschicht für das Chuwi MiniBook X (Intel U300) hinzu. Sie existiert als separater privilegierter Windows-Dienst, architektonisch isoliert von der Tray-App:

```
unprivilegierte Tray-UI  →  ACL-geschützte Named Pipe (strenges versioniertes Whitelist-Protokoll)
                         →  Dienst minibook-toolkit-hw  →  signierter PawnIO-Treiber  →  EC / MSR
```

Sicherheitseigenschaften, im Code erzwungen statt in der Dokumentation:

- **Kein beliebiger Hardware-Zugriff überquert die Pipe.** Das Protokoll ist eine feste Whitelist versionierter Operationen mit striktem längenbegrenztem Framing; die Pipe-DACL gewährt SYSTEM/Administrators Vollzugriff und authentifizierten lokalen Benutzern Lese-/Schreibzugriff, Remote-Clients werden abgelehnt. Fehlerhafte Eingaben schließen die Verbindung.
- **Nur hash-pinnierte, signaturgeprüfte Upstream-PawnIO-Module werden geladen.** Die treibererzwungene Signaturprüfung wurde live negativ getestet: ein Modulblob mit einem einzigen umgekippten Bit wird mit `STATUS_INVALID_SIGNATURE (0xC000A000)` abgelehnt.
- **Der Bootstrap der Voraussetzungen ist explizit, gepinnt und auf eine Zustimmung begrenzt.** Der Deploy-Klick lädt zunächst im unprivilegierten Prozess genau zwei gepinnte Upstream-Artefakte herunter — das PawnIO-2.2.0-Installationsprogramm und das Archiv der signierten Module 0.2.12 —, verifiziert ihre SHA-256-Hashes und extrahiert nur `IntelMSR.bin`, `LpcACPIEC.bin` sowie den upstream `COPYING`-Hinweis. Eine UAC-Abfrage startet danach eine geschlossene Hilfsoperation, die das benutzerlokale Staging-Verzeichnis als feindliche Eingabe behandelt, jedes Payload-Byte erneut prüft, PawnIO nur installiert, wenn der Treiberdienst fehlt, eine vorhandene PawnIO-Installation niemals aktualisiert/downgradet/repariert/entfernt, gehärtete Modulkopien schreibt und den Dienst bereitstellt. PawnIO wird als gemeinsam genutzter Kernel-Treiber behandelt und später ebenfalls nicht durch MiniBook Toolkit entfernt. Exakte URLs und Hashes sind Konstanten in `src/hwbootstrap.rs`; der Abschluss wird unabhängig über SCM-Status, exakte Dienst-/Protokollidentität, finale Modulhashes und einen Capabilities-Roundtrip verifiziert statt der Helper-Ausgabe blind zu vertrauen.
- **RAPL-Leistungslimits** (pro Modus, benutzerkonfigurierbare PL1/PL2/Fenster) implementieren einmalige Werks-Baseline-Erfassung vor jedem Schreibvorgang, Readback-Verifizierung jedes Schreibvorgangs, Konfliktverweigerung bei fremden Schreibern (Schreibvorgänge werden ganz abgelehnt, solange ThrottleStop läuft), verifizierte Rückkehr zum Werkszustand bei Reset/Deaktivierung und Post-Resume-Reverifizierung. Beschädigte Baseline-Nachweise deaktivieren Schreibvorgänge statt zu überschreiben.
- **Lüftersteuerung** (Auto-/Quiet-/Balanced-/Performance-Richtlinienklassen — rohes Tastverhältnis ist oberhalb des Controllers nirgends darstellbar) implementiert die vollständige Besitzarchitektur: dauerhafte create-new-Besitzmarkierung, geschrieben vor der ersten Hardware-Schreiboperation, Read-Modify-Write genau eines Steuerbits, Tastverhältnis-Schreibvorgänge begrenzt auf die validierte Menge (null oder 20–88, live in Runde 13 qualifiziert), begrenztes +2/−1-Ramping, das nie den nicht validierten niedrigen Bereich betritt, thermische Notfall-Übersteuerung, gesteuert von der unabhängigen MSR-Paket-Temperatur (niemals einem einzelnen EC-Byte), readback-verifizierte Schreibvorgänge, Erkennung fremder Schreiber mit Freigabe statt Kampf, fail-closed-Freigabe bei Sensorverlust oder Invariantenverletzung, begrenzte idempotente Freigabe mit `release_pending`-Nachweisen, Verwaist-Zustands-Versöhnung beim Start und ein ausdrücklich vom Benutzer bestätigter kontrollierter Wiederherstellungsfluss bei fremdem Besitz. Energieübergänge geben vor dem Standby im Budget des Power-Events frei und reverifizieren nach dem Resume.
- **Mehrstufige Verteidigung unterhalb des Controllers:** Der dienstseitige EC-Schreibpfad whitelistet genau zwei Register, egal was jede höhere Schicht anfordert; der MSR-Schreibpfad whitelistet genau eines.
- **Runde-11-Deployment-Härtung:** Der Service Control Manager führt niemals die Kopie im benutzerbeschreibbaren App-Verzeichnis aus. Das Deployment staget das Laufzeitabbild unter `%ProgramData%\minibook-toolkit\bin\minibook-toolkit-hw.exe`, zeigt die Dienstregistrierung dorthin, entfernt das Laufzeitabbild bei der eingewilligten Dienstentfernung wieder und verweigert das Deployment, wenn eine nicht entfernbare alte Registrierung zwei Broker um dieselbe Hardware konkurrieren ließe.
- **Tastaturhintergrundbeleuchtung ist ein ehrliches Negativ:** Die Untersuchung ergab, dass die Steuerung in internem I2EC-Speicher lebt, der nur auf der verwandten N150-Plattform verifiziert ist, dass selbst Read-only-Beobachtung SuperIO-Konfigurationsschreibvorgänge erfordert und dass das werksseitige signierte Modul, das sie erlaubt, für die Produktion zu breit ist. Die Fähigkeit meldet `NotProbed` mit Grund statt vorzutäuschen, sie werde unterstützt.

**Offline/manueller Artefakt-Fallback.** Der Download ist explizit, muss aber nicht zwingend von der App selbst erfolgen. Wenn GitHub von der Maschine nicht erreichbar ist, laden Sie die exakt gepinnten Dateien anderweitig herunter, prüfen Sie die Hashes aus `src/hwbootstrap.rs`, legen Sie sie als `PawnIO_setup.exe` und `release_0_2_12.zip` in `%TEMP%\minibook-toolkit-pawnio-bootstrap` und klicken Sie dann auf Deploy. Cache-Dateien mit passendem Hash werden wiederverwendet; Abweichungen werden gelöscht oder abgelehnt. Wenn PawnIO bereits installiert ist, wird die Installationsdatei nicht benötigt.

**Validierungsgrenze von 0.18.0.** Der Single-UAC-Bootstrap wurde live als Repair/Update auf einem U300 mit bereits vorhandenem PawnIO 2.x validiert: Der gepinnte Installer lief korrekt nicht, die finalen Modul-Hashes stimmten überein, das Dienstbinary wurde durch 0.18.0 ersetzt und die SCM-/Modul-/IPC-Verifikation bestand. Eine vollständig PawnIO-lose Erstinstallation bleibt der einzige ungetestete Zweig.

**Validierungsstatus, ehrlich:** Der privilegierte Hardware-Pfad wurde auf dem MiniBook X live vor dem Rebranding verifiziert; die vollständige Nachweismatrix steht in `docs/HW_VALIDATION_VERDICT.md`. PawnIO-Signaturerzwingung, MSR-Telemetrie, RAPL-Schreiben/Readback/Wiederherstellung, ThrottleStop-Konfliktverweigerung, EC-Lesevorgänge, Dienstlebenszyklus und die Lüfterbesitz-/Ramping-/Freigabemechanik bestanden alle die kontrollierte On-Hardware-Validierung. Nachhaltige Lüftersteuerung ist wahrheitsgemäß **teilweise/von der Plattform bestritten**: Als das Firmware-Thermomanagement die Steuerung während der Validierung übernahm, verweigerte der Controller korrekterweise den Kampf, gab den Besitz frei, verifizierte die automatische Steuerung und meldete das Ereignis. Runde 11 änderte die Dienstidentität und den Deployment-Pfad. Die umbenannte Install/Update/Deinstall-Kette wurde danach auf der Produktionsmaschine empirisch verifiziert (Runde 25, Nachweise in `AGENT_LOG.md`): frische stille Installation, exakter Pfad-abgleichender Fremdkopienschutz, Beendigung beim Update-über-laufend mit bit-exakter Payload-Wiederherstellung und stille Deinstallation mit vollständiger Bereinigung — alles bestanden. Zwei Pfade bleiben ehrlich ungetestet: die Migration vom früheren power-mode (erfordert eine gestagte Pre-Rebrand-Installation, die auf der Validierungsmaschine nicht mehr existiert) und die interaktive UX der Assistentenseiten.

## Einschränkungen und bekannte Probleme

- Die Windows-Moduserkennung außerhalb der drei `MiniBook Toolkit *`-Schemata ist eine Darstellungsheuristik. Ein Klick auf einen Modus führt immer eine explizite Umschaltung aus.
- Agentenmodus, „Bildschirm wach halten" und das sofortige Display-Ausschalten sind für Windows implementiert. Unter Linux persistieren die Schalter, haben aber derzeit keine Wirkung; logind-Inhibitor-Locks sind die natürliche zukünftige Implementierung.
- Der physische Deckelschließpfad kann nicht aus der Ferne bewiesen werden: Das Schließen des Deckels erfordert jemanden an der Maschine. Was Runde 7 beweist, ist die vollständige Kette bis zum physischen Tastendruck: erfolgreiche Registrierung für `GUID_LIDSWITCH_STATE_CHANGE` beim Start, bytegenaue Broadcast-Parser-Unit-Tests, pro-Zweig-native Aktionen und Force-do-nothing-Auflösung, angewendet und erneut eingelesen über alle Schemata, und vollständige Backup/Wiederherstellungszyklen, die jedes Schema — einschließlich eines fremden, nicht verwandten — in seinen exakten Originalzustand zurückversetzen (vollständige Nachweise in `AGENT_LOG.md`). Das Ende-zu-Ende-Deckelverhalten selbst folgt der dokumentierten `powercfg`/Power-Setting-Benachrichtigungssemantik.
- `ES_AWAYMODE_REQUIRED` wird fehlerfrei festgelegt, aber seine tatsächliche Wirkung (Umwandlung extern eingeleiteten Standbys in Bildschirm-aus-Betrieb) kann ohne absichtliches Schlafenlegen der Maschine nicht verifiziert werden, was in einer Remote-Sitzung nicht wiederherstellbar ist.
- Die physische Ein-/Aus-Taste kann in einer Remote-Validierungssitzung nicht gedrückt werden. Was bewiesen ist, ist der extern erneut eingelesene `PBUTTONACTION`-Wert für jeden unterstützten Wert in jedem MiniBook-Toolkit-Schema; das Verhalten eines realen Drucks folgt der dokumentierten Windows-Semantik, und langes Drücken bleibt unabhängig von der Konfiguration ein Firmware-/EC-Force-off.
- Ein-/Aus-Tastenaktion, Deckelaktionen und der ThrottleStop-Begleiter sind Windows-Funktionen; ihre Menüeinträge sind unter Linux deaktiviert. Unter Linux gehören Ein-/Aus-Taste und Deckel systemd-logind (`HandlePowerKey`/`HandleLidSwitch` in `/etc/systemd/logind.conf`), was das Bearbeiten einer Systemkonfigurationsdatei als root erfordert — bewusst außerhalb des Userspace-Umfangs dieses Dienstprogramms.
- Der Watt-Messwert ist eine Schätzung der Akku-Firmware-Lade-/Entladerate, kein Live-Systemleistungsmesser. Gemessen auf der Runde-7-Maschine (Windows 11 26H2, Intel U300): Bei Netz ist der Wert eine Ladecontroller-Telemetrie, die schrittweise nur aktualisiert wird, wenn das Kapazitätsregister tickt — etwa alle 15–30 s bei 7+ W Ladung, alle paar Minuten im schleichenden Vollakkubereich — und reagiert nicht auf CPU-Last bei Netz in einem 20-Sekunden-Stressfenster. Ein null oder richtungsloser Messwert bedeutet „die Firmware berichtet nicht" und blendet die Anzeige aus, statt eine irreführende Null zu zeigen. Der Entladepfad konnte nicht aus der Ferne gemessen werden (die Maschine war bei jeder Beobachtung am Netz); die Vorzeichenbehandlung folgt der dokumentierten Semantik und ist betragsbasiert, sodass jede Firmware-Konvention korrekt gerendert wird. Die Einstellungs-UI selbst trägt die verkürzte Form dieses Vorbehalts neben dem Schalter.
- Eine benutzerdefinierte App-Aktion beim Ein-/Aus-Tastendruck ist auf aktuellem Windows nicht realisierbar: Das Runde-7-Experiment (dokumentiert in `AGENT_LOG.md`, Probequelle in `examples/displaystate_probe.rs` aufbewahrt) zeigte, dass `GUID_CONSOLE_DISPLAY_STATE`-Benachrichtigungen nie zugestellt werden, selbst wenn sich der Display-Energiezustand ändert, sodass dem entworfenen Mechanismus „Display-Aus-Übergang abfangen" keine Ereignisquelle zur Verfügung steht. Multiklick- oder Druckmusterverhalten bleibt wie immer unmöglich.
- Die ini-Bit-Abbildung des ThrottleStop-Begleiters ist nur gegen ThrottleStop 9.7 verifiziert und muss vor Verwendung mit anderen Versionen revalidiert werden. Er erfordert eine interaktive UAC-Zustimmung pro Lauf und kann nicht unbeaufsichtigt arbeiten. Die Autoerkennung deckt das benutzerbezogene winget-Paket-Layout ab; andere Installationsorte brauchen `windows.throttlestop_path`.
- Der Sleep-/Akku-Guardian ist nur für Windows implementiert. Er kann eine Eskalation nur für einen Standby-Übergang armieren, den er bei laufendem MiniBook Toolkit beobachtet; der Ereignisprotokoll-Import kann die Vergangenheit rekonstruieren, aber nicht rückwirkend einen Timer armieren. Wake-Timer sind Best-effort-Plattformmechanismen, erfordern, dass die `RTCWAKE`-Richtlinie des Schemas normale Timer erlaubt, und sind keine präzisen Echtzeitgarantien.
- Das einzige automatische Arbeitserhaltungs-Veto des Guardians ist Benutzereingabe/Resume-Nachweis. Wie oben dokumentiert, gibt es keine zuverlässige dokumentierte unprivilegierte globale Aktiv-Work-Abfrage; Downloads und Berechnungen laufen im Ruhezustand nicht weiter, daher sollten Benutzer unbeaufsichtigter Aufgaben die entsprechende Schwelle auf null setzen.
- Die Entladungsgenauigkeit ist durch die Kapazitätsquantisierung und den Aktualisierungsrhythmus der Akku-Firmware begrenzt. Eine Sitzung ohne gemessenen Kapazitätsrückgang wird ehrlich als kein gemessener Rückgang markiert, nicht als null Verbrauch.
- Sleep Study ist ein Modern-Standby-eigener Bericht und auf der klassischen S3-Konfiguration der Validierungsmaschine erwartbar nicht verfügbar oder leer. Der Energy-Bericht ist eine echte kurze Kernel-Diagnoseaufzeichnung, am besten im Leerlauf ausgeführt; er kann eine UAC-Zustimmung erfordern, und das Öffnen des resultierenden HTML hängt von der Browser-Zuordnung der Maschine ab.
- Sleep-Remediations-Schreibvorgänge sind seltene ausdrückliche Aktionen, keine kontinuierliche Erzwingung. Jede erfordert eine interaktive UAC-Zustimmung; die AoAc-Remediation erfordert außerdem einen Neustart für die Wirkung. Das Rollback stellt den aufgezeichneten Pre-write-Zustand wieder her, kann aber einen Neustart, den der Benutzer bereits durchgeführt hat, nicht rückgängig machen.
- Akkuentladung im vollständig ausgeschalteten Zustand und Nur-12-V-Laden sind Hardware-/Plattformgrenzen, keine Softwaredefekte, die MiniBook Toolkit beheben kann.
- Die Runde-8-Validierung ist bewusst konservativ: Parser, Journalrekonstruktion, Entscheidungen, Backup-Abbildung und Helfer-Serialisierung sind unit-getestet, und frühe kontrollierte Experimente validierten die Wake/Ruhezustand-Eskalationsnachweiskette. Der finale benutzerbestätigte kontrollierte Test des fertigen UI-gesteuerten Remediations-/Rollback-Flusses steht noch aus; er ist in `AGENT_LOG.md` dokumentiert statt still als erledigt angesehen.
- Hardwaresteuerung erfordert ein unterstütztes Windows-U300-Profil. Live-Tests deckten Lüfterbesitzergreifung und -freigabe ab, keine garantierte nachhaltige Steuerung gegen Firmware-Eingriffe. Siehe `docs/HW_VALIDATION_VERDICT.md`.
- Das Display-Aktualisierungsratenprofil ist Windows-only und auf das erkannte werksseitige CHUWI-MiniBook-X-Panel (U300) beschränkt. Seine `EDID_OVERRIDE`-Registry-Daten **überleben Neustarts und Programmentfernung**, bis sie über Einstellungen → Anzeige entfernt werden — die Neuinstallation des Toolkits und die Verwendung von Remove bleibt der unterstützte Bereinigungspfad. Display-Modi sind Firmware-/Treiberterritorium: Das Toolkit verifiziert, was es schreibt, und bietet eine geschützte Probe mit automatischer 50-Hz-Rückkehr, aber **es gibt keine Hardware-Sicherheitsgarantie** — sichtbare Artefakte bedeuten: Testen beenden, 50 Hz wiederherstellen und das Profil entfernen.
- Ein Tray-App-Upgrade ersetzt nicht das gestagte Hardware-Dienst-Image unter `%ProgramData%`; Dienst-Upgrades und -Entfernung sind separate eingewilligte Schritte in Einstellungen → Hardware.
- Linux hat Kompilierungsabdeckung, aber keine Laufzeit-On-Hardware-Validierung in diesem Workspace.
- Der Autostart-nach-Anmeldung-Pfad wird erstellt und ist inspizierbar, aber die vollständige Neustart-/Anmelde-Validierung war nicht Teil des Entwicklungsmaschinentests, wenn nicht ausdrücklich in `AGENT_LOG.md` vermerkt.
- Das schwebende Widget verwendet ein OpenGL-Fenster (`glow`). Sehr alte oder defekte OpenGL-Treiber können seine Öffnung verhindern; der Tray bleibt die primäre Schnittstelle. Auf dieser Windows/winit-Kombination gehen die über den Viewport-Builder angefragte Anfangsgröße und -position beim Erstellen verloren; MiniBook Toolkit wendet beide nach dem Start erneut an, was empirisch verifiziert ist, aber mit ungewöhnlichen Multi-Monitor-DPI-Setups interagieren kann.
- Die Energiespar-Synchronisation schreibt über die undokumentierte WNF-Zustandspublikation. Es ist derselbe Mechanismus, den die Schnelleinstellungs-Kachel ausführt, und er ist im Feld durch G-Helper erprobt, aber Microsoft kann ihn ohne Ankündigung ändern; ein Fehlschlag wird protokolliert und bricht niemals die Modusumschaltung selbst. Der dokumentierte `GetSystemPowerStatus` `SystemStatusFlag` spiegelt die moderne Energiespar-Aktivierung bei Netz nicht wider (auf der Validierungsmaschine gemessen), daher liest das Produkt stattdessen den Registry-Override und den Kernel-Kanal des effektiven Zustands.
- Die Energiesparwirkung von Eco hängt von der eigenen Energiesparkonfiguration der Maschine ab (Helligkeitsgewicht usw.); MiniBook Toolkit schaltet nur den Systemzustand um, es definiert nicht, was der Energiesparmodus tut.
- Der gemessene Leerlauf-Speicher auf der Windows-Validierungsmaschine war grenzwertig: 50,09 MiB privater Speicher (82,8 MiB Working Set), knapp über dem strengen 50-MiB-Produktziel, obwohl die Leerlauf-CPU mit null gemessen wurde. Dies ist transparent in `AGENT_LOG.md` dokumentiert.
- Barrierefreiheit ist bewusst mehrschichtig: Das Widget legt seinen vollständigen Steuerungsbaum Screenreadern über accesskit offen (gemessen), während das Flyout-Panel und das Einstellungsfenster egui-*Kind-Viewports* sind, für die eframe 0.38 den Barrierefreiheitsadapter überhaupt nicht initialisiert (`init_accesskit` läuft nur für den Root-Viewport — im Framework-Quellcode verifiziert). Daher ist jede Panel- und Einstellungsfunktion im nativen Tray-Menü gespiegelt, das Windows selbst barrierefrei rendert; Screenreader-Benutzer verlieren keine Funktionalität, nur die benutzerdefinierte Fensterpräsentation.
- Die MiniBook-Toolkit-Schemata sind originaltreue Benutzerkopien, keine byteidentischen Klone der Windows-Werksschemata (das werksseitige Balanced hält beispielsweise eine andere Helligkeit); ein externes Umschalten in ein fremdes Schema wird ehrlich als benutzerdefinierter Zustand gezeigt.

## Fahrplan

- Laufzeitvalidierung auf einer oder mehreren Linux-Distributionen.
- Optionale native Windows-Benachrichtigungen bei fehlgeschlagenen Umschaltungen.
- Laufzeitvalidierung des normalen S3-Eskalationszweigs und des Remediations-Rollbacks im benutzerbestätigten kontrollierten Energietest.
- Weitere UI-Sprachen (die Lokalisierungsinfrastruktur ist datengetrieben).

## Autor

Erstellt und gepflegt von [geladons](https://github.com/geladons) als Clean-Room-MIT-lizenziertes Community-Projekt — iterativ mit KI-Agenten entwickelt und auf einem realen CHUWI MiniBook X (U300) validiert; das vollständige Messjournal steht in [`AGENT_LOG.md`](AGENT_LOG.md).

## Lizenz

MIT. Siehe [`LICENSE`](LICENSE).
