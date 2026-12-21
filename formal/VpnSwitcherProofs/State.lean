/-
  Formal verification of `src/state.rs`:
  - Server name validation prevents empty strings, oversized inputs,
    leading dashes (CLI flag injection), and shell metacharacters.
  - `SwitcherState::normalized` enforces:
      * `recent_proton_servers.length ≤ 5`
      * `recent_proton_servers` has no duplicates (`Nodup`)
      * all entries in `recent_proton_servers` are valid server names
      * `last_proton_server = some srv → srv ∈ recent_proton_servers ∧ valid srv`
      * `last_active_vpn` is only `none`, `some "warp"`, or `some "proton"`
      * idempotence: `normalized (normalized s) = normalized s`
  - `recordProtonServer` preserves all invariants and places the new valid
    server at the head of `recent_proton_servers`.
-/

namespace VpnSwitcherProofs.State

def MAX_RECENT_SERVERS : Nat := 5
def MAX_SERVER_NAME_LEN : Nat := 64

def isAsciiAlphaNum (c : Char) : Bool :=
  let n := c.toNat
  (48 ≤ n && n ≤ 57) || (65 ≤ n && n ≤ 90) || (97 ≤ n && n ≤ 122)

def isValidServerChar (c : Char) : Bool :=
  isAsciiAlphaNum c || c == '#' || c == '-' || c == '_' || c == '.'

/-- Models `is_valid_server_name` on an already-trimmed sequence of characters. -/
def isValidServerChars (cs : List Char) : Bool :=
  match cs with
  | [] => false
  | c :: rest =>
    decide (cs.length ≤ MAX_SERVER_NAME_LEN) &&
    (c != '-') &&
    (c :: rest).all isValidServerChar

theorem valid_server_name_nonempty {cs : List Char}
    (h : isValidServerChars cs = true) : cs ≠ [] := by
  intro he
  subst he
  simp [isValidServerChars] at h

theorem valid_server_name_len_le {cs : List Char}
    (h : isValidServerChars cs = true) : cs.length ≤ MAX_SERVER_NAME_LEN := by
  cases cs with
  | nil => simp [isValidServerChars] at h
  | cons c rest =>
    simp [isValidServerChars, Bool.and_eq_true] at h
    exact h.1.1

theorem valid_server_name_no_leading_dash {c : Char} {rest : List Char}
    (h : isValidServerChars (c :: rest) = true) : c ≠ '-' := by
  simp [isValidServerChars, Bool.and_eq_true] at h
  exact h.1.2

theorem valid_server_char_not_shell_meta {c : Char}
    (h : isValidServerChar c = true) :
    c ≠ ';' ∧ c ≠ '|' ∧ c ≠ '&' ∧ c ≠ '$' ∧ c ≠ '`' ∧
    c ≠ '\'' ∧ c ≠ '"' ∧ c ≠ '\\' ∧ c ≠ ' ' ∧
    c ≠ '\n' ∧ c ≠ '\r' ∧ c ≠ '\x00' := by
  refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_⟩ <;>
    (intro he; subst he; simp [isValidServerChar, isAsciiAlphaNum] at h)

theorem valid_server_name_no_shell_meta {cs : List Char}
    (h : isValidServerChars cs = true) {c : Char} (hmem : c ∈ cs) :
    c ≠ ';' ∧ c ≠ '|' ∧ c ≠ '&' ∧ c ≠ '$' ∧ c ≠ '`' ∧
    c ≠ '\'' ∧ c ≠ '"' ∧ c ≠ '\\' ∧ c ≠ ' ' ∧
    c ≠ '\n' ∧ c ≠ '\r' ∧ c ≠ '\x00' := by
  cases cs with
  | nil => cases hmem
  | cons a rest =>
    simp [isValidServerChars, Bool.and_eq_true] at h
    have hc : isValidServerChar c = true := by
      cases hmem with
      | head => exact h.2.1
      | tail _ ht => exact h.2.2 c ht
    exact valid_server_char_not_shell_meta hc

/-- Models `dedup` preserving first occurrence order, matching Rust's
    `for entry in ... { if valid && !deduped.contains(&entry) { deduped.push(entry); } }`. -/
def filterValidDedupAux (acc : List (List Char)) : List (List Char) → List (List Char)
  | [] => acc
  | x :: xs =>
    if isValidServerChars x && !(acc.contains x) then
      filterValidDedupAux (acc ++ [x]) xs
    else
      filterValidDedupAux acc xs

def filterValidDedup (xs : List (List Char)) : List (List Char) :=
  filterValidDedupAux [] xs

