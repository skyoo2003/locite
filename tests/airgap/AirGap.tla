---------------------------- MODULE AirGap ----------------------------
(* Air-Gap mode against concurrent requests, toggles, overlapping lifts, and app restarts.
   The code map and the assumptions are in .claude/skills/verify-airgap/SKILL.md.

   Code steps that are one atomic step here:
   - ToggleWrite  = Db::set_setting_durable, one statement under the writer Mutex  (storage/db.rs)
   - ToggleStore  = on.send_replace; an OFF toggle then returns Ok         (security/airgap.rs)
   - ToggleDrain  = an ON toggle waits for in_flight == 0, then returns Ok (security/airgap.rs)
   - LiftStart    = AirGapGuard::lift under the toggle Mutex: count + 1, memory OFF, nothing saved
                    (download_model, check_for_update, install_update via `lifted`, commands.rs)
   - LiftRestore  = Lift::drop under the toggle Mutex: count - 1; the last one sets memory := the
                    saved row
   - LiftDrain    = the last lift restoring ON waits for in_flight == 0, still under the Mutex
   - RequestCheck = AirGapGuard::begin: in_flight += 1, then check         (net.rs Client::get)
   - RequestCheck also covers each redirect hop: get drops the hop's InFlight, then begins the next
   - RequestSend  = reqwest send wins the select; Body keeps the InFlight  (net.rs Client::get)
   - RequestCancel = turned_on wins the select; InFlight drops             (net.rs get, Body::chunk)
   - BodyDone     = the body is read to its end or dropped; InFlight drops (net.rs Body)
   - Restart      = AirGapGuard::load: ON unless the row is "0"            (lib.rs setup) *)
EXTENDS Naturals

CONSTANTS
    Toggles,          \* set_air_gap calls
    Requests,         \* Client::get calls
    Lifts,            \* network actions the user clicked, each lifting Air-Gap while it runs
    MaxRestarts,
    TogglesSerialized, \* TRUE: the AirGapGuard.toggle Mutex is held across write, store, and drain
    LiftSaved         \* TRUE: the lift writes "0" like a toggle (the code before restore existed)

VARIABLES
    disk,     \* the "airgap_enabled" settings row: "none" (never written), "0", or "1"
    mem,      \* AirGapGuard.enabled
    tpc,      \* per toggle: "idle" | "write" | "store" | "drain" | "done"
    tval,     \* per toggle: the value the user asked for
    lpc,      \* per lift: "idle" | "lifted" | "drain" | "done"
    lifts,    \* live lifts: the count the toggle Mutex holds
    rpc,      \* per request: "idle" | "checked" (in flight) | "receiving" (sent, body in flight) | "blocked" | "sent"
    restarts,
    uiOn,     \* what the UI shows now: OFF while a lift runs
    intent,   \* what the user chose: the result of the last set_air_gap that returned Ok
    passedWhileOn,   \* a check let a request through while the guard was ON
    sentAfterOnAck,  \* a request left while the user was told ON and had not asked for OFF
    onLostOnRestart  \* a relaunch came up OFF while the user had chosen ON and had not asked for OFF

vars == <<disk, mem, tpc, tval, lpc, lifts, rpc, restarts, uiOn, intent, passedWhileOn, sentAfterOnAck, onLostOnRestart>>

Load(d) == d /= "0"
Busy(t) == tpc[t] \in {"write", "store", "drain"}
NoTurnOffPending == \A t \in Toggles : ~(Busy(t) /\ ~tval[t])
\* The UI shows ON and no request to turn it OFF is in flight.
UserExpectsOn == uiOn /\ NoTurnOffPending
\* The user's own choice is ON, whatever a lifted download shows meanwhile.
UserChoseOn == intent /\ NoTurnOffPending
\* Who holds the toggle Mutex: a toggle between start and done, or a lift's restore draining.
MutexFree == TogglesSerialized => (\A u \in Toggles : ~Busy(u)) /\ \A l \in Lifts : lpc[l] /= "drain"
InFlight == \E r \in Requests : rpc[r] \in {"checked", "receiving"}

Init ==
    /\ disk \in {"none", "0", "1"}
    /\ mem = Load(disk)
    /\ tpc = [t \in Toggles |-> "idle"]
    /\ tval \in [Toggles -> BOOLEAN]
    /\ lpc = [l \in Lifts |-> "idle"]
    /\ lifts = 0
    /\ rpc = [r \in Requests |-> "idle"]
    /\ restarts = 0
    /\ uiOn = mem
    /\ intent = mem
    /\ passedWhileOn = FALSE
    /\ sentAfterOnAck = FALSE
    /\ onLostOnRestart = FALSE

