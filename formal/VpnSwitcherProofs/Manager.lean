/-
  Formal verification of `src/manager.rs` and `src/tray.rs` state machine:
  - Mutual exclusion: no successful `switchToWarp` or `switchToProton` can
    leave both WARP and ProtonVPN active simultaneously.
  - Fail-safe: if disconnecting the currently active VPN fails, the switch
    aborts without connecting the other VPN (no accidental double tunnel).
  - Memory preservation: switching ProtonVPN -> WARP -> ProtonVPN reconnects
    to the exact remembered server.
  - `disconnectAll` clears active tunnels while preserving `lastProton`,
    so the next `toggle` reconnects to the remembered server.
  - `toggle` target matches `VpnTray::menu` quick action in every state.
  - `iconStateFor` faithfully reflects `ActiveVpn` and switching status.
-/

namespace VpnSwitcherProofs.Manager

inductive WarpState where
  | connected
  | connecting
  | disconnected
  | error
  deriving DecidableEq, Repr

def WarpState.isActive : WarpState → Bool
  | .connected | .connecting => true
  | .disconnected | .error => false

inductive ActiveVpn where
  | warp
  | proton
  | both
  | none
  deriving DecidableEq, Repr

def computeActiveVpn (w : WarpState) (protonConnected : Bool) : ActiveVpn :=
  match w.isActive, protonConnected with
  | true, true => .both
  | true, false => .warp
  | false, true => .proton
  | false, false => .none

inductive IconState where
  | warp
  | proton
  | off
  | switching
  | both
  deriving DecidableEq, Repr

def iconStateFor (switching : Bool) (active : ActiveVpn) : IconState :=
  if switching then .switching
  else
    match active with
    | .warp => .warp
    | .proton => .proton
    | .both => .both
    | .none => .off

inductive VpnKind where
  | warp
  | proton
  deriving DecidableEq, Repr

structure SystemState where
  warp : WarpState
  proton : Option String
  lastProton : Option String
  lastActive : Option VpnKind
  deriving DecidableEq, Repr

structure BackendOutcomes where
  protonDisconnectOk : Bool
  warpConnectOk : Bool
  warpDisconnectOk : Bool
  protonConnectResult : Option String
  fallbackServer : Option String
  deriving DecidableEq, Repr

structure SwitchResult where
  ok : Bool
  target : VpnKind
  server : Option String
  deriving DecidableEq, Repr

/-- Exact transition model of `VpnManager::run_switch_to_warp`. -/
def runSwitchToWarp (st : SystemState) (out : BackendOutcomes) : SystemState × SwitchResult :=
  let (st1, discOk) :=
    match st.proton with
    | some srv =>
      let stRec := { st with lastProton := some srv, lastActive := some .proton }
      if out.protonDisconnectOk then ({ stRec with proton := none }, true)
      else (stRec, false)
    | none => (st, true)
  if !discOk then
    (st1, { ok := false, target := .warp, server := none })
  else if st.warp == .connected then
    ({ st1 with lastActive := some .warp }, { ok := true, target := .warp, server := none })
  else if out.warpConnectOk then
    ({ st1 with warp := .connected, lastActive := some .warp },
     { ok := true, target := .warp, server := none })
  else
    (st1, { ok := false, target := .warp, server := none })

def resolveTargetProton (st : SystemState) (explicit : Option String) (out : BackendOutcomes) :
    Option String :=
  match explicit with
  | some s => some s
  | none => st.lastProton.orElse (fun _ => out.fallbackServer)

/-- Exact transition model of `VpnManager::run_switch_to_proton`. -/
def runSwitchToProton (st : SystemState) (explicit : Option String) (out : BackendOutcomes) :
    SystemState × SwitchResult :=
  let target := resolveTargetProton st explicit out
  let (st1, discOk) :=
    if st.warp.isActive then
      if out.warpDisconnectOk then ({ st with warp := .disconnected }, true)
      else (st, false)
    else (st, true)
  if !discOk then
    (st1, { ok := false, target := .proton, server := target })
  else
    match st.proton with
    | some active =>
      if target.isNone || target == some active then
        ({ st1 with lastProton := some active, lastActive := some .proton },
         { ok := true, target := .proton, server := some active })
      else
        match out.protonConnectResult with
        | some srv =>
          ({ st1 with proton := some srv, lastProton := some srv, lastActive := some .proton },
           { ok := true, target := .proton, server := some srv })
        | none =>
          (st1, { ok := false, target := .proton, server := target })
    | none =>
      match out.protonConnectResult with
      | some srv =>
        ({ st1 with proton := some srv, lastProton := some srv, lastActive := some .proton },
         { ok := true, target := .proton, server := some srv })
      | none =>
        (st1, { ok := false, target := .proton, server := target })