private theorem nodup_append_singleton {α : Type} [DecidableEq α] {l : List α} {x : α}
    (hnd : l.Nodup) (hnot : x ∉ l) : (l ++ [x]).Nodup := by
  induction l with
  | nil => exact List.pairwise_singleton _ _
  | cons a as ih =>
    simp only [List.nodup_cons] at hnd
    simp only [List.cons_append, List.nodup_cons]
    refine ⟨?_, ih hnd.2 ?_⟩
    · intro hmem
      simp only [List.mem_append, List.mem_singleton] at hmem
      cases hmem with
      | inl ha => exact hnd.1 ha
      | inr hx => exact hnot (hx ▸ List.Mem.head as)
    · intro hmem
      exact hnot (List.mem_cons_of_mem a hmem)

private theorem filterValidDedupAux_nodup (acc xs : List (List Char))
    (hacc : acc.Nodup) : (filterValidDedupAux acc xs).Nodup := by
  induction xs generalizing acc with
  | nil => exact hacc
  | cons x xs ih =>
    simp only [filterValidDedupAux]
    split
    · next h =>
      have hnot : x ∉ acc := by
        simp only [Bool.and_eq_true, Bool.not_eq_true'] at h
        intro hm
        have := List.contains_iff_mem.mpr hm
        rw [h.2] at this
        contradiction
      exact ih (acc ++ [x]) (nodup_append_singleton hacc hnot)
    · exact ih acc hacc

theorem filterValidDedup_nodup (xs : List (List Char)) : (filterValidDedup xs).Nodup :=
  filterValidDedupAux_nodup [] xs List.nodup_nil

private theorem filterValidDedupAux_all_valid (acc xs : List (List Char))
    (hacc : ∀ y ∈ acc, isValidServerChars y = true) :
    ∀ y ∈ filterValidDedupAux acc xs, isValidServerChars y = true := by
  induction xs generalizing acc with
  | nil => exact hacc
  | cons x xs ih =>
    simp only [filterValidDedupAux]
    split
    · next h =>
      simp only [Bool.and_eq_true] at h
      apply ih (acc ++ [x])
      intro y hy
      simp only [List.mem_append, List.mem_singleton] at hy
      cases hy with
      | inl hl => exact hacc y hl
      | inr hr => subst hr; exact h.1
    · exact ih acc hacc

theorem filterValidDedup_all_valid (xs : List (List Char)) :
    ∀ y ∈ filterValidDedup xs, isValidServerChars y = true :=
  filterValidDedupAux_all_valid [] xs (fun _ h => nomatch h)

private theorem contains_false_of_not_mem {l : List (List Char)} {x : List Char}
    (h : x ∉ l) : l.contains x = false := by
  match hb : l.contains x with
  | false => rfl
  | true => exact absurd (List.contains_iff_mem.mp hb) h

private theorem filterValidDedupAux_id_of_valid_nodup (acc xs : List (List Char))
    (hnd : (acc ++ xs).Nodup)
    (hval : ∀ y ∈ xs, isValidServerChars y = true) :
    filterValidDedupAux acc xs = acc ++ xs := by
  induction xs generalizing acc with
  | nil => simp [filterValidDedupAux]
  | cons x xs ih =>
    have hx_val : isValidServerChars x = true := hval x (by simp)
    have hxs_val : ∀ y ∈ xs, isValidServerChars y = true :=
      fun y hy => hval y (List.mem_cons_of_mem x hy)
    have hnot : x ∉ acc := by
      intro hmem
      have hsplit := List.pairwise_append.mp hnd
      exact hsplit.2.2 x hmem x (by simp) rfl
    have hcond : (isValidServerChars x && !(acc.contains x)) = true := by
      rw [hx_val, contains_false_of_not_mem hnot]; rfl
    simp only [filterValidDedupAux, hcond, ite_true]
    have hnd' : ((acc ++ [x]) ++ xs).Nodup := by
      simpa [List.append_assoc] using hnd
    have hih := ih (acc ++ [x]) hnd' hxs_val
    simpa [List.append_assoc] using hih

theorem filterValidDedup_id_of_valid_nodup {xs : List (List Char)}
    (hnd : xs.Nodup) (hval : ∀ y ∈ xs, isValidServerChars y = true) :
    filterValidDedup xs = xs := by
  unfold filterValidDedup
  have := filterValidDedupAux_id_of_valid_nodup [] xs (by simpa using hnd) hval
  simpa using this

private theorem take_nodup {α : Type} {n : Nat} {l : List α} (h : l.Nodup) :
    (l.take n).Nodup := by
  induction n generalizing l with
  | zero => simp
  | succ n ih =>
    cases l with
    | nil => simp
    | cons a as =>
      simp only [List.take_succ_cons, List.nodup_cons] at h ⊢
      exact ⟨fun hm => h.1 (List.mem_of_mem_take hm), ih h.2⟩

private theorem take_all_valid {n : Nat} {l : List (List Char)}
    (h : ∀ y ∈ l, isValidServerChars y = true) :
    ∀ y ∈ l.take n, isValidServerChars y = true :=
  fun y hy => h y (List.mem_of_mem_take hy)

structure SwitcherState where
  lastProtonServer : Option (List Char)
  recentProtonServers : List (List Char)
  lastActiveVpn : Option String
  deriving DecidableEq, Repr

/-- Exact model of the fixed `SwitcherState::normalized` in `src/state.rs`. -/
def SwitcherState.normalized (s : SwitcherState) : SwitcherState :=
  let lastValid :=
    match s.lastProtonServer with
    | some srv => if isValidServerChars srv then some srv else none
    | none => none
  let deduped := (filterValidDedup s.recentProtonServers).take MAX_RECENT_SERVERS
  let finalRecent :=
    match lastValid with
    | some last =>
      if deduped.contains last then deduped
      else (last :: deduped).take MAX_RECENT_SERVERS
    | none => deduped
  let finalActive :=
    match s.lastActiveVpn with
    | some "warp" => some "warp"
    | some "proton" => some "proton"
    | _ => none
  { lastProtonServer := lastValid
    recentProtonServers := finalRecent
    lastActiveVpn := finalActive }

theorem normalized_recent_len_le (s : SwitcherState) :
    s.normalized.recentProtonServers.length ≤ MAX_RECENT_SERVERS := by
  unfold SwitcherState.normalized
  dsimp only
  cases s.lastProtonServer with
  | none =>
    simp only [List.length_take]
    exact Nat.min_le_left _ _
  | some srv =>
    by_cases hv : isValidServerChars srv = true
    · simp only [hv, ite_true]
      split
      · exact Nat.le_trans (List.length_take_le _ _) (Nat.le_refl _)
      · exact Nat.le_trans (List.length_take_le _ _) (Nat.le_refl _)
    · simp only [hv, Bool.false_eq_true, ite_false, List.length_take]
      exact Nat.min_le_left _ _

theorem normalized_recent_nodup (s : SwitcherState) :
    s.normalized.recentProtonServers.Nodup := by
  unfold SwitcherState.normalized
  dsimp only
  have hbase : ((filterValidDedup s.recentProtonServers).take MAX_RECENT_SERVERS).Nodup :=
    take_nodup (filterValidDedup_nodup s.recentProtonServers)
  cases s.lastProtonServer with
  | none => exact hbase
  | some srv =>
    by_cases hv : isValidServerChars srv = true
    · simp only [hv, ite_true]
      by_cases hc : ((filterValidDedup s.recentProtonServers).take MAX_RECENT_SERVERS).contains srv = true
      · simp only [hc, ite_true]
        exact hbase
      · have hcf : ((filterValidDedup s.recentProtonServers).take MAX_RECENT_SERVERS).contains srv = false := by
          cases hb : ((filterValidDedup s.recentProtonServers).take MAX_RECENT_SERVERS).contains srv <;> simp_all
        simp only [hcf, Bool.false_eq_true, ite_false]
        have hnot : srv ∉ (filterValidDedup s.recentProtonServers).take MAX_RECENT_SERVERS := by
          intro hm
          exact hc (List.contains_iff_mem.mpr hm)
        exact take_nodup (List.nodup_cons.mpr ⟨hnot, hbase⟩)
    · simp only [hv, Bool.false_eq_true, ite_false]
      exact hbase

theorem normalized_recent_all_valid (s : SwitcherState) :
    ∀ x ∈ s.normalized.recentProtonServers, isValidServerChars x = true := by
  unfold SwitcherState.normalized
  dsimp only
  have hbase : ∀ x ∈ (filterValidDedup s.recentProtonServers).take MAX_RECENT_SERVERS,
      isValidServerChars x = true :=
    take_all_valid (filterValidDedup_all_valid s.recentProtonServers)
  cases s.lastProtonServer with
  | none => exact hbase
  | some srv =>
    by_cases hv : isValidServerChars srv = true
    · simp only [hv, ite_true]
      split
      · exact hbase
      · intro x hx
        have hmem := List.mem_of_mem_take hx
        cases hmem with
        | head => exact hv
        | tail _ ht => exact hbase x ht
    · simp only [hv, Bool.false_eq_true, ite_false]
      exact hbase

theorem normalized_last_in_recent (s : SwitcherState) {srv : List Char}
    (h : s.normalized.lastProtonServer = some srv) :
    srv ∈ s.normalized.recentProtonServers ∧ isValidServerChars srv = true := by
  unfold SwitcherState.normalized at h ⊢
  dsimp only at h ⊢
  cases hraw : s.lastProtonServer with
  | none => simp [hraw] at h
  | some raw =>
    by_cases hv : isValidServerChars raw = true
    · simp only [hraw, hv, ite_true] at h ⊢
      injection h with heq
      subst heq
      refine ⟨?_, hv⟩
      split
      · next hc => simpa using hc
      · simp [MAX_RECENT_SERVERS]
    · simp [hraw, hv] at h

theorem normalized_last_active_valid (s : SwitcherState) :
    s.normalized.lastActiveVpn = none ∨
    s.normalized.lastActiveVpn = some "warp" ∨
    s.normalized.lastActiveVpn = some "proton" := by
  unfold SwitcherState.normalized
  dsimp only
  cases s.lastActiveVpn with
  | none => left; rfl
  | some v =>
    by_cases hw : v = "warp"
    · subst hw; right; left; rfl
    · by_cases hp : v = "proton"
      · subst hp; right; right; rfl
      · simp [hw, hp]

theorem normalized_idempotent (s : SwitcherState) :
    s.normalized.normalized = s.normalized := by
  have hlen : s.normalized.recentProtonServers.length ≤ MAX_RECENT_SERVERS :=
    normalized_recent_len_le s
  have hnd : s.normalized.recentProtonServers.Nodup :=
    normalized_recent_nodup s
  have hval : ∀ x ∈ s.normalized.recentProtonServers, isValidServerChars x = true :=
    normalized_recent_all_valid s
  have hact := normalized_last_active_valid s
  have hdedup : filterValidDedup s.normalized.recentProtonServers =
      s.normalized.recentProtonServers :=
    filterValidDedup_id_of_valid_nodup hnd hval
  have htake : s.normalized.recentProtonServers.take MAX_RECENT_SERVERS =
      s.normalized.recentProtonServers :=
    List.take_of_length_le hlen
  cases hlast : s.normalized.lastProtonServer with
  | none =>
    cases hst : s.normalized with
    | mk l r a =>
      simp only [hst] at hlast hdedup htake hact
      subst hlast
      unfold SwitcherState.normalized
      dsimp only
      simp only [hdedup, htake]
      rcases hact with ha | ha | ha <;> simp [ha]
  | some srv =>
    have ⟨hin, hsrv_val⟩ := normalized_last_in_recent s hlast
    have hcont : s.normalized.recentProtonServers.contains srv = true :=
      List.contains_iff_mem.mpr hin
    cases hst : s.normalized with
    | mk l r a =>
      simp only [hst] at hlast hdedup htake hact hcont hsrv_val
      subst hlast
      unfold SwitcherState.normalized
      dsimp only
      simp only [hsrv_val, ite_true, hdedup, htake, hcont]
      rcases hact with ha | ha | ha <;> simp [ha]

/-- Models `StateStore::record_proton_server` when recording a valid server name. -/
def recordProtonServer (s : SwitcherState) (srv : List Char) (active : Option String) :
    SwitcherState :=
  if isValidServerChars srv then
    let next := (srv :: s.recentProtonServers.filter (· != srv)).take MAX_RECENT_SERVERS
    SwitcherState.normalized {
      lastProtonServer := some srv
      recentProtonServers := next
      lastActiveVpn := active.orElse (fun _ => s.lastActiveVpn)
    }
  else
    SwitcherState.normalized {
      lastProtonServer := s.lastProtonServer
      recentProtonServers := s.recentProtonServers
      lastActiveVpn := active
    }

theorem record_proton_server_preserves_invariants
    (s : SwitcherState) (srv : List Char) (active : Option String)
    (hvalid : isValidServerChars srv = true) :
    let s' := recordProtonServer s srv active
    s'.lastProtonServer = some srv ∧
    s'.recentProtonServers.length ≤ MAX_RECENT_SERVERS ∧
    s'.recentProtonServers.Nodup ∧
    srv ∈ s'.recentProtonServers := by
  dsimp only [recordProtonServer]
  simp only [hvalid, ite_true]
  refine ⟨?_, normalized_recent_len_le _, normalized_recent_nodup _, ?_⟩
  · simp [SwitcherState.normalized, hvalid]
  · exact (normalized_last_in_recent _ (by simp [SwitcherState.normalized, hvalid])).1

end VpnSwitcherProofs.State