\* The user flips the switch and set_air_gap starts.
ToggleStart(t) ==
    /\ tpc[t] = "idle"
    /\ MutexFree
    /\ tpc' = [tpc EXCEPT ![t] = "write"]
    /\ UNCHANGED <<disk, mem, tval, lpc, lifts, rpc, restarts, uiOn, intent, passedWhileOn, sentAfterOnAck, onLostOnRestart>>

\* set_enabled persists first.
ToggleWrite(t) ==
    /\ tpc[t] = "write"
    /\ disk' = IF tval[t] THEN "1" ELSE "0"
    /\ tpc' = [tpc EXCEPT ![t] = "store"]
    /\ UNCHANGED <<mem, tval, lpc, lifts, rpc, restarts, uiOn, intent, passedWhileOn, sentAfterOnAck, onLostOnRestart>>

\* The DB write fails: set_air_gap returns Err and nothing changes.
ToggleWriteFails(t) ==
    /\ tpc[t] = "write"
    /\ tpc' = [tpc EXCEPT ![t] = "done"]
    /\ UNCHANGED <<disk, mem, tval, lpc, lifts, rpc, restarts, uiOn, intent, passedWhileOn, sentAfterOnAck, onLostOnRestart>>

\* Then it updates memory. OFF returns Ok here, so the UI shows OFF. ON goes on to drain.
ToggleStore(t) ==
    /\ tpc[t] = "store"
    /\ mem' = tval[t]
    /\ uiOn' = IF tval[t] THEN uiOn ELSE FALSE
    /\ intent' = IF tval[t] THEN intent ELSE FALSE
    /\ tpc' = [tpc EXCEPT ![t] = IF tval[t] THEN "drain" ELSE "done"]
    /\ UNCHANGED <<disk, tval, lpc, lifts, rpc, restarts, passedWhileOn, sentAfterOnAck, onLostOnRestart>>

\* ON returns Ok only once no request is in flight, so the UI shows ON.
ToggleDrain(t) ==
    /\ tpc[t] = "drain"
    /\ ~InFlight
    /\ uiOn' = TRUE
    /\ intent' = TRUE
    /\ tpc' = [tpc EXCEPT ![t] = "done"]
    /\ UNCHANGED <<disk, mem, tval, lpc, lifts, rpc, restarts, passedWhileOn, sentAfterOnAck, onLostOnRestart>>

\* The user clicks a network action. Memory goes OFF and the UI says so; the user's choice
\* stays ON. Lifts overlap, so one may start while another runs.
LiftStart(l) ==
    /\ lpc[l] = "idle"
    /\ MutexFree
    /\ lifts' = lifts + 1
    /\ mem' = FALSE
    /\ uiOn' = FALSE
    /\ disk' = IF LiftSaved THEN "0" ELSE disk
    /\ lpc' = [lpc EXCEPT ![l] = "lifted"]
    /\ UNCHANGED <<tpc, tval, rpc, restarts, intent, passedWhileOn, sentAfterOnAck, onLostOnRestart>>

\* The action ended, however it ended. Only the last live lift puts the saved row back in force,
\* so a toggle made meanwhile wins and one lift ending never cancels another.
LiftRestore(l) ==
    /\ lpc[l] = "lifted"
    /\ MutexFree
    /\ lifts' = lifts - 1
    /\ IF lifts' = 0
       THEN /\ mem' = IF LiftSaved THEN TRUE ELSE Load(disk)
            /\ disk' = IF LiftSaved THEN "1" ELSE disk
            /\ lpc' = [lpc EXCEPT ![l] = IF mem' THEN "drain" ELSE "done"]
       ELSE /\ lpc' = [lpc EXCEPT ![l] = "done"]
            /\ UNCHANGED <<disk, mem>>
    /\ UNCHANGED <<tpc, tval, rpc, restarts, uiOn, intent, passedWhileOn, sentAfterOnAck, onLostOnRestart>>

\* Restoring ON returns once nothing is in flight; the UI says Air-Gap is on again.
LiftDrain(l) ==
    /\ lpc[l] = "drain"
    /\ ~InFlight
    /\ uiOn' = TRUE
    /\ lpc' = [lpc EXCEPT ![l] = "done"]
    /\ UNCHANGED <<disk, mem, tpc, tval, lifts, rpc, restarts, intent, passedWhileOn, sentAfterOnAck, onLostOnRestart>>

\* Scheme and host checks are pure and unit-tested, so only the mode matters here.
RequestCheck(r) ==
    /\ rpc[r] = "idle"
    /\ rpc' = [rpc EXCEPT ![r] = IF mem THEN "blocked" ELSE "checked"]
    /\ passedWhileOn' = (passedWhileOn \/ (mem /\ rpc'[r] = "checked"))
    /\ UNCHANGED <<disk, mem, tpc, tval, lpc, lifts, restarts, uiOn, intent, sentAfterOnAck, onLostOnRestart>>

