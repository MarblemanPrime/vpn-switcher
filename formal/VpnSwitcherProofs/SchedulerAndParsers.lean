/-
  Formal verification of:
  1. Trailing-edge NetworkManager event coalescer (`src/tray.rs`):
     - First signal sets a 300 ms settle deadline.
     - Continuous signal bursts can NEVER starve the refresh past `t0 + 1000 ms`.
     - Before `t0 + 700 ms`, every signal gets the full 300 ms settle window.
     - Deadline is monotonically non-decreasing across ordered arrivals.
  2. Output sanitizer (`src/process.rs::sanitize_output_snippet`):
     - Zero control characters (including ESC `\x1b`, `\r`, `\n`, `\0`) survive.
     - Output length is strictly bounded by `maxChars + 3`.
  3. NetworkManager & Sentinel parsers (`src/nm.rs`, `src/proton.rs`):
     - `pvpn-killswitch*` connections are never misclassified as active ProtonVPN.
     - `"ProtonVPN " ++ srv` extracts `some srv`.
     - `parseSentinelJson` ignores arbitrary non-sentinel prefix noise and picks
       the last sentinel line.
-/

namespace VpnSwitcherProofs.SchedulerAndParsers

/-! ### 1. Trailing-edge event coalescer (`src/tray.rs`) -/

def SETTLE_MS : Nat := 300
def MAX_HOLD_MS : Nat := 1000

structure SchedulerState where
  eventDeadline : Option Nat
  burstStart : Option Nat
  deriving DecidableEq, Repr

def onSignal (st : SchedulerState) (now : Nat) : SchedulerState :=
  let bstart := st.burstStart.getD now
  let deadline := min (now + SETTLE_MS) (bstart + MAX_HOLD_MS)
  { eventDeadline := some deadline, burstStart := some bstart }

theorem scheduler_first_signal_settles (now : Nat) :
    (onSignal { eventDeadline := none, burstStart := none } now).eventDeadline =
      some (now + SETTLE_MS) := by
  simp [onSignal, SETTLE_MS, MAX_HOLD_MS]

theorem scheduler_bounded_no_starvation (st : SchedulerState) (t0 now : Nat)
    (hb : st.burstStart = some t0) :
    ∃ d, (onSignal st now).eventDeadline = some d ∧
         d ≤ t0 + MAX_HOLD_MS ∧
         (onSignal st now).burstStart = some t0 := by
  refine ⟨min (now + SETTLE_MS) (t0 + MAX_HOLD_MS), ?_, Nat.min_le_right _ _, ?_⟩ <;>
    simp [onSignal, hb]

theorem scheduler_burst_sequence_bounded (t0 : Nat) (ts : List Nat) (st : SchedulerState)
    (hb : st.burstStart = some t0) (hd : ∃ d, st.eventDeadline = some d ∧ d ≤ t0 + MAX_HOLD_MS) :
    let st' := ts.foldl onSignal st
    st'.burstStart = some t0 ∧ ∃ d, st'.eventDeadline = some d ∧ d ≤ t0 + MAX_HOLD_MS := by
  induction ts generalizing st with
  | nil => exact ⟨hb, hd⟩
  | cons t rest ih =>
    have ⟨d, hde, hdle, hb'⟩ := scheduler_bounded_no_starvation st t0 t hb
    exact ih (onSignal st t) hb' ⟨d, hde, hdle⟩

theorem scheduler_settle_before_cap (st : SchedulerState) (t0 now : Nat)
    (hb : st.burstStart = some t0) (hnow : now ≤ t0 + (MAX_HOLD_MS - SETTLE_MS)) :
    (onSignal st now).eventDeadline = some (now + SETTLE_MS) := by
  simp [onSignal, hb, SETTLE_MS, MAX_HOLD_MS] at hnow ⊢
  omega

theorem scheduler_deadline_monotone (t0 t1 t2 : Nat) (hle : t1 ≤ t2) :
    min (t1 + SETTLE_MS) (t0 + MAX_HOLD_MS) ≤ min (t2 + SETTLE_MS) (t0 + MAX_HOLD_MS) := by
  omega

/-! ### 2. Output sanitizer (`src/process.rs`) -/

def isControlChar (c : Char) : Bool :=
  let n := c.toNat
  n < 32 || n == 127

def isCsiFinalByte (c : Char) : Bool :=
  let n := c.toNat
  0x40 ≤ n && n ≤ 0x7e

def dropCsiBody : List Char → List Char
  | [] => []
  | c :: rest => if isCsiFinalByte c then rest else dropCsiBody rest

