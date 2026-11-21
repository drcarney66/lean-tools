import Lean
open Lean Meta

/-!
Extract constants of compiled Lean 4.35 modules into compact interned JS data
dumps (`data/mod/<Module>.js`) and metadata (`data/semantic-meta.json`) for the
generic viewers in `viewer/`.

Supports Lean 4.35 multi-part `.olean` / `.olean.server` / `.olean.private`,
external library search directories (`--search-dir`), source root mappings
(`--src-map`), explicit modules tagged by library (`--mod Lib:Module`), and
core library closure extraction (`--core-roots`, `--core-mods`).
-/

def kindIdxOf : ConstantInfo → Nat
  | .inductInfo _ => 0
  | .ctorInfo _   => 1
  | .recInfo _    => 2
  | .defnInfo _   => 3
  | .thmInfo _    => 4
  | .axiomInfo _  => 5
  | .opaqueInfo _ => 6
  | .quotInfo _   => 7

def isUnsafeConst : ConstantInfo → Bool
  | .axiomInfo v  => v.isUnsafe
  | .defnInfo v   => v.safety == .unsafe
  | .opaqueInfo v => v.isUnsafe
  | .inductInfo v => v.isUnsafe
  | .ctorInfo v   => v.isUnsafe
  | .recInfo v    => v.isUnsafe
  | .thmInfo _    => false
  | .quotInfo _   => false

def generatedSuffixes : List String :=
  ["eq_def", "injEq", "inj", "sizeOf_spec", "ctorIdx", "toCtorIdx", "noConfusionType",
   "noConfusion", "below", "brecOn", "binductionOn", "casesOn", "recOn", "ibelow",
   "ctorElim", "ctorElimType", "ofNat"]

def userName (n : Name) : Name := (privateToUserName? n).getD n

def isGenerated (n : Name) : MetaM Bool := do
  let env ← getEnv
  if isAuxRecursor env n || isNoConfusion env n then return true
  if ← isMatcher n then return true
  let u := userName n
  if u.isInternal then return true
  match u with
  | .str _ s =>
    return generatedSuffixes.contains s || s.startsWith "eq_" || s.startsWith "match_"
      || s.startsWith "proof_"
  | _ => return true

def clip (s : String) (max : Nat := 30000) : String :=
  if s.length > max then (s.take max).toString ++ "\n... (truncated)" else s

def utf16Length (s : String) : Nat :=
  s.foldl (fun n c => n + if c.val > 0xFFFF then 2 else 1) 0

/-- Collect `[utf16Offset, utf16Length, targetConstantName]` for dot-notation fields. -/
partial def fieldSpans (infos : Std.TreeMap Nat Elab.Info) :
    Widget.TaggedText (Nat × Nat) → StateM (Nat × Array (Nat × Nat × String)) Unit
  | .text s => modify fun (pos, spans) => (pos + utf16Length s, spans)
  | .append ts => ts.forM (fieldSpans infos)
  | .tag (n, _) t => do
    fieldSpans infos t
    let some (.ofTermInfo ti) := infos.get? n | return
    let .const c _ := ti.expr.getAppFn | return
    let .str _ f := c | return
    if t.stripTags.endsWith ("." ++ f) then
      modify fun (pos, spans) =>
        (pos, spans.push (pos - utf16Length f, utf16Length f, c.toString))