/-- Exact transition model of `VpnManager::toggle`. -/
def toggle (st : SystemState) (out : BackendOutcomes) : SystemState × SwitchResult :=
  if st.warp.isActive then
    runSwitchToProton st none out
  else if st.proton.isSome then
    runSwitchToWarp st out
  else
    match st.lastProton with
    | some last => runSwitchToProton st (some last) out
    | none => runSwitchToWarp st out

/-- Exact transition model of `VpnManager::disconnect_all`. -/
def disconnectAll (st : SystemState) (out : BackendOutcomes) : SystemState × Bool :=
  let st1 :=
    match st.proton with
    | some srv =>
      let stRec := { st with lastProton := some srv }
      if out.protonDisconnectOk then { stRec with proton := none } else stRec
    | none => st
  let st2 :=
    if st.warp.isActive && out.warpDisconnectOk then
      { st1 with warp := .disconnected }
    else
      st1
  let pOk := !st.proton.isSome || out.protonDisconnectOk
  let wOk := !st.warp.isActive || out.warpDisconnectOk
  ({ st2 with lastActive := none }, pOk && wOk)

/-- Exact model of `VpnTray::menu` quick action target (lines 173–195 of `src/tray.rs`). -/
def trayQuickTarget (st : SystemState) : VpnKind × Option String :=
  match computeActiveVpn st.warp st.proton.isSome with
  | .warp | .both => (.proton, none)
  | .proton => (.warp, none)
  | .none =>
    match st.lastProton with
    | some last => (.proton, some last)
    | none => (.warp, none)

/-! ### Target-preservation helper lemmas -/

private theorem runSwitchToWarp_target (st : SystemState) (out : BackendOutcomes) :
    (runSwitchToWarp st out).2.target = .warp := by
  unfold runSwitchToWarp
  cases st.proton <;> cases out.protonDisconnectOk <;>
    cases st.warp <;> cases out.warpConnectOk <;> rfl

private theorem runSwitchToProton_target (st : SystemState) (explicit : Option String)
    (out : BackendOutcomes) :
    (runSwitchToProton st explicit out).2.target = .proton := by
  unfold runSwitchToProton
  cases st.warp <;> cases out.warpDisconnectOk <;>
    cases st.proton <;> cases out.protonConnectResult <;>
    simp only [WarpState.isActive, Bool.false_eq_true, Bool.not_true, Bool.not_false,
               ite_true, ite_false] <;>
    repeat (first | rfl | split)

/-! ### Mutual exclusion & fail-safe theorems -/

theorem switch_to_warp_mutual_exclusion (st : SystemState) (out : BackendOutcomes)
    (hok : (runSwitchToWarp st out).2.ok = true) :
    let st' := (runSwitchToWarp st out).1
    st'.warp = .connected ∧ st'.proton = none := by
  unfold runSwitchToWarp at hok ⊢
  cases hp : st.proton <;> cases hw : st.warp <;>
    cases hpd : out.protonDisconnectOk <;> cases hwc : out.warpConnectOk <;>
    simp_all

theorem switch_to_warp_never_both (st : SystemState) (out : BackendOutcomes)
    (hok : (runSwitchToWarp st out).2.ok = true) :
    let st' := (runSwitchToWarp st out).1
    computeActiveVpn st'.warp st'.proton.isSome = .warp := by
  have ⟨hw, hp⟩ := switch_to_warp_mutual_exclusion st out hok
  simp [computeActiveVpn, hw, hp, WarpState.isActive]

theorem switch_to_warp_preserves_last_proton (st : SystemState) (out : BackendOutcomes)
    {srv : String} (hp : st.proton = some srv)
    (hok : (runSwitchToWarp st out).2.ok = true) :
    (runSwitchToWarp st out).1.lastProton = some srv := by
  unfold runSwitchToWarp at hok ⊢
  cases hw : st.warp <;> cases hpd : out.protonDisconnectOk <;>
    cases hwc : out.warpConnectOk <;> simp_all

theorem switch_to_warp_failsafe_no_double_tunnel (st : SystemState) (out : BackendOutcomes)
    {srv : String} (hp : st.proton = some srv) (hfail : out.protonDisconnectOk = false) :
    (runSwitchToWarp st out).2.ok = false ∧ (runSwitchToWarp st out).1.warp = st.warp := by
  simp [runSwitchToWarp, hp, hfail]

