# ADR-0002 — Hybrid mode: Swap as the core, Parallel as an option

| | |
|---|---|
| Status | Partially superseded by [ADR-0005](0005-launcher-as-default-mode.md): the default mode is now Launcher (own folder), and profile folders on Windows are no longer in `%APPDATA%` |
| Date | 2026-12-03 |
| Related | [02 Research §6](../02-claude-desktop-research.md#6-multi-instance---user-data-dir), [03 Architecture §8 & §10](../03-architecture.md#8-switch-engine-swap-mode) |

## Context

There are four ways to use several Claude Desktop accounts on one computer:

| Approach | Summary |
|---|---|
| **Swap** | Close Claude, swap the login artifacts in the default data dir, open it again. One account active at a time |
| **Parallel** | Run Claude with a different `--user-data-dir` per account. Several accounts active at the same time |
| Separate OS users | Each account in a different Windows/macOS user |
| App patching | Modifying Claude (e.g. a launcher that patches the app) |

Facts from the research:
- **Swap** works on all install types and needs no special Claude feature. Its risk lies in the details of how files are written: `config.json.journal`, `Cookies-journal`, and token rotation.
- **Parallel** requires MSIX ≥ 3.1623.0 (regression in 2.42304.x) and has several limitations:
  - An MSIX update closes all instances and reopens only the default one.
  - The login deep link can end up in another instance.
  - Only one Cowork is possible.
  - Each data dir takes up space and runs its own MCP.
- Separate OS users are too heavy for everyday account switching.
- App patching violates the project's principles (non-goal).

The user chose **Hybrid**.

## Decision

- **Swap is the core mode** and is part of the MVP (Phase 1) on Windows and macOS.
- **Parallel is a per-profile option** in Phase 3, with a version gate and limitation warnings in the UI.
- Both modes share the same engine, manifest, and vault:
  - Restore/Capture are written as functions that take a *target data dir*, so they are used by both Swap (the default data dir) and Parallel (`instances/<id>`).
  - On Windows, the `Local State` of a parallel data dir is seeded from the default data dir so that the `os_crypt` key is the same and logins can be moved between modes without decryption.
  - **An account lives in only one place.** Conversion moves the login; it does not copy it.
  - Swap only closes the default instance and never touches parallel instances.

## Rejected alternatives

| Alternative | Reason |
|---|---|
| Swap only | Does not serve the consultant persona who needs two accounts side by side |
| Parallel only | Fragile against Claude updates, requires a specific MSIX version, and Cowork is limited. Not suitable as the only mode |
| Separate OS users | Poor experience; cannot be automated reasonably |
| App patching | Out of scope and risky |

## Consequences

- (+) The MVP can ship sooner with the most stable mode.
- (+) Users who need side-by-side accounts are still served.
- (−) Two launch paths and instance identification have to be maintained.
- (−) There are additional invariants (one account in one place, `Local State` seeding) that must be tested (S7, conversion crash-injection).
