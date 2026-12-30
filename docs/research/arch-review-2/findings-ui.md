# raydesk architecture walk: bugs, ranked findings and split plan

Desktop files are in `crates/desktop/src/`. I changed nothing and ran no builds, tests or app. The bugs come from reading the code and its callers, not from reproducing them.

I read `management.rs`, `remote.rs`, `sharing.rs`, `main.rs` and `web/*.js` closely and skimmed the rest. The three state cores (`DesktopHub`, `SessionCore`, `HostSharingCore`) are good deep modules. Most friction and most bugs sit in the glue around them.

## Bugs with triggers (most serious first)

**B1. Host connection errors are never shown while sharing. High.**
- **Trigger:** start sharing, then stop the server or have the owner forget the machine. The host retries every 5 s while the page still says it is sharing and waiting.
- **Cause:** `on_connection_ended` sets `status = "{err} · 5s 后重试"` (`sharing.rs:283-295`). While active, the projection is `MainSharingView::Live` (92-102), which has no status field, and the view passes `String::new()` (2128).
- **History:** it dates from commit 4a51cf7.

**B2. Web: a key can stay held down on the remote. High.**
- **Trigger:** click a session menu row, press Ctrl+Shift+M (or Esc with a popover open), then click the picture. The next `m` or Esc sends key-down but its key-up is swallowed, so it stays held until blur or reset.
- **Cause:** the document keydown handler adds to `suppressedKeys` (`session.js:695-698`), but only a keyup on the video removes it (~732).
- **Fix:** a document-level keyup, about 5 lines.

**B3. Desktop: Enter can connect to the wrong machine. High.**
- **Trigger:** select a device, then have an earlier one in the list forgotten. The selection moves to a different machine.
- **Cause:** `selected_device` is an index that `update_profile` only clamps (`management.rs:~477`). Connecting through the palette also changes `active_org` (~603) without clearing the selection.
- **Fix:** store the device id and switch through `select_org`.

**B4. Web: refresh races. High on the logic; frequency depends on latency.** (`workbench.js:513-529`, `app.js:699-705`)
- **Lost switch:** after create or join, `refresh(id)` is discarded if the 2 s poll starts before it returns. This may make the create-org step in `web_ux.py` flaky.
- **Starvation:** if responses always take over 2 s, every one is superseded.
- **Stale page:** a poll returning after a session opens skips rendering, and the exit refresh can then compare equal.

**B5. Desktop: dropping many files loses some. High.**
- **Trigger:** drop about 40 files.
- **Cause:** drop uses `try_send` on a 32-slot channel (`remote.rs:2399-2407`, `crates/client/src/viewer/mod.rs:91`). The file picker awaits instead (1040-1044). The "传输队列已满" toast is hidden behind the progress card (2113).

**B6. Desktop: ending a session leaves the window fullscreen. High on behaviour, medium on intent.** `disconnect` never exits fullscreen; web does (`session.js:455`). This is a product decision.

**Unconfirmed, each needs a run:**
- Holding Esc closes the popover, then the menu, then sends Esc to the remote (`main.rs:389` has no repeat check).
- `sync_sharing_windows` may briefly open two pills (`sharing.rs:1361-1386`).
- If the window manager closes the consent card, `consent_window` stays set, so "聚焦授权卡" does nothing.

## Findings, ranked by payoff

**1. Flatten the sharing projection. Strong, high confidence.**
- **Where:** `sharing.rs:71-103, 464-510, 1994-2157, 2785-2799`.
- **Friction:** three variants repeat six fields, then the view repacks them into a 13-field `EnrolledStudioProps` with blanks. B1 was lost there.
- **Change:** one `Enrolled { …, status, phase }` rendered directly; delete the props struct.
- **Size:** ~200 lines touched, ~100 fewer.
- **Tests:** a core test can assert that an error while active is visible.

**2. Single-flight web refresh. Strong, high.**
- **Where:** `workbench.js:513-529`, `app.js:699-705, 1104-1113`.
- **Change:** join the in-flight request, remember the preferred org, and report whether the state was rendered. Fixes B4.
- **Size:** ~40 lines.
- **Tests:** three deterministic module tests.

