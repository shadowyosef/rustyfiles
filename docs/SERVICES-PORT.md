# Porting the Services crate to a newer upstream tree

The Services feature (Web Share, Device Sync, System, Azkar, DocFetcher and
Sync) lives in `crates/rf-services-app`.  The app-side glue is deliberately
small and lives in `crates/rf-app/src/services_bridge.rs` plus the hook lines
listed below.  The services pages still call the paths they used when they
were inside `rf-app` (`crate::prompt`, `crate::theme`, `crate::text_menu`,
`crate::workspace::refresh_places_everywhere`, …); the compatibility modules
at the crate root forward those calls to the host bridge.

## Copy these files

From this fork into the newer upstream tree:

- `crates/rf-services-app/` (all files, including `Cargo.toml`)
- the support crates it depends on:
  - `crates/share-core/`
  - `crates/rf-sysmon/`
  - `crates/rf-azkar/`
  - `crates/rf-sync/`
  - `crates/rf-device-sync/`
  - `crates/rf-docfetcher/`

Do **not** copy this fork's `Cargo.lock`; let cargo regenerate it in the newer
tree.

## One-step install into a newer upstream tree

Run `apply-services-port.cmd` (or pass a folder: `apply-services-port.cmd "C:\path\to\rustyfiles-main"`).
It copies the seven crates above into the target `crates\` folder, then applies
`patches\services-hooks-rustyfiles-main.patch` when the target is the newer
upstream snapshot (with the dock language button) or
`patches\services-hooks.patch` for the `138cbdba5` baseline, whichever applies
cleanly first.  Re-running it is safe when Services are already installed.

The script defaults to `D:\app\rustyfiles-main (1)\rustyfiles-main`.

## Apply the bridge patch

```powershell
git apply --3way patches/services-hooks.patch
```

The patch was generated against upstream `138cbdba5` but is small and
self-contained; on a newer upstream use `--3way` (or `git apply --reject`) and
keep the fork's hunk beside upstream's changes in `Cargo.toml`,
`crates/rf-app/src/prompt.rs`, `folder_view.rs` and `workspace.rs`.

It adds:

| File | What is added |
|---|---|
| `Cargo.toml` | `crates/rf-services-app` and the support crates in `members` |
| `crates/rf-app/Cargo.toml` | `rf-services-app` dependency and `rf-sysmon` for the System dock segment |
| `crates/rf-app/src/lib.rs` | `services_bridge` / `services` / `shelf_send` modules, `services_bridge::install()` before the first window, and service autostart calls |
| `crates/rf-app/src/services_bridge.rs` | `rf_services_app::host::Host` implementation for the app palette, prompt dialogs, text-menu input and sidebar places refresh |
| `crates/rf-app/src/prompt.rs` | shared dialog types re-exported from `rf-services-app`, plus the fork's prompt behavior |
| `crates/rf-core/src/history.rs` | `Location::Service(String)`, its shell-name round trip, title/parent arms and test |
| `crates/rf-app/src/folder_view.rs` | the retained `ServicesView`, tab icon, page exclusions and render branch |
| `crates/rf-app/src/workspace.rs` | sidebar Services block, Web Share title-bar toggle, session name and one-tab rule |
| `crates/rf-app/src/dock/right.rs` | System dock segment |
| `crates/rf-app/src/shelf_view.rs`, `shelf_send.rs` | Device Sync send from the Shelf |
| `crates/rf-ui/src/icons.rs`, `crates/rf-ui/assets/icons/{film,phone,reply}.svg` | icons used by the service pages |
| `crates/rf-settings/src/lib.rs` | DocFetcher's local data directory fallback |
| `crates/rf-app/src/i18n_en.rs`, `crates/rf-app/locales/ar.json` | the fork's English pairs and existing Arabic Services strings |
| `installer.iss` | optional fork installer with Web Share / Device Sync firewall rules |

Excluded on purpose: `crates/rf-app/src/disk_dupes.rs` (an unrelated fork UI
change) and generated files (`Cargo.lock`).

## Host contract

`rf-services-app` never reaches back into `rf-app` directly.  Its
`host::Host` trait provides only:

- `palette_for_window` — the app's current `theme::Palette` subset
- `prompt_show`, `prompt_show_with_checks`, `prompt_show_form`,
  `prompt_show_secret` — the app's dialogs, using the shared prompt types
- `text_menu_input` — the app's dialog text-menu input
- `refresh_places_everywhere` — refreshes the sidebar places after a change

`rf-app` installs its implementation once at the start of `run_ui`, before the
first GPUI window opens.  If another host embeds the crate, it must call
`rf_services_app::host::install(...)` with its own implementation first.

## Verify

```powershell
scripts\cargo-guard.cmd check -p rf-services-app -p rf-app
scripts\cargo-guard.cmd test -p rf-services-app
scripts\cargo-guard.cmd test -p rf-core
scripts\cargo-guard.cmd test -p rf-app --lib
```

For a real window use a throwaway settings folder so the user's real settings
are never touched:

```powershell
$env:RUSTYFILES_CONFIG_DIR = "C:\temp\rustyfiles-port-check"
$env:RUSTYFILES_MULTI_INSTANCE = "1"
scripts\cargo-guard.cmd run -p rf-app --bin rustyfiles
```

The Services sidebar, `Location::Service` tabs, Web Share start/stop, Device
Sync and the System/Azkar/DocFetcher/Sync pages should behave as they do in
this fork.
