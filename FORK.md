# The Shadow fork of rustyfiles

This fork adds the **Services** section to the sidebar, with **Web Share** in it:
a small file server for the other devices on the local network (phone, another
PC), discovered over mDNS, with Basic Auth, read-only by default.

Everything is under `sn:`-prefixed commits on the `sn-features` branch.
`main` mirrors upstream and carries nothing of ours.

- Upstream: https://github.com/gelenmedya/rustyfiles
- Fork: https://github.com/shadowyosef/rustyfiles

## Where the feature lives

```
crates/share-core/           Shadow Notch's Web Share engine, vendored whole
  src/                       server, router, API, auth, sessions, uploads,
                             archives, thumbnails, WebDAV, discovery
  web/                       the full web page (HTML/CSS/JS) a phone opens
  tests/                     its own tests

crates/rf-device-sync/        Device Sync core (byte-for-byte shared with Shadow Notch)
crates/rf-sysmon/            the System monitor (CPU, RAM, disks, network, quota),
                             headless and portable (no GPUI)
crates/rf-azkar/             Azkar's engine: adhkar, tasbih, routines, daily
                             counters, reminders and their schedule (no GPUI)
crates/rf-services-app/src/services/ the UI of the Services feature (GPUI, in the app's own palette)
  lib.rs                     the crate root; compatibility modules forward to the rf-app host
  host.rs                    the Host trait and its process-wide installation
  runtime.rs                 the Web Share server and preferences (web-share.toml) in a static
  device_sync_runtime.rs     Device Sync server/client runtime, settings, trust store, auto-connect
  device_sync_lan.rs         UDP discovery beacon and LAN client helpers
  device_sync_nearby.rs      nearby/trusted device actions and mutual pairing
  device_sync_peers.rs       legacy PIN peers persistence (peers.toml) and selected device
  device_sync_actions.rs     UI actions for Device Sync
  device_sync_page.rs        Device Sync service page state and routing
  device_sync_control.rs     paired device control screen
  device_sync_storage.rs     dual-pane storage browser UI
  device_sync_storage_ops.rs storage file operations (list/read/write/mkdir/rename/delete)
  device_sync_clipboard.rs   clipboard history UI (local/remote tabs)
  device_sync_this.rs        this-device settings panel
  device_sync_info.rs        DeviceInfo collection (battery/storage/network/uptime)
  device_sync_forms.rs       Device Sync dialogs
  view.rs                    ServicesView (a Location::Service tab)
  header.rs                  Web Share's state, address + copy/open, Start/Stop, Settings, Refresh
  share_page.rs              QR, shared folders, available devices
  share_client.rs            browsing another device's server (login, roots, list, download, upload)
  remote_page.rs             that device's folders drawn inside the app
  sync.rs                    folder sync: the setup, the plan (pure, tested) and the run
  system_runtime.rs          the monitor, its preferences (system.toml) and the quota in a static
  system_page.rs             the System page (metrics in the user's order)
  system_forms.rs            the System settings dialog
  azkar_runtime.rs           the Azkar store, counters and due reminders in a static
  azkar_page.rs              the Azkar page (counters, routines, reminders)
  azkar_forms.rs             the Azkar settings dialog
  azkar_island.rs            the reminder island window (and the toast it can post)
  firewall.rs                Windows Firewall private-profile rule helper (UAC)
  forms.rs                   the settings dialog (prompt::show_form body)
  qr.rs                      the QR code of an address or a pairing text
  widgets.rs                 the page's small pieces
```

The server does not stop when the Services tab is left or closed: it lives in
the static of `runtime.rs` until the app quits (or Stop is pressed).

## Hooks into upstream files (the only ones)

Keep this list exact: every rebase reads it.

| File | What is ours |
|---|---|
| `Cargo.toml` | `crates/rf-services-app` and its support crates in `members` |
| `crates/rf-app/Cargo.toml` | `rf-services-app` and `rf-sysmon` (the System dock segment) |
| `crates/rf-app/src/lib.rs` | `mod services_bridge;`, `pub use rf_services_app::services;`, `mod shelf_send;`, `services_bridge::install()` in `run_ui`, and service autostart calls |
| `crates/rf-app/src/services_bridge.rs` | the `rf_services_app::host::Host` implementation (palette, dialogs, text menu, places refresh) |
| `crates/rf-app/src/prompt.rs` | dialog types re-exported from `rf-services-app` and the fork's prompt behavior |
| `crates/rf-core/src/history.rs` | `Location::Service(String)`: its `parent`, `title` (Web Share / Link), `from_shell_name` (`rustyfiles:service:<id>`), and one test |
| `crates/rf-app/src/folder_view.rs` | the `services` field, the tab icon, the render branch, two page exclusions (`tc_list`, the scroll handle) |
| `crates/rf-app/src/workspace.rs` | `session_text`, `one_tab_per_window`, the Web Share title-bar toggle, and the sidebar block between `SN-BEGIN services` / `SN-END services` |
| `crates/rf-app/src/dock/right.rs` | the System dock segment |
| `crates/rf-app/src/shelf_view.rs`, `shelf_send.rs` | Device Sync send from the Shelf |
| `crates/rf-ui/src/icons.rs`, assets | the `Film`, `Phone` and `Reply` icons |
| `crates/rf-settings/src/lib.rs` | DocFetcher's local data directory fallback |
| `crates/rf-app/src/i18n_en.rs` | the English pairs of the Services texts |
| `crates/rf-app/locales/ar.json` | the Arabic texts of the Services page, appended as id → text |
| `patches/services-hooks.patch`, `patches/services-hooks-rustyfiles-main.patch`, `apply-services-port.cmd`, `docs/SERVICES-PORT.md` | the same hooks as patches for the two upstream baselines, the one-step installer, and the porting steps |