theorem switch_to_proton_mutual_exclusion (st : SystemState) (explicit : Option String)
    (out : BackendOutcomes) (hok : (runSwitchToProton st explicit out).2.ok = true) :
    let st' := (runSwitchToProton st explicit out).1
    st'.warp.isActive = false ∧ st'.proton.isSome = true := by
  unfold runSwitchToProton at hok ⊢
  cases hw : st.warp <;> cases hwd : out.warpDisconnectOk <;>
    cases hp : st.proton <;> cases hpc : out.protonConnectResult <;>
    dsimp only [WarpState.isActive] at hok ⊢ <;>
    simp_all <;>
    split at hok <;> simp_all

theorem switch_to_proton_never_both (st : SystemState) (explicit : Option String)
    (out : BackendOutcomes) (hok : (runSwitchToProton st explicit out).2.ok = true) :
    let st' := (runSwitchToProton st explicit out).1
    computeActiveVpn st'.warp st'.proton.isSome = .proton := by
  have ⟨hw, hp⟩ := switch_to_proton_mutual_exclusion st explicit out hok
  simp [computeActiveVpn, hw, hp]

theorem switch_to_proton_failsafe_no_double_tunnel (st : SystemState) (explicit : Option String)
    (out : BackendOutcomes) (hw : st.warp.isActive = true) (hfail : out.warpDisconnectOk = false) :
    (runSwitchToProton st explicit out).2.ok = false ∧
    (runSwitchToProton st explicit out).1.proton = st.proton := by
  simp [runSwitchToProton, hw, hfail]

/-! ### Round-trip memory & disconnect theorems -/

theorem toggle_roundtrip_proton_warp_proton
    (srv : String) (lastActive : Option VpnKind) (lastProton : Option String)
    (w : WarpState) (hw : w.isActive = false)
    (out : BackendOutcomes)
    (hpd : out.protonDisconnectOk = true)
    (hwc : out.warpConnectOk = true)
    (hwd : out.warpDisconnectOk = true)
    (hpc : out.protonConnectResult = some srv) :
    let st0 : SystemState := { warp := w, proton := some srv, lastProton, lastActive }
    let (st1, r1) := toggle st0 out
    let (st2, r2) := toggle st1 out
    r1.ok = true ∧ st1.warp = .connected ∧ st1.proton = none ∧ st1.lastProton = some srv ∧
    r2.ok = true ∧ st2.warp = .disconnected ∧ st2.proton = some srv ∧ r2.server = some srv := by
  cases w <;> simp [WarpState.isActive] at hw <;>
    simp [toggle, runSwitchToWarp, runSwitchToProton, WarpState.isActive, hpd, hwc, hwd, hpc]

theorem disconnect_all_clears_active_and_remembers_last
    (srv : String) (w : WarpState) (lastProton : Option String) (lastActive : Option VpnKind)
    (out : BackendOutcomes)
    (hpd : out.protonDisconnectOk = true) (hwd : out.warpDisconnectOk = true) :
    let st0 : SystemState := { warp := w, proton := some srv, lastProton, lastActive }
    let (st', ok) := disconnectAll st0 out
    ok = true ∧ st'.proton = none ∧ st'.warp.isActive = false ∧
    st'.lastProton = some srv ∧ st'.lastActive = none := by
  cases w <;> simp [disconnectAll, WarpState.isActive, hpd, hwd]

/-! ### UI-to-backend consistency theorems -/

theorem toggle_matches_tray_quick_action (st : SystemState) (out : BackendOutcomes) :
    (toggle st out).2.target = (trayQuickTarget st).1 := by
  unfold toggle trayQuickTarget computeActiveVpn
  cases hw : st.warp.isActive <;> cases hp : st.proton.isSome
  · cases hl : st.lastProton <;>
      simp [runSwitchToWarp_target, runSwitchToProton_target]
  · simp [runSwitchToWarp_target]
  · simp [runSwitchToProton_target]
  · simp [runSwitchToProton_target]

theorem icon_state_switching (active : ActiveVpn) :
    iconStateFor true active = .switching := rfl

theorem icon_state_injective_when_idle (a b : ActiveVpn)
    (h : iconStateFor false a = iconStateFor false b) : a = b := by
  cases a <;> cases b <;> simp [iconStateFor] at h ⊢

end VpnSwitcherProofs.Manager