**3. Delete leftovers. Strong, high; ~200 lines.**
- **Desktop:**
  - Icons `link`, `relay`, `gauge`, `more`, `pin`, `sliders`.
  - Embedded `logo.svg` and `desks.svg`, never drawn (`main.rs:26-27`).
  - `BAR_HEIGHT`, `Viewport.window_active`, `set_measured_fps`.
  - The "处理中…" check (`remote.rs:419`) and the hidden percentage text (386-394).
- **Web:** `menuSummary`, `shortResolution`, `showListHeader`.
- **Tests:**
  - `SESSION_BAR_HEIGHT = 0`, `MENU_OVERLAY_PROBE`, ignored `fullscreen` parameters, `_poll_until`, the legacy exports in `native.py`.
  - About 12 "removed element is absent" checks in `web_ux.py`.

**4. State core for the web session overlay. Worth exploring; high confidence in the friction.**
- **Where:** `session.js:250-743`.
- **Friction:** state lives in `view.dataset.*` and closures across ~12 handlers, and the reset list is written twice (403-425, 436-454). B2 lives here.
- **Change:** `createSessionOverlay()` in the style of `workbench.js`, with `connect` as the DOM adapter. It passes the deletion test: removing it would spread the rules back over the handlers.
- **Size:** ~250 lines.
- **Tests:** menu, popover, drag and shortcut rules become testable without a browser.

**5. Tie overlay fields to the overlay. Worth exploring; high on friction, no current bug found.**
- **Friction:** `Desk.dialog_fields` and `palette_query` shadow `hub.overlay` and are cleared by hand at ~10 sites. Palette text is synced three ways (`management.rs:1164, 1192, 1410`).
- **Change:** one close method, and sync only through the observer.
- **Size:** 60-120 lines.

**6. Share repeated GPUI chrome. Worth exploring, medium.**
- **Friction:** ~14 hand-built pills, three identical alert boxes (`main.rs:667`, `management.rs:3098`, `sharing.rs:1950`), and repeated menu rows.
- **Change:** `pill`, `alert` and `menu_row` helpers. Output must stay pixel-identical because the test driver clicks fixed coordinates.
- **Size:** ~400 touched, ~200 fewer.

**7. Settle desktop/web rule differences. Worth exploring; high on the facts; ~20 lines.**
- `Render-Node-02` gives "RN" on desktop and "R2" on web, each asserted by a test.
- 8 ms decode is healthy on one and a warning on the other.
- GiB uses 2 decimals versus 1.
- Desktop allows connecting to offline hosts and web does not (product decision).

**8. Find desktop controls by name in tests. Speculative, medium.**
- **Friction:** `gpui_driver.py:41-355` re-implements the overlay layout a third time.
- **Change:** controls already carry roles and labels, and GPUI has a Linux AccessKit adapter. This needs a spike, since the dev image lacks at-spi.
- **Cheap now:** delete ~110 lines of `test_gpui_driver.py:16-137` that compare numbers with themselves.

## Split plan

**Ground rules**
- Make each move a pure move in its own commit, after B1/finding 1 and finding 3, so you don't move code you are about to delete.
- Rust children can use their parent's private items. Keep the struct and actions in `mod.rs` and put views in child files; child functions called from outside need `pub(super)`. Re-export from `mod.rs` so callers don't change.
- Cores must never import `Desk`. The `Desk`↔feature type cycle already exists and is inherent, because one GPUI entity holds all state.

### `management.rs`

| Target | Items (current lines) |
|---|---|
| `hub.rs`, tests in `hub/tests.rs` | `AccountClient` 84-166, hub types and `DesktopHub` 168-780, `fuzzy_match` 70-82, `palette_entries` 782-841 |
| `management/mod.rs` | `devices()` 2013-2047 |
| `management/rail.rs` | `RailSection` 6-11, `render_rail` 1788-2011 |
| `management/devices.rs` | `device_status_for` and `host_monogram` 13-68, `machines` 2120-2550 |
| `management/device_art.rs` | `mini_desktop_art` 843-1147 |
| `management/members.rs` | `members` 2552-2949 |
| `management/org_menu.rs` | `render_org_menu` 1230-1406, `org_switcher_pill` 2049-2118 |
| `management/palette.rs` | 1150-1228, `render_palette` 1408-1663 |
| `management/dialog.rs` | 1665-1786, `render_dialog` 2951-3222 |

