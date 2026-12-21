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
crates/rf-services/          the network side, headless and portable (no GPUI)
  src/config.rs              services.toml: root, port, sign-in, read-only
  src/server.rs              start / stop, the tokio thread
  src/routes.rs              /api/info /api/list /api/download /api/upload /api/mkdir /api/delete
  src/page.rs                the small page a phone's browser opens
  src/auth.rs                Basic Auth + Argon2
  src/fs.rs                  the root guard (no .., no drive, no symlink out) + listing
  src/discovery.rs           mDNS _rustyfiles-webshare._tcp.local.
  src/client.rs              browsing another device's server

Write requests (`upload`, `mkdir`, `delete`) also carry `X-RustyFiles: 1`:
Basic Auth may be cached by a browser, a header of our own cannot come from
another site's page.

crates/rf-app/src/services/  the UI (GPUI, in the app's own palette)
  runtime.rs                 server and discovery in a process-wide static (they outlive the page)
  view.rs                    ServicesView (a Location::Service tab)
  header.rs                  state, address + copy, Start/Stop, Settings, Refresh
  devices.rs                 Available Devices
  remote.rs                  one device's folders and files
  forms.rs                   the settings and sign-in dialogs (prompt::show_form bodies)
  widgets.rs                 the page's small pieces
```

The server does not stop when the Services tab is left or closed: it lives in
the static of `runtime.rs` until the app quits (or Stop is pressed).

## Hooks into upstream files (the only ones)

Keep this list exact: every rebase reads it.

| File | What is ours |
|---|---|
| `Cargo.toml` | `crates/rf-services` in `members`, and the workspace dependency |
| `crates/rf-app/Cargo.toml` | `rf-services.workspace = true` |
| `crates/rf-app/src/lib.rs` | `mod services;` |
| `crates/rf-core/src/history.rs` | `Location::Service(String)`: its `parent`, `title`, `from_shell_name` (`rustyfiles:service:<id>`), and one test |
| `crates/rf-app/src/folder_view.rs` | the `services` field, the tab icon, the render branch, two page exclusions (`tc_list`, the scroll handle) |
| `crates/rf-app/src/workspace.rs` | `session_text`, `one_tab_per_window`, and the sidebar block between `SN-BEGIN services` / `SN-END services` |
| `crates/rf-app/locales/ar.json` | the Arabic texts of the Services page, appended as id → text |

`ar.json` is the one locale file edited. The ids are the FNV-1a 32 of the English
source texts (rf-i18n's `key_id`); they are not in `_source.json`, so
`python scripts/i18n_check.py` reports them as unknown ids for `ar` only. That is
expected: the other 48 languages fall back to English.

## Updating from upstream

```powershell
git checkout main
git fetch upstream
git merge --ff-only upstream/main      # main is a mirror; never commit here
git push origin main

git checkout sn-features
git rebase main                        # our commits go on top
# resolve conflicts using the hook table above, then:
cargo test -p rf-services -p rf-core
cargo build --release -p rf-app
git push --force-with-lease origin sn-features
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