def pp (e : Expr) (max : Nat := 30000) : MetaM (String × Array (Nat × Nat × String)) := do
  try
    let r ← ppExprWithInfos e
    let tt := Widget.TaggedText.prettyTagged r.fmt (w := 100)
    let ((), (_, spans)) := (fieldSpans r.infos tt).run (0, #[])
    return (clip tt.stripTags max, spans)
  catch _ => return ("(pretty printer failed)", #[])

def raw (e : Expr) : String := clip (toString e)

def strs (xs : List String) : Json := Json.arr (xs.map Json.str).toArray

def namesJson (xs : Array Name) : Json := strs (xs.toList.map (·.toString))

def lastPart (s : String) : String := ((s.splitOn ".").getLast?).getD s

def infoRows (ci : ConstantInfo) : MetaM (List (String × String)) := do
  let env ← getEnv
  let mut rows : List (String × String) := []
  match ci with
  | .inductInfo v =>
    rows := [("parameters", toString v.numParams), ("indices", toString v.numIndices),
      ("constructors", ", ".intercalate (v.ctors.map toString)),
      ("recursive", toString v.isRec), ("reflexive", toString v.isReflexive),
      ("nested", toString v.numNested)]
    if v.all.length > 1 then rows := rows ++ [("mutual with", ", ".intercalate (v.all.map toString))]
    if isStructure env ci.name then rows := rows ++ [("structure", "yes")]
    if isClass env ci.name then rows := rows ++ [("class", "yes")]
  | .ctorInfo v =>
    rows := [("inductive", toString v.induct), ("constructor index", toString v.cidx),
      ("parameters", toString v.numParams), ("fields", toString v.numFields)]
  | .recInfo v =>
    rows := [("parameters", toString v.numParams), ("indices", toString v.numIndices),
      ("motives", toString v.numMotives), ("minors", toString v.numMinors),
      ("k-like reduction", toString v.k)]
  | .defnInfo v =>
    rows := [("reducibility", lastPart (toString (repr (getReducibilityStatusCore env ci.name)))),
      ("safety", lastPart (toString (repr v.safety)))]
  | _ => pure ()
  if (← isInstance ci.name) then rows := rows ++ [("instance", "yes")]
  return rows

partial def axiomsOf (env : Environment) (n : Name) :
    StateM (Std.HashMap Name NameSet) NameSet := do
  if let some s := (← get).get? n then return s
  modify (·.insert n {})
  let s ← match env.find? n with
    | some (.axiomInfo _) => pure (({} : NameSet).insert n)
    | some ci => ci.getUsedConstantsAsSet.toList.foldlM (init := {}) fun acc m => do
        return (← axiomsOf env m).foldl NameSet.insert acc
    | none => pure {}
  modify (·.insert n s)
  return s

structure Limits where
  value : Nat := 30000
  rawValue : Nat := 30000

structure RefInterner where
  map : Std.HashMap String Nat := {}
  list : Array String := #[]

def internRef (s : String) : StateM RefInterner Nat := do
  let st ← get
  if let some i := st.map.get? s then return i
  let i := st.list.size
  set { map := st.map.insert s i, list := st.list.push s : RefInterner }
  return i

def internSpans (spans : Array (Nat × Nat × String)) : StateM RefInterner Json := do
  let arr ← spans.mapM fun (off, len, target) => do
    let idx ← internRef target
    return Json.arr #[toJson off, toJson len, toJson idx]
  return Json.arr arr

def internNames (ns : Array Name) : StateM RefInterner Json := do
  let arr ← ns.mapM fun n => do
    let idx ← internRef n.toString
    return toJson idx
  return Json.arr arr

structure RawConst where
  name : String
  display : String
  kindIdx : Nat
  flags : Nat
  line : Nat
  levels : Array Name
  typePretty : String
  typeSpans : Array (Nat × Nat × String)
  typeRaw : Option String
  valPretty : Option String
  valSpans : Array (Nat × Nat × String)
  valRaw : Option String
  uses : Array Name
  axioms : Option (Array Name)
  info : List (String × String)
  rules : Option (Array (String × Nat × String × Array (Nat × Nat × String) × String))
  doc : Option String

def collectConst (cache : IO.Ref (Std.HashMap Name NameSet)) (lim : Limits) (ci : ConstantInfo)
    (line : Option Nat) : MetaM RawConst := do
  let n := ci.name
  let env ← getEnv
  let flags : Nat :=
    (if isPrivateName n then 1 else 0) +
    (if (← isGenerated n) then 2 else 0) +
    (if isUnsafeConst ci then 4 else 0)
  let (typePretty, typeSpans) ← pp ci.type
  let (valPretty, valSpans, valRaw) ← match ci.value? (allowOpaque := true) with
    | some v =>
      let (vp, vs) ← pp v lim.value
      let r := toString v
      let vr := if r.length <= lim.rawValue then some r else none
      pure (some vp, vs, vr)
    | none => pure (none, #[], none)
  let rules ← match ci with
    | .recInfo r =>
      let rs ← r.rules.mapM fun rule => do
        let (rp, rspans) ← pp rule.rhs
        return (rule.ctor.toString, rule.nfields, rp, rspans, raw rule.rhs)
      pure (some rs.toArray)
    | _ => pure none
  let axioms ← if ci matches .defnInfo _ | .thmInfo _ | .opaqueInfo _ then
      let (axs, c) := (axiomsOf env n).run (← cache.get)
      cache.set c
      pure (some (axs.toArray.qsort Name.lt))
    else
      pure none
  let doc ← findDocString? env n
  return {
    name := n.toString
    display := (userName n).toString
    kindIdx := kindIdxOf ci
    flags
    line := line.getD 0
    levels := ci.levelParams.toArray
    typePretty
    typeSpans
    typeRaw := some (raw ci.type)
    valPretty
    valSpans
    valRaw
    uses := (ci.getUsedConstantsAsSet.erase n).toArray.qsort Name.lt
    axioms
    info := ← infoRows ci
    rules
    doc
  }

def encodeRawConst (rc : RawConst) : StateM RefInterner Json := do
  let typeSpansJson ← internSpans rc.typeSpans
  let valSpansJson ← internSpans rc.valSpans
  let usesJson ← internNames rc.uses
  let axiomsJson ← match rc.axioms with
    | some axs => internNames axs
    | none => pure Json.null
  let infoJson := Json.arr (rc.info.map fun (k, v) => strs [k, v]).toArray
  let rulesJson ← match rc.rules with
    | some rs =>
      let arr ← rs.mapM fun (ctor, nf, rp, rspans, rraw) => do
        let sp ← internSpans rspans
        return Json.arr #[Json.str ctor, toJson nf, Json.str rp, sp, Json.str rraw]
      pure (Json.arr arr)
    | none => pure Json.null
  let optStr : Option String → Json
    | some s => Json.str s
    | none => Json.null
  return Json.arr #[
    Json.str rc.name,
    Json.str rc.display,
    toJson rc.kindIdx,
    toJson rc.flags,
    toJson rc.line,
    namesJson rc.levels,
    Json.str rc.typePretty,
    typeSpansJson,
    optStr rc.typeRaw,
    optStr rc.valPretty,
    valSpansJson,
    optStr rc.valRaw,
    usesJson,
    axiomsJson,
    infoJson,
    rulesJson,
    optStr rc.doc
  ]

partial def lineOf (lines : Std.HashMap Name Nat) (n : Name) : Option Nat :=
  match lines.get? n with
  | some l => some l
  | none => match n with
    | .str p _ | .num p _ => lineOf lines p
    | .anonymous => none

def closureSummary (env : Environment) : Json := Id.run do
  let mut roots : Std.HashMap String (Nat × Nat) := {}
  for i in [0:env.header.moduleNames.size] do
    let r := env.header.moduleNames[i]!.getRoot.toString
    let (m, c) := roots.getD r (0, 0)
    roots := roots.insert r (m + 1, c + env.header.moduleData[i]!.constNames.size)
  let rows := roots.toList.toArray.qsort (fun a b => a.2.1 > b.2.1 || (a.2.1 == b.2.1 && a.1 < b.1))
  return Json.arr (rows.map fun (r, (m, c)) => Json.arr #[Json.str r, toJson m, toJson c])

structure ModuleOutput where
  modName : Name
  libLabel : String
  srcPath : String
  total : Nat
  shown : Nat
  imports : Array Name
  closure : Json
  constNames : Array Name
  pageJson : Json

def buildModuleOutput (cache : IO.Ref (Std.HashMap Name NameSet)) (mod : Name) (libLabel srcPath : String)
    (keep : Name → Bool := fun _ => true) (lim : Limits := {}) : MetaM ModuleOutput := do
  let env ← getEnv
  let some idx := env.getModuleIdx? mod | throwError "module {mod} is not loaded"
  let data := env.header.moduleData[idx.toNat]!
  let cis := (data.constNames.filter keep).filterMap env.find?
  let mut lines : Std.HashMap Name Nat := {}
  for ci in cis do
    if let some r ← findDeclarationRanges? ci.name then
      lines := lines.insert (userName ci.name) r.range.pos.line
  let sorted := cis.qsort fun a b =>
    let la := (lineOf lines (userName a.name)).getD 0
    let lb := (lineOf lines (userName b.name)).getD 0
    la < lb || (la == lb && (userName a.name).toString < (userName b.name).toString)
  let rawConsts ← sorted.mapM fun ci => collectConst cache lim ci (lineOf lines (userName ci.name))
  let ((constsJson, refs), _) := (do
    let cs ← rawConsts.mapM encodeRawConst
    let st ← get
    return (cs, st.list)).run {}
  let imports := data.imports.map (·.module)
  let closure := closureSummary env
  let pageJson := Json.mkObj [
    ("fmt", toJson (1 : Nat)),
    ("mod", Json.str mod.toString),
    ("lib", Json.str libLabel),
    ("src", Json.str srcPath),
    ("total", toJson data.constNames.size),
    ("imports", namesJson imports),
    ("closure", closure),
    ("refs", strs refs.toList),
    ("consts", Json.arr constsJson)
  ]
  return {
    modName := mod
    libLabel
    srcPath
    total := data.constNames.size
    shown := sorted.size
    imports
    closure
    constNames := sorted.map (·.name)
    pageJson
  }

partial def closure (env : Environment) (seeds : List Name) : NameSet := Id.run do
  let mut seen : NameSet := {}
  let mut todo := seeds
  repeat
    match todo with
    | [] => break
    | n :: rest =>
      todo := rest
      if seen.contains n then continue
      seen := seen.insert n
      if let some ci := env.find? n then todo := ci.getUsedConstantsAsSet.toList ++ todo
  return seen

def writeLtvJs (path key : String) (data : Json) : IO Unit := do
  let content :=
    "window.LTV_DATA = window.LTV_DATA || {};\nwindow.LTV_DATA[" ++
      (Json.str key).compress ++ "] = " ++ data.compress ++ ";\n"
  IO.FS.writeFile path content

def coreSource (sysroot : System.FilePath) (m : Name) : String :=
  (sysroot / "src" / "lean" / (m.toString.replace "." "/" ++ ".lean")).toString

def resolveSource (sysroot : System.FilePath) (srcMaps : List (String × String)) (m : Name) : IO String := do
  let s := m.toString
  let rel := s.replace "." "/" ++ ".lean"
  let mut best : Option (String × String) := none
  for (pfx, dir) in srcMaps do
    if s == pfx || s.startsWith (pfx ++ ".") then
      let candidate := (System.FilePath.mk dir / rel)
      if ← candidate.pathExists then
        return candidate.toString
      match best with
      | none => best := some (pfx, candidate.toString)
      | some (bp, _) => if pfx.length > bp.length then best := some (pfx, candidate.toString)
  if let some (_, path) := best then
    return path
  let coreCandidate := sysroot / "src" / "lean" / rel
  if ← coreCandidate.pathExists then return coreCandidate.toString
  let lakeCandidate := sysroot / "src" / "lean" / "lake" / rel
  if ← lakeCandidate.pathExists then return lakeCandidate.toString
  return coreSource sysroot m

def metaCtx : Core.Context := {
  fileName := "<olean-extract>"
  fileMap := default
  options := ({} : Options).setBool `pp.proofs true
  maxHeartbeats := 0
}

unsafe def loadEnv (m : Name) : IO Environment := do
  enableInitializersExecution
  importModules #[{ module := m }] {} (loadExts := true)

structure CliOpts where
  outDir : Option String := none
  searchDirs : List String := []
  srcMaps : List (String × String) := []
  mods : List (String × Name) := []
  coreRoots : List Name := []
  coreMods : List Name := []

def commaNames (s : String) : List Name :=
  (s.splitOn ",").filter (· != "") |>.map String.toName

def splitOnce (sep : String) (s : String) : Option (String × String) :=
  match s.splitOn sep with
  | a :: b :: rest => some (a, sep.intercalate (b :: rest))
  | _ => none

def parseCli (args : List String) : Except String CliOpts := do
  let mut opts : CliOpts := {}
  let mut rest := args
  while !rest.isEmpty do
    match rest with
    | "--search-dir" :: d :: xs =>
      opts := { opts with searchDirs := opts.searchDirs ++ [d] }; rest := xs
    | "--src-map" :: spec :: xs =>
      let some (p, d) := splitOnce "=" spec
        | throw s!"invalid --src-map '{spec}', expected PREFIX=DIR"
      opts := { opts with srcMaps := opts.srcMaps ++ [(p, d)] }; rest := xs
    | "--mod" :: spec :: xs =>
      let some (lib, m) := splitOnce ":" spec
        | throw s!"invalid --mod '{spec}', expected LIB:MODULE"
      opts := { opts with mods := opts.mods ++ [(lib, m.toName)] }; rest := xs
    | "--core-roots" :: s :: xs =>
      opts := { opts with coreRoots := opts.coreRoots ++ commaNames s }; rest := xs
    | "--core-mods" :: s :: xs =>
      opts := { opts with coreMods := opts.coreMods ++ commaNames s }; rest := xs
    | flag :: _ =>
      if flag.startsWith "-" then throw s!"unknown flag: {flag}"
      else
        if opts.outDir.isSome then throw s!"unexpected extra argument: {flag}"
        opts := { opts with outDir := some flag }
        rest := rest.tail!
    | [] => break
  if opts.outDir.isNone then throw "missing <outdir>"
  return opts

unsafe def runExtract (opts : CliOpts) : IO UInt32 := do
  let some outDir := opts.outDir | return 1
  let sysroot ← findSysroot
  initSearchPath sysroot
  if !opts.searchDirs.isEmpty then
    let sp ← searchPathRef.get
    searchPathRef.set (opts.searchDirs.map System.FilePath.mk ++ sp)

  IO.FS.createDirAll (outDir ++ "/data/mod")

  let cache ← IO.mkRef ({} : Std.HashMap Name NameSet)
  let mut metaModules : Array Json := #[]
  let mut explicitSet : NameSet := {}

  -- Explicit project and external modules
  for (libLabel, m) in opts.mods do
    explicitSet := explicitSet.insert m
    let env ← loadEnv m
    let src ← resolveSource sysroot opts.srcMaps m
    cache.set {}
    let (mo, _) ← (buildModuleOutput cache m libLabel src : MetaM ModuleOutput).run' {} {}
      |>.toIO metaCtx { env }
    writeLtvJs s!"{outDir}/data/mod/{m}.js" s!"mod:{m}" mo.pageJson
    metaModules := metaModules.push <| Json.mkObj [
      ("module", Json.str m.toString),
      ("lib", Json.str libLabel),
      ("src", Json.str src),
      ("total", toJson mo.total),
      ("shown", toJson mo.shown),
      ("imports", namesJson mo.imports),
      ("closure", mo.closure),
      ("constNames", namesJson mo.constNames)
    ]
    IO.println s!"olean-extract: wrote {libLabel}:{m} ({mo.shown} constants)"

  -- Core library closure
  if !opts.coreRoots.isEmpty || !opts.coreMods.isEmpty then
    let env ← loadEnv `Init
    let modOf (n : Name) : Option Name :=
      (env.getModuleIdxFor? n).map (env.header.moduleNames[·.toNat]!)
    let seeds := env.constants.map₁.toList.filterMap fun (n, _) =>
      if opts.coreRoots.contains (userName n).getRoot || (modOf n).any opts.coreMods.contains then
        some n
      else none
    let keep := closure env seeds
    let mut byMod : Std.HashMap Name (Array Name) := {}
    for n in keep.toList do
      if let some m := modOf n then
        byMod := byMod.insert m ((byMod.getD m #[]).push n)
    let coreMods := byMod.toList.map (·.1) |>.toArray.qsort Name.lt
    cache.set {}
    let coreLim : Limits := { value := 8000, rawValue := 2000 }
    for m in coreMods do
      if explicitSet.contains m then continue
      let src ← resolveSource sysroot opts.srcMaps m
      let (mo, _) ← (buildModuleOutput cache m "core" src keep.contains coreLim : MetaM ModuleOutput).run' {} {}
        |>.toIO metaCtx { env }
      writeLtvJs s!"{outDir}/data/mod/{m}.js" s!"mod:{m}" mo.pageJson
      metaModules := metaModules.push <| Json.mkObj [
        ("module", Json.str m.toString),
        ("lib", Json.str "core"),
        ("src", Json.str src),
        ("total", toJson mo.total),
        ("shown", toJson mo.shown),
        ("imports", namesJson mo.imports),
        ("closure", mo.closure),
        ("constNames", namesJson mo.constNames)
      ]
    IO.println s!"olean-extract: wrote {coreMods.size} core modules ({keep.size} constants)"

  let metaJson := Json.mkObj [
    ("modules", Json.arr metaModules),
    ("coreRoots", namesJson opts.coreRoots.toArray),
    ("coreMods", namesJson opts.coreMods.toArray)
  ]
  IO.FS.writeFile s!"{outDir}/data/semantic-meta.json" metaJson.compress
  return 0

unsafe def main (args : List String) : IO UInt32 := do
  match parseCli args with
  | .ok opts => runExtract opts
  | .error err =>
    IO.eprintln s!"error: {err}"
    IO.eprintln "usage: olean-extract [--search-dir DIR]... [--src-map PFX=DIR]... [--mod LIB:MOD]... [--core-roots R,...] [--core-mods M,...] <outdir>"
    return 1
