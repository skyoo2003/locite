---
name: verify-airgap
description: Model-check Locite's Air-Gap promise (no request leaves while Air-Gap is ON, turning ON never hangs on a download, and ON survives a relaunch) with TLA+ over every interleaving of toggles, requests, DB-write failures, and crashes. Use it when a change touches AirGapGuard, net::Client::get, set_air_gap, Db::set_setting / Db::setting, startup guard loading in lib.rs, or makes set_air_gap async or adds another caller of set_enabled.
---

# Verify the Air-Gap model

`tests/airgap/AirGap.tla` is a small TLA+ model of Air-Gap mode. TLC checks every order in which these can happen: the user flipping the switch, outbound requests, DB writes that fail, and the app quitting or crashing at any step. Unit tests check one order per test. This model checks all of them, within the bounds below.

## The rules

| Check | Plain rule | Harm if broken |
| --- | --- | --- |
| `CheckedOnlyWhenOff` | While the guard is ON, no request passes `AirGapGuard::check`. | Network traffic with Air-Gap ON (absolute rules 1–2). |
| `NoSendAfterOnAck` | Once `set_air_gap(true)` has returned Ok, no request leaves until the user turns Air-Gap OFF. | The user sees "ON" but a request still goes out. |
| `NoBodyAfterOnAck` | Once `set_air_gap(true)` has returned Ok, no response body is still being read. | A model download keeps streaming after the user sees "ON". |
| `OnSurvivesRestart` | If the user was last told ON, the relaunched app is ON. | The app silently relaunches with the network open. |
| `OnReturns` (temporal property) | Turning ON, by a toggle or by the end of a lift, returns even if a server stalls a body forever: in-flight requests are cancelled, not waited for. | The switch hangs with the toggle Mutex held, and the UI never shows ON. The four rules above still pass in that case, because the user is never told ON. |

## Does my change touch this?

Covered code, last confirmed against the model at commit **`24f4785`**:

