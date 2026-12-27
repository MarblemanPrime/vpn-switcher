/-
  Formal verification of `src/shortcut.rs`:
  - `ShortcutSpec` requires at least one modifier key (bare keys cannot be bound).
  - Exact parse/format round-trip across Display, GNOME/GTK, XFCE, and KDE formats.
  - GVariant string-list escaping/unescaping round-trip on arbitrary char lists.
  - Adding/removing `vpn-switcher` custom keybinding preserves all pre-existing
    user shortcuts in exact order.
-/

namespace VpnSwitcherProofs.Shortcut

inductive AllowedKey where
  | char (c : Char) (h : let n := c.toNat; (48 ≤ n && n ≤ 57) || (97 ≤ n && n ≤ 122))
  | fn (n : Fin 12)
  | space
  | tab
  | insert
  | home
  | endKey
  | pageUp
  | pageDown
  | up
  | down
  | left
  | right
  deriving DecidableEq

/-- Canonical key representation as `List Char` matching GTK/XFCE/Display/KDE formatters. -/
def AllowedKey.toCanonical : AllowedKey → List Char
  | .char c _ => [c]
  | .fn ⟨0, _⟩ => ['F', '1']
  | .fn ⟨1, _⟩ => ['F', '2']
  | .fn ⟨2, _⟩ => ['F', '3']
  | .fn ⟨3, _⟩ => ['F', '4']
  | .fn ⟨4, _⟩ => ['F', '5']
  | .fn ⟨5, _⟩ => ['F', '6']
  | .fn ⟨6, _⟩ => ['F', '7']
  | .fn ⟨7, _⟩ => ['F', '8']
  | .fn ⟨8, _⟩ => ['F', '9']
  | .fn ⟨9, _⟩ => ['F', '1', '0']
  | .fn ⟨10, _⟩ => ['F', '1', '1']
  | .fn ⟨11, _⟩ => ['F', '1', '2']
  | .space => ['s', 'p', 'a', 'c', 'e']
  | .tab => ['T', 'a', 'b']
  | .insert => ['I', 'n', 's', 'e', 'r', 't']
  | .home => ['H', 'o', 'm', 'e']
  | .endKey => ['E', 'n', 'd']
  | .pageUp => ['P', 'a', 'g', 'e', '_', 'U', 'p']
  | .pageDown => ['P', 'a', 'g', 'e', '_', 'D', 'o', 'w', 'n']
  | .up => ['U', 'p']
  | .down => ['D', 'o', 'w', 'n']
  | .left => ['L', 'e', 'f', 't']
  | .right => ['R', 'i', 'g', 'h', 't']

/-- KDE/Qt PortableText key representation matching `ShortcutSpec::to_kde_accel`. -/
def AllowedKey.toKde : AllowedKey → List Char
  | .pageUp => ['P', 'g', 'U', 'p']
  | .pageDown => ['P', 'g', 'D', 'o', 'w', 'n']
  | k => k.toCanonical

def toLowerChars (cs : List Char) : List Char :=
  cs.map Char.toLower

def namedKeyTable : List (List Char × AllowedKey) :=
  [ (['f', '1'], .fn ⟨0, by decide⟩)
  , (['f', '2'], .fn ⟨1, by decide⟩)
  , (['f', '3'], .fn ⟨2, by decide⟩)
  , (['f', '4'], .fn ⟨3, by decide⟩)
  , (['f', '5'], .fn ⟨4, by decide⟩)
  , (['f', '6'], .fn ⟨5, by decide⟩)
  , (['f', '7'], .fn ⟨6, by decide⟩)
  , (['f', '8'], .fn ⟨7, by decide⟩)
  , (['f', '9'], .fn ⟨8, by decide⟩)
  , (['f', '1', '0'], .fn ⟨9, by decide⟩)
  , (['f', '1', '1'], .fn ⟨10, by decide⟩)
  , (['f', '1', '2'], .fn ⟨11, by decide⟩)
  , (['s', 'p', 'a', 'c', 'e'], .space)
  , (['t', 'a', 'b'], .tab)
  , (['i', 'n', 's', 'e', 'r', 't'], .insert)
  , (['h', 'o', 'm', 'e'], .home)
  , (['e', 'n', 'd'], .endKey)
  , (['p', 'a', 'g', 'e', '_', 'u', 'p'], .pageUp)
  , (['p', 'a', 'g', 'e', 'u', 'p'], .pageUp)
  , (['p', 'g', 'u', 'p'], .pageUp)
  , (['p', 'a', 'g', 'e', '_', 'd', 'o', 'w', 'n'], .pageDown)
  , (['p', 'a', 'g', 'e', 'd', 'o', 'w', 'n'], .pageDown)
  , (['p', 'g', 'd', 'o', 'w', 'n'], .pageDown)
  , (['u', 'p'], .up)
  , (['d', 'o', 'w', 'n'], .down)
  , (['l', 'e', 'f', 't'], .left)
  , (['r', 'i', 'g', 'h', 't'], .right)
  ]

