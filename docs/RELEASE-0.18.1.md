# MiniBook Toolkit 0.18.1

This hotfix makes the main control center discoverable. The first external user feedback showed that the application could look like “only a tray banner”: the quick panel existed, but the path to the real control window was hidden behind a small Settings action. 0.18.1 makes the primary window the primary click.

## Tray interaction model

- **Left-click the tray icon** — open or focus the control center. If the window is minimized, it is restored first.
- **Right-click the tray icon** — toggle the quick-controls panel.
- **Shift+right-click** — open the classic native menu as the explicit rendering-independent fallback.
- The tray tooltip now states the left/right-click model directly.
- The native menu now starts with **Open control center**; advanced power-user entries remain available under **Advanced settings**.
- If the custom panel viewport never reaches its renderer, the panel closes and the native menu is opened as a best-effort fallback instead of leaving the user without a control surface.

## First-run and surface copy

- Finishing the first-run wizard now opens the control center instead of apparently vanishing into the tray.
- The final wizard page explicitly explains left-click, right-click and Shift+right-click.
- The panel Settings button tooltip now says that it opens the control center.
- The widget's visible **Open** action now opens the control center directly.

## Validation

- 502/502 Windows tests passed.
- Linux-target compile check passed.
- Live validation ran in isolated validation safe mode beside the untouched production installation: left click opened the control center, minimized-window restore worked, plain right click toggled the fully rendered panel, the panel Settings button opened the control center, the first-run finish action worked, and the widget Open action worked.
- Overflow-flyout validation passed: the multiline tray tooltip was exposed, Shift+right-click opened the native menu at the correct overflow position, its first item opened the control center, and closing the menu did not strand foreground ownership.
- No fan, RAPL, machine-power or hardware-service behavior changed in this release. The 0.18.0 validation boundary still applies: a completely PawnIO-less first install requires validation in a sacrificial environment and was not revalidated here.
- The exact installer artifact below was tested over a running 0.18.0 copy: exit 0, the old process was terminated, both installed executables matched the release hashes byte-for-byte, and the 0.18.1 application restarted successfully. Its left-click control-center path was smoke-tested on the installed production copy. Read-only IPC to the already-deployed 0.18.0 service still reported all prerequisite capabilities available; Settings may offer the explicit repair/update path because the service image is exactly versioned.

## Windows installer

`minibook-toolkit-0.18.1-setup.exe` (4,309,869 bytes)

SHA-256: `E766767C9CF80346F72C485C6038398A2FF1316C1AB061F3104382875DFC92F4`

The installer is unsigned, so SmartScreen may warn. It installs only for the current user and does not itself install the hardware service.