| Model action | Code |
| --- | --- |
| `ToggleStart` / `ToggleWrite` / `ToggleWriteFails` / `ToggleStore` | `src-tauri/src/security/airgap.rs` `AirGapGuard::set_enabled` (persist, then `on.send_replace`), called from `src-tauri/src/commands.rs` `apply_air_gap` by `set_air_gap` and by the quick-search palette command `AirGapOn` (ON only) |
| `LiftStart` / `LiftRestore` / `LiftDrain` | `AirGapGuard::lift` (count + 1, memory OFF, nothing saved) and `Lift::drop` (count - 1; the last one sets memory to the saved row through `AirGapGuard::saved_on`, then drains like an ON toggle), both under the `toggle` Mutex, which holds the count. `commands::lifted` wraps `download_model`, `check_for_update`, and `install_update` in one. The `Lifts` constant lets two overlap. |
| `ToggleDrain` | `AirGapGuard::set_enabled` with `on = true`: waits on `drained` until `in_flight` is 0, then returns |
| `ToggleWrite` is one atomic step | `src-tauri/src/storage/db.rs` `Db::set_setting_durable`: one upsert under the `writer` Mutex, committed with `fullfsync` on, which is turned off again before the Mutex is released |
| `RequestCheck` | `src-tauri/src/net.rs` `Client::get`: `self.guard.begin(purpose, host, hop)?`, which counts the request in `in_flight`, then calls `check`. Each redirect hop is another `RequestCheck`, after the previous hop's `InFlight` is dropped. |
| `RequestSend` | `Client::get`: the `send()` branch of the `tokio::select!` completes. The returned `Body` keeps the `InFlight`. Callers: `rag/models.rs` (model files) and `update.rs` `fetch` (update manifest and archive), both reading through `Body::chunk` |
| `BodyDone` | `Body::chunk` returns None, or the caller drops the `Body` |
| `RequestCancel` | `Client::get` or `Body::chunk`: the `turned_on()` branch of the `tokio::select!` wins, and the `InFlight` drop decrements `in_flight` |
| `Restart`, `Init` | `src-tauri/src/lib.rs` `builder` setup: `AirGapGuard::load(&db)`, which is ON unless the row is `"0"` (`Db::setting`) |
| `TogglesSerialized = TRUE` | `AirGapGuard::set_enabled` holds the `toggle` Mutex across the write, the store, and the drain, so two calls never overlap, whoever calls them. `lift` and `restore` take the same Mutex. |
| `Fairness` | `RequestCancel` is weakly fair because every caller keeps awaiting `Client::get` or `Body::chunk`, and both race `turned_on` (the contract in `AirGapGuard::begin`'s doc). `BodyDone` is not fair: a server may stall. `ToggleDrain` and `LiftDrain` are weakly fair: the `drained` Condvar wakes on every `InFlight` drop. |
| `LiftSaved = FALSE` | `lift` writes nothing to the DB. The user's choice (`intent`) stays ON while the UI (`uiOn`) shows OFF for the download. |

To see whether a change touches covered code:

```sh
git diff 24f4785 -- src-tauri/src/security/airgap.rs src-tauri/src/net.rs src-tauri/src/commands.rs src-tauri/src/lib.rs src-tauri/src/storage/db.rs src-tauri/src/rag/models.rs src-tauri/src/update.rs
```

Look for these changes in the diff: a new caller of `set_enabled`, `begin`, or `Client::get`, a change to the order inside any of them, a request path that skips the `turned_on` race, a new cache of the mode, a new way to read the setting at startup, or a write of the `airgap_enabled` row that does not go through `set_enabled` (other `storage/` modules can call `upsert_setting`, so also search there). A change elsewhere in those files, such as a new table in `db.rs`, does not need a model change.

## Run

```sh
tests/airgap/run.sh        # about 40 s; -v also prints each counterexample
```

It needs Java 11 or later. The first run downloads `tla2tools.jar` v1.7.4 into `~/.cache/locite-tla/` and checks its SHA-256. The script checks each invariant, and each name listed under `PROPERTIES`, separately on `AirGap.cfg`.

Bounds: 3 toggles with any ON/OFF values, 2 overlapping lifts per launch, 2 requests, 2 relaunches, and any starting row (`none`, `"0"`, `"1"`). Each row of output is `PASS` or `FAIL`, followed by `ok` when it matches the `EXPECTED` table in `run.sh`. Exit code 0 means everything matched.

Wider bounds, measured once at `9a1c26f` with the four invariants together: 3 requests (2.07M states, 7 s), 4 toggles (2.30M, 10 s), 3 lifts (1.47M, 6 s), and all three at once (34.7M, 166 s). All passed. Three requests in `AirGap.cfg` take the full run from 36 s to 2 min 43 s, mostly in `OnReturns`, so the default stays at 2. Rerun a wider copy of the config after a change to the toggle Mutex, the drain, or the redirect loop.

Read each result with the pstack `/statechart` skill. A violation comes out as its shortest path in plain words, and a pass comes out as a chart. If its TLC install fails, give it the jar that `run.sh` downloaded through its `TLA2TOOLS` and `JAVA` environment variables. The model has about 453k states, which is over the chart budget, so expect bug paths only. To get a full chart, run it on a copy of the config with smaller bounds.

## Ways to make the model fail

Each fix below holds up one invariant. Undo it, or flip the constant, to check that the model can still fail.

1. **`NoSendAfterOnAck`.** `set_enabled(true)` cancels in-flight requests through `turned_on` and returns only once `in_flight` is 0, so a request that passed the check while OFF cannot go out after the user sees ON. Removing the `ToggleDrain` wait fails this invariant.
2. **`OnSurvivesRestart` with overlapping toggles.** Without the `toggle` Mutex, OFF and ON both start, ON writes `"1"`, OFF writes `"0"`, OFF stores, and ON stores, so the UI shows ON but the relaunch loads `"0"`. Setting `TogglesSerialized = FALSE` fails this invariant and `NoSendAfterOnAck`.
3. **`OnSurvivesRestart` across a crash mid-download.** `lift` changes memory only, so a crash during a download still relaunches ON when that is the user's choice. Setting `LiftSaved = TRUE` fails this invariant in three steps (lift, crash, relaunch OFF). Removing `LiftDrain`'s wait fails `NoSendAfterOnAck`.

## Real bug or modeling error?

When a row reads `UNEXPECTED`:

1. Run `run.sh -v`, or `/statechart`, and write the path as steps in code terms, using the table above.
2. Replay those steps against the real code, one step per action. Use a scratch test in `src-tauri/src/security/airgap.rs` or `net.rs` that calls `set_enabled`, `check`, and `AirGapGuard::load` in that order. For races, use threads with a temporary pause where the model splits a step, as in finding 2. Delete the scratch test afterwards.
3. If the code really takes those steps, it is a real bug. Report it with the path, and do not weaken the invariant.
4. If the code cannot take those steps, the model is wrong. Typical causes are an action that is atomic in the model but split in the code, or the reverse, or a missing guard. Fix the model so that it points at the code, and say what you changed.

`ERROR` means TLC failed, for example on a parse error or a missing `UNCHANGED` variable. The script prints the TLC output.

## Updating the model for an intended change

1. Change the matching action in `AirGap.tla`. Keep one model action per atomic step in the code, and keep the code-map comment at the top of the spec up to date.
2. Run `run.sh`. Update `EXPECTED` only for a result whose change you can explain. Never update it to silence a failure that you have not explained.
3. Check that the model can still fail. In a scratch copy, break the code path that the change touched and run `run.sh`. For example, make `RequestCheck` ignore `mem` (which must fail `CheckedOnlyWhenOff`), or make `ToggleWrite` leave `disk` unchanged (which must fail `OnSurvivesRestart`), or let `RequestCancel` fire only from `"checked"`, as if `Body::chunk` stopped racing `turned_on` (which must fail `OnReturns` and nothing else). The break must be caught.
4. Update the coverage table and the sync commit above. Move the commit forward only after you have confirmed that the model describes the covered code at that commit.

## Not covered

Each item is out of the model for a reason, and most are checked elsewhere.

- Host and scheme checks, and the purpose-to-host table. These are pure functions, so unit tests cover every case (`check_matrix`, `each_purpose_redirects_only_to_its_own_cdn_host`, and `blocked_requests_never_reach_reqwest`).
- Whether content, queries, or paths reach a request (absolute rule 1). The model tracks no data. `Client::get` takes no body and sets only a `Range` header. Its URL comes from `models/catalog.json`, compiled in with `include_str!`, or from the update manifest, never from what the user types or indexes. The catalog test checks that every URL starts with `https://huggingface.co/`.
- Network calls that bypass `net::Client`, including tauri-plugin-updater's own client. `scripts/check-net-usage.sh` covers them textually and through `cargo tree`.
- Whether a link opens the browser or shows a QR code. `desktop::air_gap_on` reads the saved row through `saved_on`, not the guard, and the browser is not `net::Client`. `a_link_shows_its_qr_code_while_a_download_lifts_air_gap` in `src-tauri/src/lib.rs` tests it.
- A failed `AirGapGuard::load` at startup. `lib.rs` calls `desktop::exit_storage_failed`, which shows the storage alert and exits before `net::Client` exists, so no requests happen.
- SQLite durability itself. The model assumes that a committed write survives a relaunch, power loss included. `set_setting_durable` commits the row with `fullfsync` (`F_FULLFSYNC` on macOS, where a plain `fsync` leaves it in the drive's cache), and the writer runs `checkpoint_fullfsync` so a checkpoint does not reopen the gap. Other writes skip the flush: it costs about 4 ms a commit. `a_durable_setting_is_saved_and_later_commits_skip_the_drive_flush` in `db.rs` checks the row and the pragmas. Whether the drive honors the flush is outside the app.
- Bounds beyond 3 toggles, 2 lifts, 2 requests, and 2 relaunches in the routine run. See the wider runs under Run. A redirect chain counts one request per hop.
- A caller that holds a `Body` and stops polling it. Fairness assumes every caller keeps driving its request, as `models.rs` and `update.rs` do. A new caller must too. `turning_air_gap_on_stops_a_download_mid_body` in `rag/models.rs` tests the real path.