- **Widen:** `edit`, `setup_dialog_fields`, `org_switcher_pill`, `machines`, `members`.
- **Circular risk:** a separate `account.rs` would cycle with the hub through `Action`, so keep `AccountClient` in `hub.rs`.
- **Break up:**
  - `machines` 431: header, empty state, stage, action button, footer.
  - `members` 398: header, metrics, member row, hint bar.
  - `mini_desktop_art` 305: one function per variant.
  - `render_dialog` 272: header, code well, footer.
  - `render_palette` 256: card, one row function per kind.
  - `render_rail` 224: rail button, bottom button.
  - `render_org_menu` 177: org row, action row.

### `remote.rs`

| Target | Items |
|---|---|
| `remote/core.rs` | 16-131, `SessionCore` 172-848, `key_code` and `wheel_steps` 2533-2591, tests |
| `remote/mod.rs` | `Remote`, `Desk` actions 850-1060, `Remote` actions 1062-1195, `handle_pointer_button` 2222-2247 |
| `remote/view.rs` | `render` 2249-2530 |
| `remote/hud.rs` | `format_mbps` and health colours 149-170, perf bar 1197-1300, FAB 1302-1405, transfer toast 2104-2220 |
| `remote/menu.rs` | `render_popup_menu` 1407-1737 |
| `remote/popovers.rs` | `render_active_popover` 1739-2102 |

- **Widen:** views read nine private `SessionCore` fields (`relay`, `decoder`, `decode_ms`, `rtt_ms`, `fps`, `bitrate_kbps`, `items`, `name`, `progress`) and write `fab_hovered` (1355-1357). Add read accessors and one setter instead of making the fields public.
- **Cross-reference:** the sharing core uses `format_bytes` (133-147); move it to `ui.rs`.
- **Break up:**
  - `render_active_popover` 364: frame, keys 1789-1844, clipboard 1845-1922, files 1923-2100.
  - `render_popup_menu` 331: one function per row type.
  - `render` 282: input wiring 2271-2354, waiting card 2355-2398, drop overlay 2465-2501.

### `sharing.rs`

| Target | Items |
|---|---|
| `sharing/core.rs` | 13-31, 39-519, tests 2802-2991 |
| `sharing/mod.rs` | `Sharing` 521-600, `Desk` actions 1227-1599 |
| `floating.rs` | `FloatingAnchor` 33-37, window helpers 602-742 |
| `sharing/pill.rs` | 744-964 |
| `sharing/consent.rs` | 966-1225 |
| `sharing/page.rs` | `render` 1855-2133 |
| `sharing/studio.rs` | `video_options` and `host_preview_stage` 1602-1853, `render_enrolled_studio` 2135-2782 |

- **Circular risk:** keep `sync_sharing_windows` in `mod.rs`; putting it in `floating.rs` creates a cycle with pill and consent.
- **Break up:**
  - `render_enrolled_studio` 648: machine panel 2173-2348, status strip 2350-2552, settings panel 2554-2763.
  - `render` 279: header, pair card 1901-1978.
  - Consent `render` 244, pill `render` 204, `host_preview_stage` 175.

### `main.rs`
- **`ui.rs`:** 37-167, plus `format_bytes`.
- **`login.rs`:** `short_server_label` 169-181 and `login` 491-747 (257 lines: corner button, card, server footer).
- **`desk.rs`:** `Desk` 183-489 and `Render` 750-813. `auth` widens to `pub(crate)`.
- **`main.rs`:** keeps `Assets` (its `include_bytes!` paths are relative), `Diagnostics` and `main`.

### `web/`

**How assets are served**
- Each file needs its own `.route(…, asset!(…))` in `crates/server/src/web.rs`. A missing route compiles and returns 404.
- `verify_assets` (`tests/harness.py:85-97`) lists `web/` but skips directories, so **keep `web/` flat**.
- It only checks MIME for `.png`, and the server sends `nosniff`, so a wrong JS or CSS type breaks the page.
- Add a server unit test that lists `web/` and asserts 200 and MIME for every file.
- CSP is `default-src 'self'`: more files are fine, inline styles and scripts are not.
- Responses are `no-store`, so every page load fetches every file again. That is acceptable at this count.
- `deploy/server.Dockerfile` copies `web/` whole. Packaging names only the logos and `desks.svg`.

**`style.css`** → separate `<link>` tags, in this order (no `@import`):