def lookupKey (table : List (List Char × AllowedKey)) (key : List Char) : Option AllowedKey :=
  match table with
  | [] => none
  | (name, val) :: rest => if key == name then some val else lookupKey rest key

def parseKey (raw : List Char) : Option AllowedKey :=
  match raw with
  | [c] =>
    let lc := c.toLower
    let n := lc.toNat
    if h : (48 ≤ n && n ≤ 57) || (97 ≤ n && n ≤ 122) then
      some (.char lc h)
    else
      none
  | _ => lookupKey namedKeyTable (toLowerChars raw)

theorem parseKey_toCanonical (k : AllowedKey) : parseKey k.toCanonical = some k := by
  cases k with
  | char c h =>
    have hlow : c.toLower = c := by
      have hrange : (48 ≤ c.toNat ∧ c.toNat ≤ 57) ∨ (97 ≤ c.toNat ∧ c.toNat ≤ 122) := by
        simpa [Bool.or_eq_true, Bool.and_eq_true, decide_eq_true_eq] using h
      dsimp only [Char.toLower]
      split
      · next hcond =>
        exfalso
        have hge : 65 ≤ c.toNat := hcond.1
        have hle : c.toNat ≤ 90 := hcond.2
        omega
      · rfl
    change (let lc := c.toLower
            let n := lc.toNat
            if h' : (48 ≤ n && n ≤ 57) || (97 ≤ n && n ≤ 122) then
              some (AllowedKey.char lc h')
            else none) = some (AllowedKey.char c h)
    dsimp only
    rw [hlow]
    exact dite_eq_left h
  | fn n =>
    rcases n with ⟨v, hv⟩
    match v with
    | 0 => rfl
    | 1 => rfl
    | 2 => rfl
    | 3 => rfl
    | 4 => rfl
    | 5 => rfl
    | 6 => rfl
    | 7 => rfl
    | 8 => rfl
    | 9 => rfl
    | 10 => rfl
    | 11 => rfl
    | n + 12 => omega
  | space => rfl
  | tab => rfl
  | insert => rfl
  | home => rfl
  | endKey => rfl
  | pageUp => rfl
  | pageDown => rfl
  | up => rfl
  | down => rfl
  | left => rfl
  | right => rfl

theorem parseKey_toKde (k : AllowedKey) : parseKey k.toKde = some k := by
  cases k with
  | pageUp => rfl
  | pageDown => rfl
  | char c h => exact parseKey_toCanonical (.char c h)
  | fn n => exact parseKey_toCanonical (.fn n)
  | space => exact parseKey_toCanonical .space
  | tab => exact parseKey_toCanonical .tab
  | insert => exact parseKey_toCanonical .insert
  | home => exact parseKey_toCanonical .home
  | endKey => exact parseKey_toCanonical .endKey
  | up => exact parseKey_toCanonical .up
  | down => exact parseKey_toCanonical .down
  | left => exact parseKey_toCanonical .left
  | right => exact parseKey_toCanonical .right

structure ShortcutSpec where
  superKey : Bool
  ctrl : Bool
  alt : Bool
  shift : Bool
  key : AllowedKey
  deriving DecidableEq

def ShortcutSpec.hasModifier (s : ShortcutSpec) : Bool :=
  s.superKey || s.ctrl || s.alt || s.shift

inductive ModKind where
  | sup
  | ctl
  | alt
  | sh
  deriving DecidableEq

def classifyMod (tok : List Char) : Option ModKind :=
  let low := toLowerChars tok
  if low == ['s', 'u', 'p', 'e', 'r'] || low == ['m', 'e', 't', 'a'] ||
     low == ['w', 'i', 'n'] || low == ['m', 'o', 'd', '4'] then some .sup
  else if low == ['c', 't', 'r', 'l'] || low == ['c', 'o', 'n', 't', 'r', 'o', 'l'] ||
          low == ['p', 'r', 'i', 'm', 'a', 'r', 'y'] then some .ctl
  else if low == ['a', 'l', 't'] || low == ['m', 'o', 'd', '1'] then some .alt
  else if low == ['s', 'h', 'i', 'f', 't'] then some .sh
  else none

private theorem beq_false_of_length_ne {α : Type} [DecidableEq α] {a b : List α}
    (h : a.length ≠ b.length) : (a == b) = false := by
  have hne : a ≠ b := fun he => h (congrArg List.length he)
  exact beq_false_of_ne hne

theorem classifyMod_toCanonical_none (k : AllowedKey) :
    classifyMod k.toCanonical = none := by
  cases k with
  | char c _ =>
    unfold classifyMod
    dsimp only [AllowedKey.toCanonical, toLowerChars, List.map]
    have h1 : ∀ (x : Char) (b : List Char), b.length ≠ 1 → ([x] == b) = false :=
      fun _ _ hb => beq_false_of_length_ne (by simpa using hb.symm)
    simp only [
      h1 c.toLower ['s', 'u', 'p', 'e', 'r'] (by decide),
      h1 c.toLower ['m', 'e', 't', 'a'] (by decide),
      h1 c.toLower ['w', 'i', 'n'] (by decide),
      h1 c.toLower ['m', 'o', 'd', '4'] (by decide),
      h1 c.toLower ['c', 't', 'r', 'l'] (by decide),
      h1 c.toLower ['c', 'o', 'n', 't', 'r', 'o', 'l'] (by decide),
      h1 c.toLower ['p', 'r', 'i', 'm', 'a', 'r', 'y'] (by decide),
      h1 c.toLower ['a', 'l', 't'] (by decide),
      h1 c.toLower ['m', 'o', 'd', '1'] (by decide),
      h1 c.toLower ['s', 'h', 'i', 'f', 't'] (by decide),
      Bool.or_self, Bool.false_eq_true, ite_false]
  | fn n =>
    rcases n with ⟨v, hv⟩
    match v with
    | 0 => rfl
    | 1 => rfl
    | 2 => rfl
    | 3 => rfl
    | 4 => rfl
    | 5 => rfl
    | 6 => rfl
    | 7 => rfl
    | 8 => rfl
    | 9 => rfl
    | 10 => rfl
    | 11 => rfl
    | n + 12 => omega
  | space => rfl
  | tab => rfl
  | insert => rfl
  | home => rfl
  | endKey => rfl
  | pageUp => rfl
  | pageDown => rfl
  | up => rfl
  | down => rfl
  | left => rfl
  | right => rfl

theorem classifyMod_toKde_none (k : AllowedKey) :
    classifyMod k.toKde = none := by
  cases k with
  | pageUp => rfl
  | pageDown => rfl
  | char c h => exact classifyMod_toCanonical_none (.char c h)
  | fn n => exact classifyMod_toCanonical_none (.fn n)
  | space => exact classifyMod_toCanonical_none .space
  | tab => exact classifyMod_toCanonical_none .tab
  | insert => exact classifyMod_toCanonical_none .insert
  | home => exact classifyMod_toCanonical_none .home
  | endKey => exact classifyMod_toCanonical_none .endKey
  | up => exact classifyMod_toCanonical_none .up
  | down => exact classifyMod_toCanonical_none .down
  | left => exact classifyMod_toCanonical_none .left
  | right => exact classifyMod_toCanonical_none .right

def parseTokensGo (sup ctl alt sh : Bool) (key : Option AllowedKey) :
    List (List Char) → Option ShortcutSpec
  | [] =>
    match key with
    | some k =>
      let spec : ShortcutSpec := { superKey := sup, ctrl := ctl, alt := alt, shift := sh, key := k }
      if spec.hasModifier then some spec else none
    | none => none
  | tok :: rest =>
    match classifyMod tok with
    | some .sup => parseTokensGo true ctl alt sh key rest
    | some .ctl => parseTokensGo sup true alt sh key rest
    | some .alt => parseTokensGo sup ctl true sh key rest
    | some .sh => parseTokensGo sup ctl alt true key rest
    | none =>
      match key with
      | some _ => none
      | none =>
        match parseKey tok with
        | some k => parseTokensGo sup ctl alt sh (some k) rest
        | none => none

def parseTokens (tokens : List (List Char)) : Option ShortcutSpec :=
  parseTokensGo false false false false none tokens

private theorem parseTokensGo_hasModifier
    (sup ctl alt sh : Bool) (key : Option AllowedKey) (tokens : List (List Char))
    (spec : ShortcutSpec) (h : parseTokensGo sup ctl alt sh key tokens = some spec) :
    spec.hasModifier = true := by
  induction tokens generalizing sup ctl alt sh key with
  | nil =>
    unfold parseTokensGo at h
    cases key with
    | none => simp at h
    | some k =>
      dsimp only at h
      split at h
      · next hm =>
        injection h with heq
        subst heq
        exact hm
      · simp at h
  | cons tok rest ih =>
    unfold parseTokensGo at h
    cases hmod : classifyMod tok with
    | some m =>
      rw [hmod] at h
      cases m <;> exact ih _ _ _ _ _ h
    | none =>
      rw [hmod] at h
      cases key with
      | some _ => simp at h
      | none =>
        cases hpk : parseKey tok with
        | none => rw [hpk] at h; simp at h
        | some k =>
          rw [hpk] at h
          exact ih _ _ _ _ _ h

theorem parse_requires_modifier {tokens : List (List Char)} {spec : ShortcutSpec}
    (h : parseTokens tokens = some spec) : spec.hasModifier = true :=
  parseTokensGo_hasModifier false false false false none tokens spec h

def modTokens (s : ShortcutSpec) (supTok ctlTok : List Char) : List (List Char) :=
  (if s.superKey then [supTok] else []) ++
  (if s.ctrl then [ctlTok] else []) ++
  (if s.alt then [['A', 'l', 't']] else []) ++
  (if s.shift then [['S', 'h', 'i', 'f', 't']] else [])

def ShortcutSpec.toDisplayTokens (s : ShortcutSpec) : List (List Char) :=
  modTokens s ['S', 'u', 'p', 'e', 'r'] ['C', 't', 'r', 'l'] ++ [s.key.toCanonical]

def ShortcutSpec.toGtkTokens (s : ShortcutSpec) : List (List Char) :=
  modTokens s ['S', 'u', 'p', 'e', 'r'] ['C', 'o', 'n', 't', 'r', 'o', 'l'] ++ [s.key.toCanonical]

def ShortcutSpec.toXfceTokens (s : ShortcutSpec) : List (List Char) :=
  modTokens s ['S', 'u', 'p', 'e', 'r'] ['P', 'r', 'i', 'm', 'a', 'r', 'y'] ++ [s.key.toCanonical]

def ShortcutSpec.toKdeTokens (s : ShortcutSpec) : List (List Char) :=
  modTokens s ['M', 'e', 't', 'a'] ['C', 't', 'r', 'l'] ++ [s.key.toKde]

private theorem parseTokensGo_key_singleton
    (sup ctl alt sh : Bool) (k : AllowedKey) (keyTok : List Char)
    (hmod : classifyMod keyTok = none)
    (hparse : parseKey keyTok = some k)
    (hm : (sup || ctl || alt || sh) = true) :
    parseTokensGo sup ctl alt sh none [keyTok] =
      some { superKey := sup, ctrl := ctl, alt := alt, shift := sh, key := k } := by
  unfold parseTokensGo
  rw [hmod, hparse]
  simp only [parseTokensGo, ShortcutSpec.hasModifier, hm, ite_true]

private theorem roundtrip_generic (s : ShortcutSpec) (hm : s.hasModifier = true)
    (supTok ctlTok keyTok : List Char)
    (hsup : classifyMod supTok = some .sup)
    (hctl : classifyMod ctlTok = some .ctl)
    (hmod : classifyMod keyTok = none)
    (hparse : parseKey keyTok = some s.key) :
    parseTokens (modTokens s supTok ctlTok ++ [keyTok]) = some s := by
  cases s with
  | mk sup ctl alt sh k =>
    have hm' : (sup || ctl || alt || sh) = true := hm
    have hkey := parseTokensGo_key_singleton sup ctl alt sh k keyTok hmod hparse hm'
    have hstep_sup : ∀ rest, parseTokensGo false false false false none (supTok :: rest) =
        parseTokensGo true false false false none rest := by
      intro rest; rw [parseTokensGo, hsup]
    have hstep_ctl : ∀ supB rest, parseTokensGo supB false false false none (ctlTok :: rest) =
        parseTokensGo supB true false false none rest := by
      intro supB rest; rw [parseTokensGo, hctl]
    have hstep_alt : ∀ supB ctlB rest,
        parseTokensGo supB ctlB false false none (['A', 'l', 't'] :: rest) =
        parseTokensGo supB ctlB true false none rest := by
      intro supB ctlB rest; rw [parseTokensGo, show classifyMod ['A', 'l', 't'] = some .alt from rfl]
    have hstep_sh : ∀ supB ctlB altB rest,
        parseTokensGo supB ctlB altB false none (['S', 'h', 'i', 'f', 't'] :: rest) =
        parseTokensGo supB ctlB altB true none rest := by
      intro supB ctlB altB rest; rw [parseTokensGo, show classifyMod ['S', 'h', 'i', 'f', 't'] = some .sh from rfl]
    cases sup <;> cases ctl <;> cases alt <;> cases sh <;>
      first
        | (exfalso; exact Bool.false_ne_true hm')
        | (simp only [parseTokens, modTokens, Bool.false_eq_true, ite_true, ite_false,
                      List.cons_append, List.nil_append,
                      hstep_sup, hstep_ctl, hstep_alt, hstep_sh, hkey])

theorem roundtrip_display (s : ShortcutSpec) (hm : s.hasModifier = true) :
    parseTokens s.toDisplayTokens = some s :=
  roundtrip_generic s hm ['S', 'u', 'p', 'e', 'r'] ['C', 't', 'r', 'l'] s.key.toCanonical
    rfl rfl (classifyMod_toCanonical_none s.key) (parseKey_toCanonical s.key)

theorem roundtrip_gtk (s : ShortcutSpec) (hm : s.hasModifier = true) :
    parseTokens s.toGtkTokens = some s :=
  roundtrip_generic s hm ['S', 'u', 'p', 'e', 'r'] ['C', 'o', 'n', 't', 'r', 'o', 'l'] s.key.toCanonical
    rfl rfl (classifyMod_toCanonical_none s.key) (parseKey_toCanonical s.key)

theorem roundtrip_xfce (s : ShortcutSpec) (hm : s.hasModifier = true) :
    parseTokens s.toXfceTokens = some s :=
  roundtrip_generic s hm ['S', 'u', 'p', 'e', 'r'] ['P', 'r', 'i', 'm', 'a', 'r', 'y'] s.key.toCanonical
    rfl rfl (classifyMod_toCanonical_none s.key) (parseKey_toCanonical s.key)

theorem roundtrip_kde (s : ShortcutSpec) (hm : s.hasModifier = true) :
    parseTokens s.toKdeTokens = some s :=
  roundtrip_generic s hm ['M', 'e', 't', 'a'] ['C', 't', 'r', 'l'] s.key.toKde
    rfl rfl (classifyMod_toKde_none s.key) (parseKey_toKde s.key)

/-! ### GVariant string escaping round-trip -/

def escapeGVariant : List Char → List Char
  | [] => []
  | '\\' :: rest => '\\' :: '\\' :: escapeGVariant rest
  | '\'' :: rest => '\\' :: '\'' :: escapeGVariant rest
  | c :: rest => c :: escapeGVariant rest

def unescapeGVariant : List Char → List Char
  | [] => []
  | '\\' :: c :: rest => c :: unescapeGVariant rest
  | c :: rest => c :: unescapeGVariant rest

theorem gvariant_escape_roundtrip (cs : List Char) :
    unescapeGVariant (escapeGVariant cs) = cs := by
  induction cs with
  | nil => rfl
  | cons c rest ih =>
    by_cases hbs : c = '\\'
    · subst hbs; simp [escapeGVariant, unescapeGVariant, ih]
    · by_cases hq : c = '\''
      · subst hq; simp [escapeGVariant, unescapeGVariant, ih]
      · simp [escapeGVariant, unescapeGVariant, hbs, ih]

/-! ### Custom keybindings list preservation (GNOME / Cinnamon) -/

def addBinding (xs : List String) (v : String) : List String :=
  if xs.contains v then xs else xs ++ [v]

def removeBinding (xs : List String) (v : String) : List String :=
  xs.filter (· != v)

theorem add_binding_preserves_existing {xs : List String} {v e : String}
    (he : e ∈ xs) : e ∈ addBinding xs v := by
  unfold addBinding
  split
  · exact he
  · exact List.mem_append_left [v] he

theorem remove_binding_removes_target (xs : List String) (v : String) :
    v ∉ removeBinding xs v := by
  simp [removeBinding]

theorem remove_binding_preserves_others {xs : List String} {v e : String}
    (he : e ∈ xs) (hne : e ≠ v) : e ∈ removeBinding xs v := by
  simp [removeBinding, he, hne]

theorem remove_add_inverse_when_absent {xs : List String} {v : String}
    (habs : v ∉ xs) : removeBinding (addBinding xs v) v = xs := by
  have hnc : xs.contains v = false := by
    match hb : xs.contains v with
    | false => rfl
    | true => exact absurd (List.contains_iff_mem.mp hb) habs
  simp only [addBinding, hnc, Bool.false_eq_true, ite_false, removeBinding, List.filter_append]
  have hf : xs.filter (· != v) = xs := by
    apply List.filter_eq_self.mpr
    intro e he
    simp only [bne_iff_ne, ne_eq]
    intro heq
    exact habs (heq ▸ he)
  simp [hf]

end VpnSwitcherProofs.Shortcut
