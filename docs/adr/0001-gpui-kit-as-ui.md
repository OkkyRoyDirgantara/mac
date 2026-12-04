# ADR-0001 — Using `gpui-kit` as the GPUI distribution

| | |
|---|---|
| Status | Accepted (reconfirmed after spike S8) |
| Date | 2026-12-03 |
| Related | [04 Tech stack](../04-tech-stack.md), [03 Architecture §14](../03-architecture.md#14-gpui-tray-and-hotkey-integration) |

## Context

The user chose **Rust + GPUI** (Zed's UI framework). As of December 2026 there are three ways to use GPUI:

1. **`gpui` on crates.io.** Version 0.2.2 was released on 2025-10-22 and has not been updated since. In the Zed repo, GPUI has been split into `gpui`, `gpui_platform`, `gpui_web`, `gpui_macros`, which are not published.
2. **A git dependency on `zed-industries/zed`.** The most up to date, but we would have to pin the commit ourselves. If GPUI sources get mixed (e.g. a third-party component uses a different version), trait mismatch error `E0277` appears.
3. **`gpui-kit`** (formerly `gpui-component`, by Longbridge). Version 0.12.0 (2026-11-30) re-exports `gpui-pre 0.3.15`, a weekly snapshot of Zed. It contains about 80 components (List, VirtualList, Input, Dialog, Sheet, Notification, Tabs, Sidebar, Form, Settings, Theme, TitleBar…), supports Windows/macOS/Linux, is licensed under Apache-2.0, and is used in production apps.

This app needs lists, forms, dialogs, tabs, light/dark themes, and notifications. Building all of that from GPUI primitives takes time that is better spent on the switch engine.

## Decision

Use **`gpui-kit = "=0.12.0"`** as the only source of GPUI. Conditions:
- The version is pinned **exactly** and `Cargo.lock` is committed.
- No other dependency may pull in GPUI from a different source (checked with `cargo tree -d` and `cargo deny`).
- Only the `mca-app` crate depends on GPUI.
- Upgrades happen at most once a month, through a checklist: Win + mac build, view tests, manual smoke test (tray, hotkey, switch).

## Rejected alternatives

| Alternative | Reason for rejection |
|---|---|
| `gpui` 0.2.2 from crates.io | Outdated; API differs from current GPUI (`Application::new()` vs `gpui_platform::application()`); the component ecosystem has moved on |
| Zed git dependency | Burden of pinning & aligning commits ourselves; no component library |
| Other frameworks (egui, iced, Slint, Tauri) | Do not match the user's request |

## Consequences

- (+) Ready-made components, theming, and releases that track Zed regularly.
- (+) If GPUI changes drastically, the impact is limited to `mca-app`.
- (−) Depends on a third party (Longbridge) to publish GPUI snapshots.
- (−) GPUI does not provide a tray, global hotkeys, or hide-to-tray, so extra crates are needed ([ADR-0003](0003-tray-and-hotkeys-outside-gpui.md)).
- (−) GPUI's Windows support is still the least tested (requires a DirectX 11 GPU; weak on ARM64). This is tested in S8.
