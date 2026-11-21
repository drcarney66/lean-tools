import Lean
open Lean

/-!
Prints the constants a module defines itself, one per line, in the name-literal
form lean4export accepts after `--`. Supports both classic `.olean` and Lean 4.35
multi-part `.olean` / `.olean.server` / `.olean.private`.
-/

def exportable (n : Name) : Bool :=
  !n.isInternal && n.components.all (· matches .str _ _)

def readFullModuleData (olean : System.FilePath) : IO ModuleData := do
  let priv := System.FilePath.mk (olean.toString ++ ".private")
  let serv := System.FilePath.mk (olean.toString ++ ".server")
  if ← priv.pathExists then
    let mut paths := #[olean]
    if ← serv.pathExists then paths := paths.push serv
    paths := paths.push priv
    let parts ← readModuleDataParts paths
    let some (d, _) := parts.back? | throw (IO.userError s!"{olean}: empty parts")
    pure d
  else
    pure (← readModuleData olean).1

def main (args : List String) : IO Unit := do
  initSearchPath (← findSysroot)
  for m in args do
    let mod ← readFullModuleData (← findOLean m.toName)
    for n in mod.constNames do
      if exportable n then IO.println (n.toString (escape := true))