RequestSend(r) ==
    /\ rpc[r] = "checked"
    /\ rpc' = [rpc EXCEPT ![r] = "receiving"]
    /\ sentAfterOnAck' = (sentAfterOnAck \/ UserExpectsOn)
    /\ UNCHANGED <<disk, mem, tpc, tval, lpc, lifts, restarts, uiOn, intent, passedWhileOn, onLostOnRestart>>

\* The body ends, or the caller drops it. Nothing more leaves for this request.
BodyDone(r) ==
    /\ rpc[r] = "receiving"
    /\ rpc' = [rpc EXCEPT ![r] = "sent"]
    /\ UNCHANGED <<disk, mem, tpc, tval, lpc, lifts, restarts, uiOn, intent, passedWhileOn, sentAfterOnAck, onLostOnRestart>>

\* Air-Gap is ON, so turned_on resolves: a request is dropped before it leaves, a body mid-read.
RequestCancel(r) ==
    /\ rpc[r] \in {"checked", "receiving"}
    /\ mem
    /\ rpc' = [rpc EXCEPT ![r] = "blocked"]
    /\ UNCHANGED <<disk, mem, tpc, tval, lpc, lifts, restarts, uiOn, intent, passedWhileOn, sentAfterOnAck, onLostOnRestart>>

\* Quit or crash at any point, then relaunch. In-flight work is gone; the DB row survives.
Restart ==
    /\ restarts < MaxRestarts
    /\ restarts' = restarts + 1
    /\ mem' = Load(disk)
    /\ uiOn' = Load(disk)
    /\ intent' = Load(disk)
    /\ onLostOnRestart' = (onLostOnRestart \/ (UserChoseOn /\ ~Load(disk)))
    /\ tpc' = [t \in Toggles |-> "idle"]
    /\ tval' \in [Toggles -> BOOLEAN]
    /\ lpc' = [l \in Lifts |-> "idle"]
    /\ lifts' = 0
    /\ rpc' = [r \in Requests |-> "idle"]
    /\ UNCHANGED <<disk, passedWhileOn, sentAfterOnAck>>

\* All calls finished; stutter so TLC does not report a deadlock.
Done ==
    /\ \A t \in Toggles : tpc[t] = "done"
    /\ \A l \in Lifts : lpc[l] = "done"
    /\ \A r \in Requests : rpc[r] \in {"blocked", "sent"}
    /\ UNCHANGED vars

Next ==
    \/ \E t \in Toggles : ToggleStart(t) \/ ToggleWrite(t) \/ ToggleWriteFails(t) \/ ToggleStore(t) \/ ToggleDrain(t)
    \/ \E l \in Lifts : LiftStart(l) \/ LiftRestore(l) \/ LiftDrain(l)
    \/ \E r \in Requests : RequestCheck(r) \/ RequestSend(r) \/ BodyDone(r) \/ RequestCancel(r)
    \/ Restart
    \/ Done

\* The code drives every request it began: a caller awaits Client::get or Body::chunk, and both
\* race turned_on. So a cancel that stays possible happens, and a drain that stays possible ends.
\* BodyDone gets no fairness: a server may stall a body forever.
Fairness ==
    /\ \A r \in Requests : WF_vars(RequestCancel(r))
    /\ \A t \in Toggles : WF_vars(ToggleDrain(t))
    /\ \A l \in Lifts : WF_vars(LiftDrain(l))

Spec == Init /\ [][Next]_vars /\ Fairness

-----------------------------------------------------------------------------
\* While Air-Gap is ON in the guard, no request passes the check.
CheckedOnlyWhenOff == ~passedWhileOn

\* Once the user is told Air-Gap is ON, no request leaves the app until they turn it OFF.
NoSendAfterOnAck == ~sentAfterOnAck

\* Once the user is told Air-Gap is ON, no response body is still being read (that is traffic too).
NoBodyAfterOnAck == ~(UserExpectsOn /\ \E r \in Requests : rpc[r] = "receiving")

\* If the user's last choice was ON, a relaunch keeps it ON, even mid-download.
OnSurvivesRestart == ~onLostOnRestart

\* Turning ON returns without waiting for a body to end: in-flight requests are cancelled.
\* A relaunch also ends the wait. A lift's restore of ON ends the same way.
OnReturns ==
    /\ \A t \in Toggles : tpc[t] = "drain" ~> tpc[t] /= "drain"
    /\ \A l \in Lifts : lpc[l] = "drain" ~> lpc[l] /= "drain"
=============================================================================