private theorem dropCsiBody_length_le (cs : List Char) :
    (dropCsiBody cs).length ≤ cs.length := by
  induction cs with
  | nil => simp [dropCsiBody]
  | cons c rest ih =>
    simp only [dropCsiBody]
    split
    · exact Nat.le_succ _
    · exact Nat.le_trans ih (Nat.le_succ _)

/-- Fuel-free structural recursion via an explicit CSI-skip state machine. -/
def stripControlsAux (inEsc inCsi : Bool) : List Char → List Char
  | [] => []
  | c :: rest =>
    if inCsi then
      if isCsiFinalByte c then stripControlsAux false false rest
      else stripControlsAux false true rest
    else if inEsc then
      if c == '[' then stripControlsAux false true rest
      else if isControlChar c then stripControlsAux false false rest
      else c :: stripControlsAux false false rest
    else if c == '\x1b' then
      stripControlsAux true false rest
    else if isControlChar c then
      stripControlsAux false false rest
    else
      c :: stripControlsAux false false rest

def stripControls (cs : List Char) : List Char :=
  stripControlsAux false false cs

def sanitizeBounded (raw : List Char) (maxChars : Nat) : List Char :=
  let cleaned := stripControls raw
  if cleaned.length ≤ maxChars then cleaned
  else cleaned.take maxChars ++ ['.', '.', '.']

private theorem stripControlsAux_no_control_chars
    (inEsc inCsi : Bool) (cs : List Char) :
    ∀ c ∈ stripControlsAux inEsc inCsi cs, isControlChar c = false := by
  induction cs generalizing inEsc inCsi with
  | nil => intro c hc; cases hc
  | cons x rest ih =>
    unfold stripControlsAux
    split
    · split <;> exact ih _ _
    · split
      · split
        · exact ih _ _
        · split
          · exact ih _ _
          · next hnc =>
            intro c hc
            cases hc with
            | head => simpa using hnc
            | tail _ ht => exact ih _ _ c ht
      · split
        · exact ih _ _
        · split
          · exact ih _ _
          · next hnc =>
            intro c hc
            cases hc with
            | head => simpa using hnc
            | tail _ ht => exact ih _ _ c ht

theorem stripControls_no_control_chars (cs : List Char) :
    ∀ c ∈ stripControls cs, isControlChar c = false :=
  stripControlsAux_no_control_chars false false cs

theorem sanitize_no_control_chars (raw : List Char) (maxChars : Nat) :
    ∀ c ∈ sanitizeBounded raw maxChars, isControlChar c = false := by
  unfold sanitizeBounded
  dsimp only
  split
  · exact stripControls_no_control_chars raw
  · intro c hc
    simp only [List.mem_append, List.mem_cons, List.not_mem_nil, or_false] at hc
    cases hc with
    | inl hl => exact stripControls_no_control_chars raw c (List.mem_of_mem_take hl)
    | inr hr =>
      rcases hr with rfl | rfl | rfl <;> decide

theorem sanitize_bounded_len (raw : List Char) (maxChars : Nat) :
    (sanitizeBounded raw maxChars).length ≤ maxChars + 3 := by
  unfold sanitizeBounded
  dsimp only
  split
  · omega
  · simp only [List.length_append, List.length_take, List.length_cons, List.length_nil]
    have := Nat.min_le_left maxChars (stripControls raw).length
    omega

/-! ### 3. NetworkManager & Sentinel parsers (`src/nm.rs`, `src/proton.rs`) -/

def startsWithChars (pre input : List Char) : Bool :=
  pre.isPrefixOf input

def parseNmActiveConnectionIdChars (id : List Char) : Option (List Char) :=
  if startsWithChars "ProtonVPN ".toList id then
    let rest := id.drop 10
    if rest.isEmpty then some "ProtonVPN".toList else some rest
  else
    none

theorem killswitch_never_matches (suffix : List Char) :
    parseNmActiveConnectionIdChars ("pvpn-killswitch".toList ++ suffix) = none := by
  unfold parseNmActiveConnectionIdChars startsWithChars
  simp