| File | Lines |
|---|---|
| `base.css` | 1-195, reduced motion 2574-2581 |
| `components.css` | 196-500, toast 2433-2450 |
| `auth.css` | 501-568 |
| `shell.css` | 569-951 |
| `devices.css` | 952-1261 |
| `org.css` | 1262-1444 |
| `session.css` | 1445-2162 |
| `dialogs.css` | 2163-2432 |

Media rules 2456-2572 go to the end of the file that owns each selector. In my scan, only `.icon` and `.is-active` appear in more than one non-media section, so link order must match today's order.

**`app.js`**

| File | Lines |
|---|---|
| `dom.js` | 4-32, 266-271, 293-305; replaces the copies in `session.js` and `transfer.js` |
| `stage_art.js` | `buildStageArt` 34-264 (231 lines; one function per art key) |
| `auth.js` | 307-355 |
| `devices_view.js` | 396-424, 460-575, 707-732, 1051-1092 |
| `org_view.js` | 357-372, 426-458, 577-654 |
| `dialogs.js` | 745-880 |
| `palette_view.js` | 882-1036 |
| `app.js` | the rest: api, workbench, `startSession`, `renderWorkbench`, `refresh`, tabs, boot |

**Circular risk:** views call `startSession`, `edit`, `refresh` and `renderWorkbench`. Have `app.js` pass these in through `mountX({workbench, actions})`. Top-level listeners importing back from `app.js` would hit load-order errors.

**`session.js`**
- `session_layout.js`: 6-113.
- `session_telemetry.js`: 115-248 and 371-401.
- `session_overlay.js`: finding 4.
- `session.js` keeps `connect` (494 lines today): break out peer signalling 475-541, input wiring 700-742, and one `resetView`.

**Stay whole**
- `workbench.js`: `createWorkbench` is 497 lines, but it is one closure over one state with a small interface.
- `index.html`: there is no templating, so splitting it means runtime fetches.
- `transfer_protocol.js`, `input_channel.js`, `transfer.js`: each has one job.

### `tests/`
Keep entry file names; `linux.sh`, the README and `docs/validation.md` refer to test entry points.

- **`gpui_driver.py`** → `gpui_geometry.py` (12-58, 61-362), `gpui_probes.py` (365-402), and the driver. `GpuiDriver` is 512 lines of small methods with one job, so it stays whole. Nine test files import from it.
- **`web_modules.mjs`** → stays the entry, because node and Chromium both load that path. Move out support code (22-112) and one file each for workbench (114-338), session (340-523), input (525-717) and transfer (719-1110). A forgotten import silently skips tests, so assert a minimum count.
- **`web_ux.py`** → `page_checks.py` (29-106), `web_ux_session.py` (109-339, a 231-line function: menu, drag, perf bar, keys, drop), and `web_ux.py` (342-587, 246 lines: auth, org, devices, palette).
- **`perf.py`** → `perf_options.py` (~38-63), `perf_transfer.py` (76-131), `perf_viewers.py` (151-308), `perf_observe.py` (311-511), and `main` (191 lines: setup, naming, thresholds). Keep the sampling loop in `observe` (152 lines) in one piece, because it is timing-sensitive. Do not add `tests/perf/__init__.py`; the directory would shadow `perf.py`. The `tests/perf/check_*.py` scripts don't import `perf.py`.
- **`browser.py`** → `browser_page.py` (helpers 27-217) and `browser.py` (scenarios 220-520). About 14 test files import its helpers, so update them together.
- **`gpui_ux.py`** → `gpui_scenery.py` (40-201) and `main` (287 lines), split into controller and host-sharing parts.

## Leave alone
- **The three cores' logic:** deep and well tested; only move them.
- **`AccountClient`:** a real seam with two adapters.
- **`Presenter` / `NativeSurface`:** a real platform seam.
- **`field.rs`, `x11.rs`, `wayland.rs`, `surface.rs`, `theme.rs`:** long but cohesive.
- **The two `schedule_wake` functions:** similar shape, different rules.
- **`style.css` contents:** I found no unused classes, ids or variables.
- **`deploy/*.sh` and `dev`:** no friction worth a change.

## Suggested order
1. B1 with finding 1, and B4 with finding 2.
2. B2, B3 and B5 as small separate fixes.
3. Finding 3 (deletions).
4. The split: desktop cores first, then desktop views, then web (route test first), then tests.
5. Findings 4 to 7 inside the smaller files.

**Needs the user:** whether ending a session should exit fullscreen (B6), and whether desktop should block connecting to offline hosts (finding 7).
