# ADR-0003 — Tray & global hotkeys using tauri-apps crates outside GPUI

| | |
|---|---|
| Status | Accepted (reconfirmed after spike S8) |
| Date | 2026-12-03 |
| Related | [03 Architecture §14](../03-architecture.md#14-gpui-tray-and-hotkey-integration), [05 UI/UX §8–9](../05-ui-ux.md#6-tray-menu) |

## Context

The tray and global hotkey features were requested by the user. GPUI provides neither:
- `App` has no tray or global hotkey API. A tray PR to Zed was rejected in 2024.
- On Windows, `Platform::hide()` and `activate()` are no-ops.
- What is available: `remove_window`, `minimize_window`, and `QuitMode::Explicit` (the app stays alive without a window).

On Windows, the GPUI loop (`GetMessageW(None, …)`) processes messages for all windows on the main thread. As a result, Win32 objects created on the main thread, including the hidden windows owned by `tray-icon`/`global-hotkey`, are serviced as well. On macOS, both must also live on the main thread.

## Options

| Option | Pros | Cons |
|---|---|---|
| **A. `tray-icon` 0.28 + `muda` 0.22 + `global-hotkey` 0.11 on the GPUI main thread**, events via `set_event_handler` → `async-channel` → `cx.spawn` | Mature, actively maintained crates (tauri-apps); native menus; cross-platform | No official example of integration with GPUI yet (proven in S8) |
| B. `gpui-tray` 0.3 (based on the GPUI event loop) | Natural integration | Compatibility with `gpui-pre 0.3.15` is uncertain; single maintainer; does not cover hotkeys |
| C. GPUI fork (`rgpui`, `fc-gpui`, `adabraka-gpui`) | Tray/hotkey already built in | Leaves the `gpui-kit` path; risk of conflicting GPUI sources |
| D. Separate helper process for the tray | Isolated from GPUI | Two processes, extra IPC, more complicated to package |

## Decision

Use **option A**. Option B is the first fallback and D the second if S8 fails. Implementation rules:

1. The tray, menu, and hotkeys are created **inside the `run` callback** (main thread), and the objects are kept for as long as the app is alive.
2. Event handlers only send a `UiEvent` to the channel. No heavy work in the handler, because the tray menu has its own modal loop.
3. A `cx.spawn` task receives the events and dispatches GPUI actions.
4. **Hide-to-tray** = `remove_window` + `QuitMode::Explicit`. Application state lives in `AppModel`, outside the window.
5. **Showing again** = create a new window, then call `SetForegroundWindow` (Windows) on its HWND right after the hotkey/tray-click input, because Windows only allows bringing a window to the foreground while there is user input.
6. macOS: *Accessory* activation policy by default.
7. Hotkeys are debounced. `RegisterHotKey` failures are reported to the UI.

## Consequences

- (+) The tray/hotkey features use the most widely used crates in the Rust desktop ecosystem.
- (+) No GPUI fork is needed.
- (−) There is a bit of "glue" code that depends on per-OS details of the GPUI loop, so it must be retested on every `gpui-kit` upgrade.
- (−) Recreating the window (instead of hiding it) is slightly slower. Still acceptable for a small window.
