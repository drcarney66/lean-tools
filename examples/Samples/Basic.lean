/-!
Classic (non-`module`) Lean file with inductive types, structures, dot-notation
methods, typeclasses, recursive functions, and constructive proofs.
-/

namespace Samples

inductive ExprTree where
  | leaf (val : Nat)
  | add (lhs rhs : ExprTree)
  | mul (lhs rhs : ExprTree)
  deriving Repr

def ExprTree.eval : ExprTree → Nat
  | .leaf n => n
  | .add l r => l.eval + r.eval
  | .mul l r => l.eval * r.eval

def ExprTree.size : ExprTree → Nat
  | .leaf _ => 1
  | .add l r => 1 + l.size + r.size
  | .mul l r => 1 + l.size + r.size

theorem ExprTree.size_pos (t : ExprTree) : 0 < t.size := by
  cases t with
  | leaf _ => exact Nat.zero_lt_one
  | add l r =>
    simp [ExprTree.size]
    omega
  | mul l r =>
    simp [ExprTree.size]
    omega

structure Counter where
  value : Nat
  step : Nat := 1
  deriving Repr

def Counter.tick (c : Counter) : Counter :=
  { c with value := c.value + c.step }

def Counter.add (c : Counter) (k : Nat) : Counter :=
  { c with value := c.value + k }

class Measurable (α : Type) where
  measure : α → Nat

instance : Measurable ExprTree where
  measure := ExprTree.size

instance : Measurable Counter where
  measure c := c.value

def totalMeasure {α : Type} [Measurable α] (xs : List α) : Nat :=
  xs.foldl (fun acc x => acc + Measurable.measure x) 0

theorem Counter.tick_value (c : Counter) : c.tick.value = c.value + c.step := rfl

end Samples