`ar.json` is the one locale file edited. The ids are the FNV-1a 32 of the English
source texts (rf-i18n's `key_id`); they are not in `_source.json`, so
`python scripts/i18n_check.py` reports them as unknown ids for `ar` only. That is
expected: the other 48 languages fall back to English.

## Known notes

- `ar.json` gets ids that are not in `_source.json` (our own English keys), so
  `python scripts/i18n_check.py` reports them as unknown ids for `ar` only. The
  other 48 languages fall back to English.
- `notch-link`'s `transport::tests::pairing_through_the_relay` is timing-flaky
  when the whole suite runs in parallel (it passes alone): it is the vendored
  test, not changed here.
- Link carries pairing, clipboard, files, screen / camera frames, media keys,
  calls and SMS, remote input (a switch, off by default) and a relay setting.
  Module sync is shown as a notice only.
- Device Sync (`rf-device-sync`) is the fork's own protocol: PIN pairing, a
  token after it, shared folders read and written both ways, and clipboard
  texts both ways (sensitive ones never logged or stored on disk).
- A folder sync is set up from a device's open folder (direction, conflicts,
  deletions; the exclusions are the usual ones: `.git`, `node_modules`,
  `target`, `$RECYCLE.BIN`, `System Volume Information`). Its remote side signs
  in with the page's session; a password-protected device is synced after it is
  opened in the app once.

## What is not there yet

- The System service's taskbar surfaces (a tray icon, a floating widget, the Dock):
  its settings and page are there, the four places are the next step.
- Opening an HTTPS share inside the app: the self-signed certificate is not
  trusted by the HTTP client. Use the browser, or map a drive.
- Mapping a drive over HTTPS: Windows WebDAV and the self-signed certificate.
- Trying the pairing against a real phone: no device is reachable from here.

## Updating from upstream

The first update (19876a06, 153 commits) was done as a merge and verified:
`cargo check -p rf-app` clean and the whole rf-app suite green (2086 tests).
The conflicts were only in `Cargo.toml` (the members list), `Cargo.lock`
(taken from upstream, then regenerated by cargo), `rf-core/src/history.rs`,
`rf-app/src/folder_view.rs` and `rf-app/src/workspace.rs` (our arms kept
beside upstream's new ones).

```powershell
git checkout main
git fetch upstream
git merge --ff-only upstream/main      # main is a mirror; never commit here
git push origin main

git branch backup-before-merge sn-features   # a way back
git checkout sn-features
git merge main                        # one conflict resolution, no force push
# resolve conflicts using the hook table above, then:
cargo check -p rf-app
cargo test -p rf-app --lib
cargo build --release -p rf-app
git push origin sn-features
```

`git config rerere.enabled true` helps with the same conflict at the next rebase.

## Trying it

```powershell
cargo run --release -p rf-app --bin rustyfiles
```

In the app: the sidebar's **Services** → **Web Share** → **Settings**
(folder, port 47800, user name and password) → **Start Server**.
On the phone, open the address shown in the header (same Wi-Fi).

Windows Firewall asks about inbound connections the first time. If it was
blocked, allow it for private networks (administrator):

```powershell
netsh advfirewall firewall add rule name="rustyfiles Web Share" dir=in action=allow protocol=TCP localport=47800 profile=private
```

Basic Auth over plain HTTP is readable by anyone on the same network: fine on a
trusted home LAN, not on public Wi-Fi. HTTPS is a later step.

## Tests

```powershell
cargo test -p rf-services        # config, path guard, auth, ranges, page, HTTP end to end
cargo test -p rf-core           # the Location arms
```

## DocFetcher (`crates/rf-docfetcher`)
- **Crate:** `crates/rf-docfetcher` (Tantivy full-text index + parsers for DWG, PDF, Office, Text).
- **Service files:** `crates/rf-services-app/src/services/docfetcher_runtime.rs`, `crates/rf-services-app/src/services/docfetcher_page.rs`.
- **Hooks:** `Cargo.toml` (workspace member), `crates/rf-app/Cargo.toml` (`rf-services-app` dependency), `crates/rf-services-app/src/services/mod.rs` & `view.rs` (service routing), `crates/rf-app/src/workspace.rs` (`sb-docfetcher` inside `SN-BEGIN services` / `SN-END services`).
