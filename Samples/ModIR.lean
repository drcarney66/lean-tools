module

/-!
Lean 4.35 `module`-enabled file producing `.olean`, `.olean.server`, `.olean.private`,
`.ir`, and `.ir.sig` for exercising multi-part `.olean` and `.ir` viewers.
-/

public section

private def stepBias (bias x : Nat) : Nat :=
  if x == 0 then bias else x * 2 + bias

def sumWithBias (n bias : Nat) : Nat :=
  let rec go (i acc : Nat) : Nat :=
    match i with
    | 0 => acc
    | k + 1 => go k (acc + stepBias bias i)
  go n 0

@[expose] def applyTwice (f : Nat → Nat) (x : Nat) : Nat :=
  f (f x)

def addOneTwice (x : Nat) : Nat :=
  applyTwice (stepBias 1) x

def formatSummary (label : String) (n : Nat) : String :=
  s!"{label}: {sumWithBias n 1}"

theorem applyTwice_id (x : Nat) : applyTwice (fun n => n) x = x := rfl

end