theorem proton_prefix_extracts_server (srv : List Char) (hne : srv ≠ []) :
    parseNmActiveConnectionIdChars ("ProtonVPN ".toList ++ srv) = some srv := by
  unfold parseNmActiveConnectionIdChars startsWithChars
  have hpre : ("ProtonVPN ".toList).isPrefixOf ("ProtonVPN ".toList ++ srv) = true := by
    simp [List.isPrefixOf]
  have hlen : ("ProtonVPN ".toList).length = 10 := by decide
  have hdrop : ("ProtonVPN ".toList ++ srv).drop 10 = srv := by
    rw [← hlen, List.drop_left]
  have hne' : srv.isEmpty = false := by
    cases srv with
    | nil => exact absurd rfl hne
    | cons _ _ => rfl
  simp [hne']

def JSON_SENTINEL : List Char := "__VPN_SWITCHER_JSON__:".toList

def parseSentinelLine (line : List Char) : Option (List Char) :=
  if startsWithChars JSON_SENTINEL line then
    some (line.drop JSON_SENTINEL.length)
  else
    none

def parseSentinelLines (lines : List (List Char)) : Option (List Char) :=
  lines.reverse.findSome? parseSentinelLine

private theorem findSome_append_none {α β : Type} (f : α → Option β) (a b : List α)
    (hb : b.findSome? f = none) : (a ++ b).findSome? f = a.findSome? f := by
  induction a with
  | nil => simp [hb]
  | cons x xs ih =>
    simp only [List.cons_append, List.findSome?_cons]
    cases f x with
    | none => exact ih
    | some v => rfl

private theorem findSome_all_none {α β : Type} (f : α → Option β) (xs : List α)
    (h : ∀ x ∈ xs, f x = none) : xs.findSome? f = none := by
  induction xs with
  | nil => rfl
  | cons x xs ih =>
    simp [h x (by simp), ih (fun y hy => h y (List.mem_cons_of_mem x hy))]

theorem sentinel_ignores_prefix_noise (noise lines : List (List Char))
    (hnoise : ∀ l ∈ noise, startsWithChars JSON_SENTINEL l = false) :
    parseSentinelLines (noise ++ lines) = parseSentinelLines lines := by
  unfold parseSentinelLines
  rw [List.reverse_append]
  have hskip : ∀ a b : List (List Char), a.findSome? parseSentinelLine = none →
      (a ++ b).findSome? parseSentinelLine = b.findSome? parseSentinelLine := by
    intro a b ha
    induction a with
    | nil => rfl
    | cons x xs ih =>
      simp only [List.cons_append, List.findSome?_cons] at ha ⊢
      cases hx : parseSentinelLine x with
      | some v => simp [hx] at ha
      | none =>
        rw [hx] at ha
        exact ih ha
  cases hfind : lines.reverse.findSome? parseSentinelLine with
  | some v =>
    suffices hsome : ∀ (a b : List (List Char)) (w : List Char),
        a.findSome? parseSentinelLine = some w →
        (a ++ b).findSome? parseSentinelLine = some w from
      hsome lines.reverse noise.reverse v hfind
    intro a b w ha
    induction a with
    | nil => simp at ha
    | cons x xs ih =>
      simp only [List.cons_append, List.findSome?_cons] at ha ⊢
      cases hx : parseSentinelLine x with
      | some u => rw [hx] at ha; exact ha
      | none =>
        rw [hx] at ha
        exact ih ha
  | none =>
    have hnoiseNone : noise.reverse.findSome? parseSentinelLine = none := by
      apply findSome_all_none
      intro l hl
      have hmem : l ∈ noise := List.mem_reverse.mp hl
      simp [parseSentinelLine, hnoise l hmem]
    rw [hskip lines.reverse noise.reverse hfind, hnoiseNone]

theorem sentinel_picks_last (prefixLines : List (List Char)) (payload : List Char)
    (after : List (List Char))
    (hafter : ∀ l ∈ after, startsWithChars JSON_SENTINEL l = false) :
    parseSentinelLines (prefixLines ++ [JSON_SENTINEL ++ payload] ++ after) =
      some payload := by
  unfold parseSentinelLines
  have hafterNone : after.reverse.findSome? parseSentinelLine = none := by
    apply findSome_all_none
    intro l hl
    simp [parseSentinelLine, hafter l (List.mem_reverse.mp hl)]
  have hrev : (prefixLines ++ [JSON_SENTINEL ++ payload] ++ after).reverse =
      after.reverse ++ (JSON_SENTINEL ++ payload) :: prefixLines.reverse := by
    simp [List.reverse_append, List.append_assoc]
  rw [hrev]
  have hskip : ∀ a b : List (List Char), a.findSome? parseSentinelLine = none →
      (a ++ b).findSome? parseSentinelLine = b.findSome? parseSentinelLine := by
    intro a b ha
    induction a with
    | nil => rfl
    | cons x xs ih =>
      simp only [List.cons_append, List.findSome?_cons] at ha ⊢
      cases hx : parseSentinelLine x with
      | some v => simp [hx] at ha
      | none =>
        rw [hx] at ha
        exact ih ha
  rw [hskip after.reverse _ hafterNone]
  have hpre : startsWithChars JSON_SENTINEL (JSON_SENTINEL ++ payload) = true := by
    simp [startsWithChars]
  simp [parseSentinelLine, hpre]

end VpnSwitcherProofs.SchedulerAndParsers
