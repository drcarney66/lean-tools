//! Streaming `lean4export` 3.1.0 NDJSON parser, exact byte-offset indexer, and sharded binary dump writer.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

use crate::base64::{encode_u32_le};
use crate::json::{JsonVal, parse_json, push_str, write_ltv_js};

const EXPR_CHUNK_SIZE: usize = 65_536;
const LINE_CHUNK_SIZE: usize = 65_536;

const REC_META: u32 = 0;
const REC_NAME: u32 = 1;
const REC_LEVEL: u32 = 2;
const REC_EXPR: u32 = 3;
const REC_DECL: u32 = 4;
const REC_OTHER: u32 = 5;

const OP_BVAR: u32 = 0;
const OP_SORT: u32 = 1;
const OP_CONST: u32 = 2;
const OP_APP: u32 = 3;
const OP_LAM: u32 = 4;
const OP_FORALL: u32 = 5;
const OP_LET: u32 = 6;
const OP_PROJ: u32 = 7;
const OP_NAT: u32 = 8;
const OP_STR: u32 = 9;
const OP_OTHER: u32 = 10;

#[derive(Clone, Copy)]
struct LevelEntry {
  kind: u32, // 0=zero, 1=succ, 2=max, 3=imax, 4=param
  a: u32,
  b: u32,
}

#[derive(Clone)]
enum RawExpr {
  BVar(u32),
  Sort(u32),
  Const { name: u32, us: Vec<u32> },
  App { fun: u32, arg: u32 },
  Lam { info: u32, name: u32, ty: u32, body: u32 },
  Forall { info: u32, name: u32, ty: u32, body: u32 },
  Let { nondep: bool, name: u32, ty: u32, value: u32, body: u32 },
  Proj { struct_name: u32, idx: u32, expr: u32 },
  Nat(String),
  Str(String),
  Other,
}

#[derive(Clone)]
struct RecRuleData {
  ctor: u32,
  nfields: u32,
  rhs: u32,
}

#[derive(Clone)]
struct IndTypeData {
  name: u32,
  level_params: Vec<u32>,
  ty: u32,
  num_params: u32,
  num_indices: u32,
  all: Vec<u32>,
  ctors: Vec<u32>,
  num_nested: u32,
  is_rec: bool,
  is_unsafe: bool,
  is_reflexive: bool,
}

#[derive(Clone)]
struct IndCtorData {
  name: u32,
  level_params: Vec<u32>,
  ty: u32,
  induct: u32,
  cidx: u32,
  num_params: u32,
  num_fields: u32,
  is_unsafe: bool,
}

#[derive(Clone)]
struct IndRecData {
  name: u32,
  level_params: Vec<u32>,
  ty: u32,
  all: Vec<u32>,
  num_params: u32,
  num_indices: u32,
  num_motives: u32,
  num_minors: u32,
  rules: Vec<RecRuleData>,
  k: bool,
  is_unsafe: bool,
}

#[derive(Clone)]
enum UnitData {
  Axiom {
    name: u32,
    level_params: Vec<u32>,
    ty: u32,
    is_unsafe: bool,
  },
  Def {
    name: u32,
    level_params: Vec<u32>,
    ty: u32,
    value: u32,
    hints: String,
    hints_reg: Option<u32>,
    safety: String,
    all: Vec<u32>,
  },
  Thm {
    name: u32,
    level_params: Vec<u32>,
    ty: u32,
    value: u32,
    all: Vec<u32>,
  },
  Opaque {
    name: u32,
    level_params: Vec<u32>,
    ty: u32,
    value: u32,
    is_unsafe: bool,
    all: Vec<u32>,
  },
  Quot {
    name: u32,
    level_params: Vec<u32>,
    ty: u32,
    kind: String,
  },
  Inductive {
    ctors: Vec<IndCtorData>,
    recs: Vec<IndRecData>,
    types: Vec<IndTypeData>,
  },
}

struct DeclCard {
  name: u32,
  kind_idx: u8,
  flags: u8,
  line_idx: usize,
  ty_expr: u32,
  val_expr: Option<u32>,
  level_params: Vec<u32>,
  uses: Vec<u32>,
  axioms: Option<Vec<u32>>,
  info: Vec<(String, String)>,
  rules: Option<Vec<RecRuleData>>,
  preview: String,
}

struct ExprShard {
  exprs_u32: Vec<u32>,
  extra_u32: Vec<u32>,
  lits: Vec<String>,
}

struct LineShard {
  start_byte: u64,
  lens: Vec<u32>,
  recs: Vec<u32>, // 2 * u32 per line
  raw_overrides: Vec<(usize, String)>,
}

pub struct NdjsonSummary {
  pub name: String,
  pub source: String,
  pub total_bytes: u64,
  pub total_lines: usize,
  pub num_decls: usize,
  pub num_exprs: usize,
  pub lean_version: String,
  pub format_version: String,
}

fn parse_u32_field(obj: &JsonVal, key: &str) -> Result<u32, String> {
  let n = obj
    .get(key)
    .and_then(JsonVal::as_u64)
    .ok_or_else(|| format!("missing integer field '{key}'"))?;
  u32::try_from(n).map_err(|_| format!("field '{key}' exceeds u32: {n}"))
}

fn parse_bool_field(obj: &JsonVal, key: &str) -> Result<bool, String> {
  obj
    .get(key)
    .and_then(JsonVal::as_bool)
    .ok_or_else(|| format!("missing bool field '{key}'"))
}

fn parse_str_field<'a>(obj: &'a JsonVal, key: &str) -> Result<&'a str, String> {
  obj
    .get(key)
    .and_then(JsonVal::as_str)
    .ok_or_else(|| format!("missing string field '{key}'"))
}

fn parse_u32_arr(obj: &JsonVal, key: &str) -> Result<Vec<u32>, String> {
  let arr = obj
    .get(key)
    .and_then(JsonVal::as_arr)
    .ok_or_else(|| format!("missing array field '{key}'"))?;
  arr
    .iter()
    .map(|v| {
      let n = v.as_u64().ok_or_else(|| format!("non-integer in '{key}'"))?;
      u32::try_from(n).map_err(|_| format!("integer overflow in '{key}': {n}"))
    })
    .collect()
}

fn binder_code(s: &str) -> u32 {
  match s {
    "default" => 0,
    "implicit" => 1,
    "strictImplicit" => 2,
    "instImplicit" => 3,
    _ => 0,
  }
}

fn binder_str(code: u32) -> &'static str {
  match code {
    1 => "implicit",
    2 => "strictImplicit",
    3 => "instImplicit",
    _ => "default",
  }
}

fn fmt_u32_list(out: &mut String, xs: &[u32]) {
  out.push('[');
  for (i, &x) in xs.iter().enumerate() {
    if i > 0 {
      out.push(',');
    }
    let _ = write!(out, "{x}");
  }
  out.push(']');
}

fn canonical_unit_line(u: &UnitData) -> String {
  let mut out = String::new();
  match u {
    UnitData::Axiom {
      name,
      level_params,
      ty,
      is_unsafe,
    } => {
      out.push_str(r#"{"axiom":{"isUnsafe":"#);
      let _ = write!(out, "{is_unsafe},\"levelParams\":");
      fmt_u32_list(&mut out, level_params);
      let _ = write!(out, ",\"name\":{name},\"type\":{ty}}}}}");
    }
    UnitData::Def {
      name,
      level_params,
      ty,
      value,
      hints,
      hints_reg,
      safety,
      all,
    } => {
      out.push_str(r#"{"def":{"all":"#);
      fmt_u32_list(&mut out, all);
      out.push_str(",\"hints\":");
      if let Some(n) = hints_reg {
        let _ = write!(out, "{{\"regular\":{n}}}");
      } else {
        push_str(&mut out, hints);
      }
      out.push_str(",\"levelParams\":");
      fmt_u32_list(&mut out, level_params);
      let _ = write!(out, ",\"name\":{name},\"safety\":");
      push_str(&mut out, safety);
      let _ = write!(out, ",\"type\":{ty},\"value\":{value}}}}}");
    }
    UnitData::Thm {
      name,
      level_params,
      ty,
      value,
      all,
    } => {
      out.push_str(r#"{"thm":{"all":"#);
      fmt_u32_list(&mut out, all);
      out.push_str(",\"levelParams\":");
      fmt_u32_list(&mut out, level_params);
      let _ = write!(out, ",\"name\":{name},\"type\":{ty},\"value\":{value}}}}}");
    }
    UnitData::Opaque {
      name,
      level_params,
      ty,
      value,
      is_unsafe,
      all,
    } => {
      out.push_str(r#"{"opaque":{"all":"#);
      fmt_u32_list(&mut out, all);
      let _ = write!(out, ",\"isUnsafe\":{is_unsafe},\"levelParams\":");
      fmt_u32_list(&mut out, level_params);
      let _ = write!(out, ",\"name\":{name},\"type\":{ty},\"value\":{value}}}}}");
    }
    UnitData::Quot {
      name,
      level_params,
      ty,
      kind,
    } => {
      out.push_str(r#"{"quot":{"kind":"#);
      push_str(&mut out, kind);
      out.push_str(",\"levelParams\":");
      fmt_u32_list(&mut out, level_params);
      let _ = write!(out, ",\"name\":{name},\"type\":{ty}}}}}");
    }
    UnitData::Inductive { ctors, recs, types } => {
      out.push_str(r#"{"inductive":{"ctors":["#);
      for (i, c) in ctors.iter().enumerate() {
        if i > 0 {
          out.push(',');
        }
        let _ = write!(
          out,
          "{{\"cidx\":{},\"induct\":{},\"isUnsafe\":{},\"levelParams\":",
          c.cidx, c.induct, c.is_unsafe
        );
        fmt_u32_list(&mut out, &c.level_params);
        let _ = write!(
          out,
          ",\"name\":{},\"numFields\":{},\"numParams\":{},\"type\":{}}}",
          c.name, c.num_fields, c.num_params, c.ty
        );
      }
      out.push_str(r#"],"recs":["#);
      for (i, r) in recs.iter().enumerate() {
        if i > 0 {
          out.push(',');
        }
        out.push_str(r#"{"all":"#);
        fmt_u32_list(&mut out, &r.all);
        let _ = write!(
          out,
          ",\"isUnsafe\":{},\"k\":{},\"levelParams\":",
          r.is_unsafe, r.k
        );
        fmt_u32_list(&mut out, &r.level_params);
        let _ = write!(
          out,
          ",\"name\":{},\"numIndices\":{},\"numMinors\":{},\"numMotives\":{},\"numParams\":{},\"rules\":[",
          r.name, r.num_indices, r.num_minors, r.num_motives, r.num_params
        );
        for (ri, rule) in r.rules.iter().enumerate() {
          if ri > 0 {
            out.push(',');
          }
          let _ = write!(
            out,
            "{{\"ctor\":{},\"nfields\":{},\"rhs\":{}}}",
            rule.ctor, rule.nfields, rule.rhs
          );
        }
        let _ = write!(out, r#"],"type":{}}}"#, r.ty);
      }
      out.push_str(r#"],"types":["#);
      for (i, t) in types.iter().enumerate() {
        if i > 0 {
          out.push(',');
        }
        out.push_str(r#"{"all":"#);
        fmt_u32_list(&mut out, &t.all);
        out.push_str(r#","ctors":"#);
        fmt_u32_list(&mut out, &t.ctors);
        let _ = write!(
          out,
          ",\"isRec\":{},\"isReflexive\":{},\"isUnsafe\":{},\"levelParams\":",
          t.is_rec, t.is_reflexive, t.is_unsafe
        );
        fmt_u32_list(&mut out, &t.level_params);
        let _ = write!(
          out,
          ",\"name\":{},\"numIndices\":{},\"numNested\":{},\"numParams\":{},\"type\":{}}}",
          t.name, t.num_indices, t.num_nested, t.num_params, t.ty
        );
      }
      out.push_str("]}}");
    }
  }
  out
}

fn is_generated_name(full: &str) -> bool {
  if full.is_empty() {
    return true;
  }
  let mut has_private = false;
  let mut parts = Vec::new();
  for seg in full.split('.') {
    if seg == "_private" {
      has_private = true;
    }
    if !has_private && (seg.starts_with('_') || seg.chars().all(|c| c.is_ascii_digit())) {
      return true;
    }
    parts.push(seg);
  }
  let last = parts.last().copied().unwrap_or("");
  matches!(
    last,
    "eq_def"
      | "injEq"
      | "inj"
      | "sizeOf_spec"
      | "ctorIdx"
      | "toCtorIdx"
      | "noConfusionType"
      | "noConfusion"
      | "below"
      | "brecOn"
      | "binductionOn"
      | "casesOn"
      | "recOn"
      | "ibelow"
      | "ctorElim"
      | "ctorElimType"
      | "ofNat"
  ) || last.starts_with("eq_")
    || last.starts_with("match_")
    || last.starts_with("proof_")
}

struct NdjsonStore {
  name_parents: Vec<u32>,
  name_payloads: Vec<String>,
  name_strs: Vec<String>,
  levels: Vec<LevelEntry>,
  exprs: Vec<Option<RawExpr>>,
  expr_uses_cache: Vec<Option<Vec<u32>>>,
}

impl NdjsonStore {
  fn new() -> Self {
    Self {
      name_parents: vec![0],
      name_payloads: vec![String::new()],
      name_strs: vec![String::new()],
      levels: vec![LevelEntry { kind: 0, a: 0, b: 0 }],
      exprs: Vec::new(),
      expr_uses_cache: Vec::new(),
    }
  }

  fn define_name(&mut self, id: u32, is_num: bool, pre: u32, payload: String) {
    let idx = id as usize;
    if idx >= self.name_parents.len() {
      self.name_parents.resize(idx + 1, u32::MAX);
      self.name_payloads.resize_with(idx + 1, String::new);
      self.name_strs.resize_with(idx + 1, String::new);
    }
    let packed = ((u32::from(is_num)) << 31) | (pre & 0x7FFF_FFFF);
    self.name_parents[idx] = packed;
    let pre_s = self.name_strs.get(pre as usize).map_or("", String::as_str);
    let full = if pre_s.is_empty() {
      payload.clone()
    } else {
      format!("{pre_s}.{payload}")
    };
    self.name_payloads[idx] = payload;
    self.name_strs[idx] = full;
  }

  fn name_str(&self, id: u32) -> &str {
    self.name_strs.get(id as usize).map_or("", String::as_str)
  }

  fn define_level(&mut self, id: u32, entry: LevelEntry) {
    let idx = id as usize;
    if idx >= self.levels.len() {
      self.levels.resize(idx + 1, LevelEntry { kind: 0, a: 0, b: 0 });
    }
    self.levels[idx] = entry;
  }

  fn define_expr(&mut self, id: u32, expr: RawExpr) {
    let idx = id as usize;
    if idx >= self.exprs.len() {
      self.exprs.resize(idx + 1, None);
      self.expr_uses_cache.resize(idx + 1, None);
    }
    self.exprs[idx] = Some(expr);
  }

  fn expr_uses(&mut self, root_id: u32) -> Vec<u32> {
    let mut stack = vec![(root_id, false)];
    let mut active = HashSet::new();
    while let Some((eid, done)) = stack.pop() {
      let idx = eid as usize;
      if self.expr_uses_cache.get(idx).and_then(|v| v.as_ref()).is_some() {
        continue;
      }
      let Some(expr) = self.exprs.get(idx).and_then(|v| v.as_ref()).cloned() else {
        continue;
      };
      if !done {
        if !active.insert(eid) {
          continue;
        }
        stack.push((eid, true));
        match &expr {
          RawExpr::App { fun, arg } => {
            stack.push((*arg, false));
            stack.push((*fun, false));
          }
          RawExpr::Lam { ty, body, .. } | RawExpr::Forall { ty, body, .. } => {
            stack.push((*body, false));
            stack.push((*ty, false));
          }
          RawExpr::Let { ty, value, body, .. } => {
            stack.push((*body, false));
            stack.push((*value, false));
            stack.push((*ty, false));
          }
          RawExpr::Proj { expr, .. } => stack.push((*expr, false)),
          _ => {}
        }
        continue;
      }
      active.remove(&eid);
      let mut set: HashSet<u32> = HashSet::new();
      match &expr {
        RawExpr::Const { name, .. } => {
          set.insert(*name);
        }
        RawExpr::App { fun, arg } => {
          for cid in [*fun, *arg] {
            if let Some(sub) = self.expr_uses_cache.get(cid as usize).and_then(|v| v.as_ref()) {
              set.extend(sub.iter().copied());
            }
          }
        }
        RawExpr::Lam { ty, body, .. } | RawExpr::Forall { ty, body, .. } => {
          for cid in [*ty, *body] {
            if let Some(sub) = self.expr_uses_cache.get(cid as usize).and_then(|v| v.as_ref()) {
              set.extend(sub.iter().copied());
            }
          }
        }
        RawExpr::Let { ty, value, body, .. } => {
          for cid in [*ty, *value, *body] {
            if let Some(sub) = self.expr_uses_cache.get(cid as usize).and_then(|v| v.as_ref()) {
              set.extend(sub.iter().copied());
            }
          }
        }
        RawExpr::Proj { struct_name, expr, .. } => {
          set.insert(*struct_name);
          if let Some(sub) = self.expr_uses_cache.get(*expr as usize).and_then(|v| v.as_ref()) {
            set.extend(sub.iter().copied());
          }
        }
        RawExpr::Nat(_) => {
          if let Some(pos) = self.name_strs.iter().position(|s| s == "Nat") {
            set.insert(pos as u32);
          }
        }
        _ => {}
      }
      let mut vec: Vec<u32> = set.into_iter().collect();
      vec.sort_unstable();
      if let Some(slot) = self.expr_uses_cache.get_mut(idx) {
        *slot = Some(vec);
      }
    }
    self
      .expr_uses_cache
      .get(root_id as usize)
      .and_then(|v| v.clone())
      .unwrap_or_default()
  }

  fn preview_expr(&self, eid: u32) -> String {
    let mut out = String::new();
    let mut binders: Vec<String> = Vec::new();
    self.fmt_preview(eid, &mut binders, &mut out, 0);
    if out.chars().count() > 140 {
      let mut clipped: String = out.chars().take(137).collect();
      clipped.push_str("...");
      clipped
    } else {
      out
    }
  }

  fn fmt_preview(&self, eid: u32, binders: &mut Vec<String>, out: &mut String, depth: usize) {
    if out.len() >= 160 || depth > 24 {
      if depth > 24 {
        out.push_str("...");
      }
      return;
    }
    let Some(Some(expr)) = self.exprs.get(eid as usize) else {
      let _ = write!(out, "#{eid}");
      return;
    };
    match expr {
      RawExpr::BVar(i) => {
        let rev = binders.len().checked_sub(*i as usize + 1);
        match rev.and_then(|k| binders.get(k)) {
          Some(nm) if !nm.is_empty() => out.push_str(nm),
          _ => {
            let _ = write!(out, "#{i}");
          }
        }
      }
      RawExpr::Sort(l) => {
        if *l == 0 {
          out.push_str("Prop");
        } else {
          out.push_str("Type");
        }
      }
      RawExpr::Const { name, .. } => {
        out.push_str(self.name_str(*name));
      }
      RawExpr::App { fun, arg } => {
        self.fmt_preview(*fun, binders, out, depth + 1);
        out.push(' ');
        let need_parens = matches!(
          self.exprs.get(*arg as usize).and_then(|x| x.as_ref()),
          Some(RawExpr::App { .. } | RawExpr::Lam { .. } | RawExpr::Forall { .. } | RawExpr::Let { .. })
        );
        if need_parens {
          out.push('(');
        }
        self.fmt_preview(*arg, binders, out, depth + 1);
        if need_parens {
          out.push(')');
        }
      }
      RawExpr::Lam { name, ty, body, .. } => {
        let bn = clean_binder(self.name_str(*name));
        out.push_str("fun (");
        out.push_str(&bn);
        out.push_str(" : ");
        self.fmt_preview(*ty, binders, out, depth + 1);
        out.push_str(") => ");
        binders.push(bn);
        self.fmt_preview(*body, binders, out, depth + 1);
        binders.pop();
      }
      RawExpr::Forall { name, ty, body, .. } => {
        let bn = clean_binder(self.name_str(*name));
        let uses_bvar0 = self.has_loose_bvar0(*body, 0, 0);
        if !uses_bvar0 {
          let parens = matches!(
            self.exprs.get(*ty as usize).and_then(|x| x.as_ref()),
            Some(RawExpr::Forall { .. } | RawExpr::Lam { .. })
          );
          if parens {
            out.push('(');
          }
          self.fmt_preview(*ty, binders, out, depth + 1);
          if parens {
            out.push(')');
          }
          out.push_str(" → ");
          binders.push(bn);
          self.fmt_preview(*body, binders, out, depth + 1);
          binders.pop();
        } else {
          out.push_str("∀ (");
          out.push_str(&bn);
          out.push_str(" : ");
          self.fmt_preview(*ty, binders, out, depth + 1);
          out.push_str("), ");
          binders.push(bn);
          self.fmt_preview(*body, binders, out, depth + 1);
          binders.pop();
        }
      }
      RawExpr::Let { name, value, body, .. } => {
        let bn = clean_binder(self.name_str(*name));
        out.push_str("let ");
        out.push_str(&bn);
        out.push_str(" := ");
        self.fmt_preview(*value, binders, out, depth + 1);
        out.push_str("; ");
        binders.push(bn);
        self.fmt_preview(*body, binders, out, depth + 1);
        binders.pop();
      }
      RawExpr::Proj { struct_name, idx, expr } => {
        self.fmt_preview(*expr, binders, out, depth + 1);
        let _ = write!(out, ".{}.{}", self.name_str(*struct_name), idx);
      }
      RawExpr::Nat(s) => out.push_str(s),
      RawExpr::Str(s) => {
        let _ = write!(out, "{s:?}");
      }
      RawExpr::Other => out.push_str("<mdata>"),
    }
  }

  fn has_loose_bvar0(&self, eid: u32, target: u32, depth: usize) -> bool {
    if depth > 24 {
      return true;
    }
    let Some(Some(expr)) = self.exprs.get(eid as usize) else {
      return false;
    };
    match expr {
      RawExpr::BVar(i) => *i == target,
      RawExpr::App { fun, arg } => {
        self.has_loose_bvar0(*fun, target, depth + 1) || self.has_loose_bvar0(*arg, target, depth + 1)
      }
      RawExpr::Lam { ty, body, .. } | RawExpr::Forall { ty, body, .. } => {
        self.has_loose_bvar0(*ty, target, depth + 1) || self.has_loose_bvar0(*body, target + 1, depth + 1)
      }
      RawExpr::Let { ty, value, body, .. } => {
        self.has_loose_bvar0(*ty, target, depth + 1)
          || self.has_loose_bvar0(*value, target, depth + 1)
          || self.has_loose_bvar0(*body, target + 1, depth + 1)
      }
      RawExpr::Proj { expr, .. } => self.has_loose_bvar0(*expr, target, depth + 1),
      _ => false,
    }
  }
}

fn clean_binder(s: &str) -> String {
  if let Some(pos) = s.find("._@.") {
    return s[..pos].to_string();
  }
  if s.is_empty() {
    "_".to_string()
  } else {
    s.to_string()
  }
}

pub fn write_ndjson_dump(
  out_dir: &Path,
  export_name: &str,
  input_path: &Path,
) -> Result<NdjsonSummary, String> {
  let file = File::open(input_path).map_err(|e| format!("{}: {e}", input_path.display()))?;
  let mut reader = BufReader::with_capacity(1 << 20, file);

  let mut store = NdjsonStore::new();
  let mut units: Vec<UnitData> = Vec::new();
  let mut decl_cards: Vec<DeclCard> = Vec::new();
  let mut axiom_names: HashSet<u32> = HashSet::new();
  let mut uses_by_name: HashMap<u32, Vec<u32>> = HashMap::new();
  let mut axioms_cache: HashMap<u32, Vec<u32>> = HashMap::new();

  let mut line_shards: Vec<LineShard> = Vec::new();
  let mut total_bytes: u64 = 0;
  let mut total_lines: usize = 0;

  let mut meta_exporter = String::new();
  let mut meta_exporter_ver = String::new();
  let mut meta_format_ver = String::new();
  let mut meta_lean_ver = String::new();
  let mut meta_git_hash = String::new();

  let mut raw_buf = Vec::with_capacity(4096);
  loop {
    raw_buf.clear();
    let read_n = reader
      .read_until(b'\n', &mut raw_buf)
      .map_err(|e| format!("{}: {e}", input_path.display()))?;
    if read_n == 0 {
      break;
    }
    let line_idx = total_lines;
    let line_byte_len = u32::try_from(read_n).map_err(|_| "line exceeds 4GB")?;
    let mut flags: u32 = 0;
    let mut trim_end = raw_buf.len();
    if trim_end > 0 && raw_buf[trim_end - 1] == b'\n' {
      flags |= 1;
      trim_end -= 1;
    }
    if trim_end > 0 && raw_buf[trim_end - 1] == b'\r' {
      flags |= 2;
      trim_end -= 1;
    }
    let line_str = std::str::from_utf8(&raw_buf[..trim_end])
      .map_err(|e| format!("{}: line {}: UTF-8 error: {e}", input_path.display(), line_idx + 1))?;

    if line_idx.is_multiple_of(LINE_CHUNK_SIZE) {
      line_shards.push(LineShard {
        start_byte: total_bytes,
        lens: Vec::with_capacity(LINE_CHUNK_SIZE),
        recs: Vec::with_capacity(LINE_CHUNK_SIZE * 2),
        raw_overrides: Vec::new(),
      });
    }
    let local_idx = line_idx % LINE_CHUNK_SIZE;
    let shard = line_shards.last_mut().ok_or("missing line shard")?;
    shard.lens.push(line_byte_len);

    let trimmed = line_str.trim();
    if trimmed.is_empty() {
      shard.recs.push((flags << 8) | REC_OTHER);
      shard.recs.push(0);
      shard.raw_overrides.push((local_idx, line_str.to_string()));
      total_bytes += u64::from(line_byte_len);
      total_lines += 1;
      continue;
    }

    let val = parse_json(trimmed)
      .map_err(|e| format!("{}: line {}: {e}", input_path.display(), line_idx + 1))?;

    let (rec_kind, rec_id, canonical): (u32, u32, Option<String>) = if let Some(m) = val.get("meta") {
      if let Some(exp) = m.get("exporter") {
        meta_exporter = exp.get("name").and_then(JsonVal::as_str).unwrap_or("").to_string();
        meta_exporter_ver = exp.get("version").and_then(JsonVal::as_str).unwrap_or("").to_string();
      }
      if let Some(fmt) = m.get("format") {
        meta_format_ver = fmt.get("version").and_then(JsonVal::as_str).unwrap_or("").to_string();
      }
      if let Some(lean) = m.get("lean") {
        meta_git_hash = lean.get("githash").and_then(JsonVal::as_str).unwrap_or("").to_string();
        meta_lean_ver = lean.get("version").and_then(JsonVal::as_str).unwrap_or("").to_string();
      }
      (REC_META, 0, None)
    } else if let Some(id_val) = val.get("in") {
      let id = u32::try_from(id_val.as_u64().ok_or("bad 'in'")?).map_err(|_| "in id overflow")?;
      if let Some(s_obj) = val.get("str") {
        let pre = parse_u32_field(s_obj, "pre")?;
        let s = parse_str_field(s_obj, "str")?.to_string();
        let mut canon = String::new();
        let _ = write!(canon, "{{\"in\":{id},\"str\":{{\"pre\":{pre},\"str\":");
        push_str(&mut canon, &s);
        canon.push_str("}}");
        store.define_name(id, false, pre, s);
        (REC_NAME, id, Some(canon))
      } else if let Some(n_obj) = val.get("num") {
        let i_u64 = n_obj.get("i").and_then(JsonVal::as_u64).ok_or("bad num.i")?;
        let pre = parse_u32_field(n_obj, "pre")?;
        let canon = format!("{{\"in\":{id},\"num\":{{\"i\":{i_u64},\"pre\":{pre}}}}}");
        store.define_name(id, true, pre, i_u64.to_string());
        (REC_NAME, id, Some(canon))
      } else {
        (REC_NAME, id, None)
      }
    } else if let Some(id_val) = val.get("il") {
      let id = u32::try_from(id_val.as_u64().ok_or("bad 'il'")?).map_err(|_| "il id overflow")?;
      if let Some(a_v) = val.get("succ") {
        let a = u32::try_from(a_v.as_u64().ok_or("bad succ")?).map_err(|_| "level overflow")?;
        store.define_level(id, LevelEntry { kind: 1, a, b: 0 });
        (REC_LEVEL, id, Some(format!("{{\"il\":{id},\"succ\":{a}}}")))
      } else if let Some(arr) = val.get("max").and_then(JsonVal::as_arr) {
        let a = u32::try_from(arr.first().and_then(JsonVal::as_u64).ok_or("bad max[0]")?)
          .map_err(|_| "level overflow")?;
        let b = u32::try_from(arr.get(1).and_then(JsonVal::as_u64).ok_or("bad max[1]")?)
          .map_err(|_| "level overflow")?;
        store.define_level(id, LevelEntry { kind: 2, a, b });
        (REC_LEVEL, id, Some(format!("{{\"il\":{id},\"max\":[{a},{b}]}}")))
      } else if let Some(arr) = val.get("imax").and_then(JsonVal::as_arr) {
        let a = u32::try_from(arr.first().and_then(JsonVal::as_u64).ok_or("bad imax[0]")?)
          .map_err(|_| "level overflow")?;
        let b = u32::try_from(arr.get(1).and_then(JsonVal::as_u64).ok_or("bad imax[1]")?)
          .map_err(|_| "level overflow")?;
        store.define_level(id, LevelEntry { kind: 3, a, b });
        (REC_LEVEL, id, Some(format!("{{\"il\":{id},\"imax\":[{a},{b}]}}")))
      } else if let Some(p_v) = val.get("param") {
        let a = u32::try_from(p_v.as_u64().ok_or("bad param")?).map_err(|_| "name overflow")?;
        store.define_level(id, LevelEntry { kind: 4, a, b: 0 });
        (REC_LEVEL, id, Some(format!("{{\"il\":{id},\"param\":{a}}}")))
      } else {
        (REC_LEVEL, id, None)
      }
    } else if let Some(id_val) = val.get("ie") {
      let id = u32::try_from(id_val.as_u64().ok_or("bad 'ie'")?).map_err(|_| "ie id overflow")?;
      if let Some(bv) = val.get("bvar").and_then(JsonVal::as_u64) {
        let idx = u32::try_from(bv).map_err(|_| "bvar overflow")?;
        store.define_expr(id, RawExpr::BVar(idx));
        (REC_EXPR, id, Some(format!("{{\"bvar\":{idx},\"ie\":{id}}}")))
      } else if let Some(l_v) = val.get("sort").and_then(JsonVal::as_u64) {
        let l = u32::try_from(l_v).map_err(|_| "sort level overflow")?;
        store.define_expr(id, RawExpr::Sort(l));
        (REC_EXPR, id, Some(format!("{{\"ie\":{id},\"sort\":{l}}}")))
      } else if let Some(c) = val.get("const") {
        let name = parse_u32_field(c, "name")?;
        let us = parse_u32_arr(c, "us")?;
        let mut canon = format!("{{\"const\":{{\"name\":{name},\"us\":");
        fmt_u32_list(&mut canon, &us);
        let _ = write!(canon, "}},\"ie\":{id}}}");
        store.define_expr(id, RawExpr::Const { name, us });
        (REC_EXPR, id, Some(canon))
      } else if let Some(a) = val.get("app") {
        let arg = parse_u32_field(a, "arg")?;
        let fun = parse_u32_field(a, "fn")?;
        store.define_expr(id, RawExpr::App { fun, arg });
        (
          REC_EXPR,
          id,
          Some(format!("{{\"app\":{{\"arg\":{arg},\"fn\":{fun}}},\"ie\":{id}}}")),
        )
      } else if let Some(l) = val.get("lam") {
        let bi_s = parse_str_field(l, "binderInfo")?;
        let body = parse_u32_field(l, "body")?;
        let name = parse_u32_field(l, "name")?;
        let ty = parse_u32_field(l, "type")?;
        let canon = format!(
          "{{\"ie\":{id},\"lam\":{{\"binderInfo\":{},\"body\":{body},\"name\":{name},\"type\":{ty}}}}}",
          crate::json::format_str(bi_s)
        );
        store.define_expr(
          id,
          RawExpr::Lam {
            info: binder_code(bi_s),
            name,
            ty,
            body,
          },
        );
        (REC_EXPR, id, Some(canon))
      } else if let Some(p) = val.get("forallE") {
        let bi_s = parse_str_field(p, "binderInfo")?;
        let body = parse_u32_field(p, "body")?;
        let name = parse_u32_field(p, "name")?;
        let ty = parse_u32_field(p, "type")?;
        let canon = format!(
          "{{\"forallE\":{{\"binderInfo\":{},\"body\":{body},\"name\":{name},\"type\":{ty}}},\"ie\":{id}}}",
          crate::json::format_str(bi_s)
        );
        store.define_expr(
          id,
          RawExpr::Forall {
            info: binder_code(bi_s),
            name,
            ty,
            body,
          },
        );
        (REC_EXPR, id, Some(canon))
      } else if let Some(le) = val.get("letE") {
        let body = parse_u32_field(le, "body")?;
        let name = parse_u32_field(le, "name")?;
        let nondep = parse_bool_field(le, "nondep")?;
        let ty = parse_u32_field(le, "type")?;
        let value = parse_u32_field(le, "value")?;
        let canon = format!(
          "{{\"ie\":{id},\"letE\":{{\"body\":{body},\"name\":{name},\"nondep\":{nondep},\"type\":{ty},\"value\":{value}}}}}"
        );
        store.define_expr(
          id,
          RawExpr::Let {
            nondep,
            name,
            ty,
            value,
            body,
          },
        );
        (REC_EXPR, id, Some(canon))
      } else if let Some(pr) = val.get("proj") {
        let idx = parse_u32_field(pr, "idx")?;
        let expr = parse_u32_field(pr, "struct")?;
        let sname = parse_u32_field(pr, "typeName")?;
        let canon = format!(
          "{{\"ie\":{id},\"proj\":{{\"idx\":{idx},\"struct\":{expr},\"typeName\":{sname}}}}}"
        );
        store.define_expr(
          id,
          RawExpr::Proj {
            struct_name: sname,
            idx,
            expr,
          },
        );
        (REC_EXPR, id, Some(canon))
      } else if let Some(nv) = val.get("natVal").and_then(JsonVal::as_str) {
        let mut canon = format!("{{\"ie\":{id},\"natVal\":");
        push_str(&mut canon, nv);
        canon.push('}');
        store.define_expr(id, RawExpr::Nat(nv.to_string()));
        (REC_EXPR, id, Some(canon))
      } else if let Some(sv) = val.get("strVal").and_then(JsonVal::as_str) {
        let mut canon = format!("{{\"ie\":{id},\"strVal\":");
        push_str(&mut canon, sv);
        canon.push('}');
        store.define_expr(id, RawExpr::Str(sv.to_string()));
        (REC_EXPR, id, Some(canon))
      } else {
        store.define_expr(id, RawExpr::Other);
        (REC_EXPR, id, None)
      }
    } else if let Some(unit) = parse_unit(&val)? {
      let uid = u32::try_from(units.len()).map_err(|_| "unit overflow")?;
      let canon = canonical_unit_line(&unit);
      append_decl_cards(&unit, line_idx, &mut store, &mut axiom_names, &mut uses_by_name, &mut axioms_cache, &mut decl_cards);
      units.push(unit);
      (REC_DECL, uid, Some(canon))
    } else {
      (REC_OTHER, 0, None)
    };

    shard.recs.push((flags << 8) | rec_kind);
    shard.recs.push(rec_id);
    if canonical.as_deref() != Some(line_str) {
      shard.raw_overrides.push((local_idx, line_str.to_string()));
    }

    total_bytes += u64::from(line_byte_len);
    total_lines += 1;
  }

  let out_ndjson_dir = out_dir.join("data/ndjson");
  let num_exprs = store.exprs.len();
  let mut expr_shards: Vec<ExprShard> = Vec::new();
  if num_exprs == 0 {
    expr_shards.push(ExprShard {
      exprs_u32: Vec::new(),
      extra_u32: Vec::new(),
      lits: Vec::new(),
    });
  } else {
    for chunk in store.exprs.chunks(EXPR_CHUNK_SIZE) {
      let mut exprs_u32 = Vec::with_capacity(chunk.len() * 4);
      let mut extra_u32 = Vec::new();
      let mut lits = Vec::new();
      for opt in chunk {
        match opt {
          Some(RawExpr::BVar(i)) => {
            exprs_u32.extend_from_slice(&[OP_BVAR << 24, *i, 0, 0]);
          }
          Some(RawExpr::Sort(l)) => {
            exprs_u32.extend_from_slice(&[OP_SORT << 24, *l, 0, 0]);
          }
          Some(RawExpr::Const { name, us }) => {
            let off = extra_u32.len() as u32;
            let len = us.len() as u32;
            extra_u32.extend_from_slice(us);
            exprs_u32.extend_from_slice(&[(OP_CONST << 24) | len.min(0x00FF_FFFF), *name, off, len]);
          }
          Some(RawExpr::App { fun, arg }) => {
            exprs_u32.extend_from_slice(&[OP_APP << 24, *fun, *arg, 0]);
          }
          Some(RawExpr::Lam { info, name, ty, body }) => {
            exprs_u32.extend_from_slice(&[(OP_LAM << 24) | (*info & 0xF), *name, *ty, *body]);
          }
          Some(RawExpr::Forall { info, name, ty, body }) => {
            exprs_u32.extend_from_slice(&[(OP_FORALL << 24) | (*info & 0xF), *name, *ty, *body]);
          }
          Some(RawExpr::Let {
            nondep,
            name,
            ty,
            value,
            body,
          }) => {
            let off = extra_u32.len() as u32;
            extra_u32.push(*value);
            extra_u32.push(*body);
            let flags = if *nondep { 1 } else { 0 };
            exprs_u32.extend_from_slice(&[(OP_LET << 24) | flags, *name, *ty, off]);
          }
          Some(RawExpr::Proj { struct_name, idx, expr }) => {
            exprs_u32.extend_from_slice(&[OP_PROJ << 24, *struct_name, *idx, *expr]);
          }
          Some(RawExpr::Nat(s)) => {
            let li = lits.len() as u32;
            lits.push(s.clone());
            exprs_u32.extend_from_slice(&[OP_NAT << 24, li, 0, 0]);
          }
          Some(RawExpr::Str(s)) => {
            let li = lits.len() as u32;
            lits.push(s.clone());
            exprs_u32.extend_from_slice(&[OP_STR << 24, li, 0, 0]);
          }
          Some(RawExpr::Other) | None => {
            exprs_u32.extend_from_slice(&[OP_OTHER << 24, 0, 0, 0]);
          }
        }
      }
      expr_shards.push(ExprShard {
        exprs_u32,
        extra_u32,
        lits,
      });
    }
  }

  let inline_exprs = expr_shards.len() == 1;
  let inline_lines = line_shards.len() <= 1;

  if !inline_exprs {
    for (k, es) in expr_shards.iter().enumerate() {
      let mut sjson = String::new();
      write_expr_shard_json(&mut sjson, es);
      let p = out_ndjson_dir.join(format!("{export_name}.e{k}.js"));
      write_ltv_js(&p, &format!("ndjson:{export_name}:e{k}"), &sjson)?;
    }
  }
  if !inline_lines {
    for (k, ls) in line_shards.iter().enumerate() {
      let mut sjson = String::new();
      write_line_shard_json(&mut sjson, ls);
      let p = out_ndjson_dir.join(format!("{export_name}.l{k}.js"));
      write_ltv_js(&p, &format!("ndjson:{export_name}:l{k}"), &sjson)?;
    }
  }

  let mut json = String::with_capacity(8192);
  json.push_str("{\"fmt\":1,\"name\":");
  push_str(&mut json, export_name);
  json.push_str(",\"source\":");
  push_str(&mut json, &input_path.display().to_string());
  let _ = write!(
    json,
    ",\"totalBytes\":{total_bytes},\"totalLines\":{total_lines},\"numNames\":{},\"numLevels\":{},\"numExprs\":{num_exprs},\"numDecls\":{},\"exprChunkSize\":{EXPR_CHUNK_SIZE},\"lineChunkSize\":{LINE_CHUNK_SIZE},\"exprShardCount\":{},\"lineShardCount\":{}",
    store.name_parents.len(),
    store.levels.len(),
    decl_cards.len(),
    expr_shards.len(),
    line_shards.len()
  );
  json.push_str(",\"meta\":{\"exporter\":");
  push_str(&mut json, &meta_exporter);
  json.push_str(",\"exporterVersion\":");
  push_str(&mut json, &meta_exporter_ver);
  json.push_str(",\"formatVersion\":");
  push_str(&mut json, &meta_format_ver);
  json.push_str(",\"leanVersion\":");
  push_str(&mut json, &meta_lean_ver);
  json.push_str(",\"gitHash\":");
  push_str(&mut json, &meta_git_hash);
  json.push('}');

  json.push_str(",\"nameParentsB64\":");
  push_str(&mut json, &encode_u32_le(&store.name_parents));
  json.push_str(",\"namePayloads\":[");
  for (i, p) in store.name_payloads.iter().enumerate() {
    if i > 0 {
      json.push(',');
    }
    push_str(&mut json, p);
  }
  json.push(']');

  let mut level_words = Vec::with_capacity(store.levels.len() * 2);
  for l in &store.levels {
    level_words.push(((l.kind & 0xF) << 28) | (l.a & 0x0FFF_FFFF));
    level_words.push(l.b);
  }
  json.push_str(",\"levelsB64\":");
  push_str(&mut json, &encode_u32_le(&level_words));

  if inline_exprs {
    json.push_str(",\"exprInline\":");
    write_expr_shard_json(&mut json, &expr_shards[0]);
  }
  if inline_lines {
    json.push_str(",\"lineInline\":");
    if let Some(ls) = line_shards.first() {
      write_line_shard_json(&mut json, ls);
    } else {
      json.push_str("{\"startByte\":0,\"lensB64\":\"\",\"recsB64\":\"\",\"rawOverrides\":[]}");
    }
  }

  json.push_str(",\"units\":[");
  for (i, u) in units.iter().enumerate() {
    if i > 0 {
      json.push(',');
    }
    write_unit_json(&mut json, u);
  }
  json.push(']');

  json.push_str(",\"decls\":[");
  for (i, c) in decl_cards.iter().enumerate() {
    if i > 0 {
      json.push(',');
    }
    let _ = write!(
      json,
      "[{},{},{},{},{},",
      c.name, c.kind_idx, c.flags, c.line_idx, c.ty_expr
    );
    match c.val_expr {
      Some(v) => {
        let _ = write!(json, "{v},");
      }
      None => json.push_str("-1,"),
    }
    fmt_u32_list(&mut json, &c.level_params);
    json.push(',');
    fmt_u32_list(&mut json, &c.uses);
    json.push(',');
    match &c.axioms {
      Some(axs) => fmt_u32_list(&mut json, axs),
      None => json.push_str("null"),
    }
    json.push_str(",[");
    for (ii, (k, v)) in c.info.iter().enumerate() {
      if ii > 0 {
        json.push(',');
      }
      json.push('[');
      push_str(&mut json, k);
      json.push(',');
      push_str(&mut json, v);
      json.push(']');
    }
    json.push_str("],");
    match &c.rules {
      Some(rs) => {
        json.push('[');
        for (ri, r) in rs.iter().enumerate() {
          if ri > 0 {
            json.push(',');
          }
          let _ = write!(json, "[{},{},{}]", r.ctor, r.nfields, r.rhs);
        }
        json.push(']');
      }
      None => json.push_str("null"),
    }
    json.push(',');
    push_str(&mut json, &c.preview);
    json.push(']');
  }
  json.push_str("]}");

  let main_path = out_ndjson_dir.join(format!("{export_name}.js"));
  write_ltv_js(&main_path, &format!("ndjson:{export_name}"), &json)?;

  Ok(NdjsonSummary {
    name: export_name.to_string(),
    source: input_path.display().to_string(),
    total_bytes,
    total_lines,
    num_decls: decl_cards.len(),
    num_exprs,
    lean_version: meta_lean_ver,
    format_version: meta_format_ver,
  })
}

fn write_expr_shard_json(out: &mut String, es: &ExprShard) {
  out.push_str("{\"exprsB64\":");
  push_str(out, &encode_u32_le(&es.exprs_u32));
  out.push_str(",\"extraU32B64\":");
  push_str(out, &encode_u32_le(&es.extra_u32));
  out.push_str(",\"lits\":[");
  for (i, s) in es.lits.iter().enumerate() {
    if i > 0 {
      out.push(',');
    }
    push_str(out, s);
  }
  out.push_str("]}");
}

fn write_line_shard_json(out: &mut String, ls: &LineShard) {
  let _ = write!(out, "{{\"startByte\":{},\"lensB64\":", ls.start_byte);
  push_str(out, &encode_u32_le(&ls.lens));
  out.push_str(",\"recsB64\":");
  push_str(out, &encode_u32_le(&ls.recs));
  out.push_str(",\"rawOverrides\":[");
  for (i, (idx, raw)) in ls.raw_overrides.iter().enumerate() {
    if i > 0 {
      out.push(',');
    }
    let _ = write!(out, "[{idx},");
    push_str(out, raw);
    out.push(']');
  }
  out.push_str("]}");
}

fn write_unit_json(out: &mut String, u: &UnitData) {
  // Compact representation that mirrors canonical_unit_line in JS
  match u {
    UnitData::Axiom {
      name,
      level_params,
      ty,
      is_unsafe,
    } => {
      let _ = write!(out, "[\"axiom\",{name},");
      fmt_u32_list(out, level_params);
      let _ = write!(out, ",{ty},{is_unsafe}]");
    }
    UnitData::Def {
      name,
      level_params,
      ty,
      value,
      hints,
      hints_reg,
      safety,
      all,
    } => {
      let _ = write!(out, "[\"def\",{name},");
      fmt_u32_list(out, level_params);
      let _ = write!(out, ",{ty},{value},");
      match hints_reg {
        Some(n) => {
          let _ = write!(out, "{n},");
        }
        None => {
          push_str(out, hints);
          out.push(',');
        }
      }
      push_str(out, safety);
      out.push(',');
      fmt_u32_list(out, all);
      out.push(']');
    }
    UnitData::Thm {
      name,
      level_params,
      ty,
      value,
      all,
    } => {
      let _ = write!(out, "[\"thm\",{name},");
      fmt_u32_list(out, level_params);
      let _ = write!(out, ",{ty},{value},");
      fmt_u32_list(out, all);
      out.push(']');
    }
    UnitData::Opaque {
      name,
      level_params,
      ty,
      value,
      is_unsafe,
      all,
    } => {
      let _ = write!(out, "[\"opaque\",{name},");
      fmt_u32_list(out, level_params);
      let _ = write!(out, ",{ty},{value},{is_unsafe},");
      fmt_u32_list(out, all);
      out.push(']');
    }
    UnitData::Quot {
      name,
      level_params,
      ty,
      kind,
    } => {
      let _ = write!(out, "[\"quot\",{name},");
      fmt_u32_list(out, level_params);
      let _ = write!(out, ",{ty},");
      push_str(out, kind);
      out.push(']');
    }
    UnitData::Inductive { ctors, recs, types } => {
      out.push_str("[\"inductive\",[");
      for (i, c) in ctors.iter().enumerate() {
        if i > 0 {
          out.push(',');
        }
        let _ = write!(out, "[{},", c.name);
        fmt_u32_list(out, &c.level_params);
        let _ = write!(
          out,
          ",{},{},{},{},{},{}]",
          c.ty, c.induct, c.cidx, c.num_params, c.num_fields, c.is_unsafe
        );
      }
      out.push_str("],[");
      for (i, r) in recs.iter().enumerate() {
        if i > 0 {
          out.push(',');
        }
        let _ = write!(out, "[{},", r.name);
        fmt_u32_list(out, &r.level_params);
        let _ = write!(out, ",{},", r.ty);
        fmt_u32_list(out, &r.all);
        let _ = write!(
          out,
          ",{},{},{},{},[",
          r.num_params, r.num_indices, r.num_motives, r.num_minors
        );
        for (ri, rule) in r.rules.iter().enumerate() {
          if ri > 0 {
            out.push(',');
          }
          let _ = write!(out, "[{},{},{}]", rule.ctor, rule.nfields, rule.rhs);
        }
        let _ = write!(out, "],{},{}]", r.k, r.is_unsafe);
      }
      out.push_str("],[");
      for (i, t) in types.iter().enumerate() {
        if i > 0 {
          out.push(',');
        }
        let _ = write!(out, "[{},", t.name);
        fmt_u32_list(out, &t.level_params);
        let _ = write!(out, ",{},", t.ty);
        fmt_u32_list(out, &t.all);
        out.push(',');
        fmt_u32_list(out, &t.ctors);
        let _ = write!(
          out,
          ",{},{},{},{},{},{}]",
          t.num_params, t.num_indices, t.num_nested, t.is_rec, t.is_unsafe, t.is_reflexive
        );
      }
      out.push_str("]]");
    }
  }
}

fn parse_unit(val: &JsonVal) -> Result<Option<UnitData>, String> {
  if let Some(a) = val.get("axiom") {
    return Ok(Some(UnitData::Axiom {
      name: parse_u32_field(a, "name")?,
      level_params: parse_u32_arr(a, "levelParams")?,
      ty: parse_u32_field(a, "type")?,
      is_unsafe: parse_bool_field(a, "isUnsafe")?,
    }));
  }
  if let Some(d) = val.get("def") {
    let h_val = d.get("hints").ok_or("missing def.hints")?;
    let (hints, hints_reg) = if let Some(s) = h_val.as_str() {
      (s.to_string(), None)
    } else if let Some(n) = h_val.get("regular").and_then(JsonVal::as_u64) {
      ("regular".to_string(), Some(u32::try_from(n).map_err(|_| "hints overflow")?))
    } else {
      return Err("invalid def.hints".to_string());
    };
    return Ok(Some(UnitData::Def {
      name: parse_u32_field(d, "name")?,
      level_params: parse_u32_arr(d, "levelParams")?,
      ty: parse_u32_field(d, "type")?,
      value: parse_u32_field(d, "value")?,
      hints,
      hints_reg,
      safety: parse_str_field(d, "safety")?.to_string(),
      all: parse_u32_arr(d, "all")?,
    }));
  }
  if let Some(t) = val.get("thm") {
    return Ok(Some(UnitData::Thm {
      name: parse_u32_field(t, "name")?,
      level_params: parse_u32_arr(t, "levelParams")?,
      ty: parse_u32_field(t, "type")?,
      value: parse_u32_field(t, "value")?,
      all: parse_u32_arr(t, "all")?,
    }));
  }
  if let Some(o) = val.get("opaque") {
    return Ok(Some(UnitData::Opaque {
      name: parse_u32_field(o, "name")?,
      level_params: parse_u32_arr(o, "levelParams")?,
      ty: parse_u32_field(o, "type")?,
      value: parse_u32_field(o, "value")?,
      is_unsafe: parse_bool_field(o, "isUnsafe")?,
      all: parse_u32_arr(o, "all")?,
    }));
  }
  if let Some(q) = val.get("quot") {
    return Ok(Some(UnitData::Quot {
      name: parse_u32_field(q, "name")?,
      level_params: parse_u32_arr(q, "levelParams")?,
      ty: parse_u32_field(q, "type")?,
      kind: parse_str_field(q, "kind")?.to_string(),
    }));
  }
  if let Some(ind) = val.get("inductive") {
    let ctors_arr = ind.get("ctors").and_then(JsonVal::as_arr).ok_or("missing inductive.ctors")?;
    let recs_arr = ind.get("recs").and_then(JsonVal::as_arr).ok_or("missing inductive.recs")?;
    let types_arr = ind.get("types").and_then(JsonVal::as_arr).ok_or("missing inductive.types")?;

    let mut ctors = Vec::with_capacity(ctors_arr.len());
    for c in ctors_arr {
      ctors.push(IndCtorData {
        name: parse_u32_field(c, "name")?,
        level_params: parse_u32_arr(c, "levelParams")?,
        ty: parse_u32_field(c, "type")?,
        induct: parse_u32_field(c, "induct")?,
        cidx: parse_u32_field(c, "cidx")?,
        num_params: parse_u32_field(c, "numParams")?,
        num_fields: parse_u32_field(c, "numFields")?,
        is_unsafe: parse_bool_field(c, "isUnsafe")?,
      });
    }
    let mut recs = Vec::with_capacity(recs_arr.len());
    for r in recs_arr {
      let rules_arr = r.get("rules").and_then(JsonVal::as_arr).ok_or("missing rec.rules")?;
      let mut rules = Vec::with_capacity(rules_arr.len());
      for rl in rules_arr {
        rules.push(RecRuleData {
          ctor: parse_u32_field(rl, "ctor")?,
          nfields: parse_u32_field(rl, "nfields")?,
          rhs: parse_u32_field(rl, "rhs")?,
        });
      }
      recs.push(IndRecData {
        name: parse_u32_field(r, "name")?,
        level_params: parse_u32_arr(r, "levelParams")?,
        ty: parse_u32_field(r, "type")?,
        all: parse_u32_arr(r, "all")?,
        num_params: parse_u32_field(r, "numParams")?,
        num_indices: parse_u32_field(r, "numIndices")?,
        num_motives: parse_u32_field(r, "numMotives")?,
        num_minors: parse_u32_field(r, "numMinors")?,
        rules,
        k: parse_bool_field(r, "k")?,
        is_unsafe: parse_bool_field(r, "isUnsafe")?,
      });
    }
    let mut types = Vec::with_capacity(types_arr.len());
    for t in types_arr {
      types.push(IndTypeData {
        name: parse_u32_field(t, "name")?,
        level_params: parse_u32_arr(t, "levelParams")?,
        ty: parse_u32_field(t, "type")?,
        num_params: parse_u32_field(t, "numParams")?,
        num_indices: parse_u32_field(t, "numIndices")?,
        all: parse_u32_arr(t, "all")?,
        ctors: parse_u32_arr(t, "ctors")?,
        num_nested: parse_u32_field(t, "numNested")?,
        is_rec: parse_bool_field(t, "isRec")?,
        is_unsafe: parse_bool_field(t, "isUnsafe")?,
        is_reflexive: parse_bool_field(t, "isReflexive")?,
      });
    }
    return Ok(Some(UnitData::Inductive { ctors, recs, types }));
  }
  Ok(None)
}

fn collect_axioms(
  name: u32,
  axiom_names: &HashSet<u32>,
  uses_by_name: &HashMap<u32, Vec<u32>>,
  cache: &mut HashMap<u32, Vec<u32>>,
) -> Vec<u32> {
  if let Some(known) = cache.get(&name) {
    return known.clone();
  }
  let mut visited = HashSet::new();
  let mut found = HashSet::new();
  let mut stack = vec![name];
  while let Some(cur) = stack.pop() {
    if !visited.insert(cur) {
      continue;
    }
    if axiom_names.contains(&cur) {
      found.insert(cur);
    }
    if let Some(us) = uses_by_name.get(&cur) {
      for &u in us {
        if let Some(cached) = cache.get(&u) {
          found.extend(cached.iter().copied());
        } else if !visited.contains(&u) {
          stack.push(u);
        }
      }
    }
  }
  let mut out: Vec<u32> = found.into_iter().collect();
  out.sort_unstable();
  cache.insert(name, out.clone());
  out
}

fn make_uses(store: &mut NdjsonStore, self_name: u32, exprs: &[u32]) -> Vec<u32> {
  let mut set = HashSet::new();
  for &e in exprs {
    for u in store.expr_uses(e) {
      if u != self_name {
        set.insert(u);
      }
    }
  }
  let mut out: Vec<u32> = set.into_iter().collect();
  out.sort_unstable();
  out
}

fn flags_for(store: &NdjsonStore, name_id: u32, is_unsafe: bool) -> u8 {
  let is_gen = is_generated_name(store.name_str(name_id));
  (if is_gen { 2 } else { 0 }) | (if is_unsafe { 4 } else { 0 })
}

fn append_decl_cards(
  unit: &UnitData,
  line_idx: usize,
  store: &mut NdjsonStore,
  axiom_names: &mut HashSet<u32>,
  uses_by_name: &mut HashMap<u32, Vec<u32>>,
  axioms_cache: &mut HashMap<u32, Vec<u32>>,
  out: &mut Vec<DeclCard>,
) {
  let _ = binder_str;
  match unit {
    UnitData::Axiom {
      name,
      level_params,
      ty,
      is_unsafe,
    } => {
      axiom_names.insert(*name);
      let uses = make_uses(store, *name, &[*ty]);
      uses_by_name.insert(*name, uses.clone());
      let info = vec![("unsafe".to_string(), is_unsafe.to_string())];
      out.push(DeclCard {
        name: *name,
        kind_idx: 5,
        flags: flags_for(store, *name, *is_unsafe),
        line_idx,
        ty_expr: *ty,
        val_expr: None,
        level_params: level_params.clone(),
        uses,
        axioms: None,
        info,
        rules: None,
        preview: store.preview_expr(*ty),
      });
    }
    UnitData::Def {
      name,
      level_params,
      ty,
      value,
      hints,
      hints_reg,
      safety,
      all,
    } => {
      let uses = make_uses(store, *name, &[*ty, *value]);
      uses_by_name.insert(*name, uses.clone());
      let axs = collect_axioms(*name, axiom_names, uses_by_name, axioms_cache);
      let h_str = match hints_reg {
        Some(n) => format!("regular {n}"),
        None => hints.clone(),
      };
      let mut info = vec![("reducibility".to_string(), h_str), ("safety".to_string(), safety.clone())];
      if all.len() > 1 {
        let joined: Vec<&str> = all.iter().map(|&id| store.name_str(id)).collect();
        info.push(("mutual with".to_string(), joined.join(", ")));
      }
      out.push(DeclCard {
        name: *name,
        kind_idx: 3,
        flags: flags_for(store, *name, safety == "unsafe"),
        line_idx,
        ty_expr: *ty,
        val_expr: Some(*value),
        level_params: level_params.clone(),
        uses,
        axioms: Some(axs),
        info,
        rules: None,
        preview: store.preview_expr(*ty),
      });
    }
    UnitData::Thm {
      name,
      level_params,
      ty,
      value,
      all,
    } => {
      let uses = make_uses(store, *name, &[*ty, *value]);
      uses_by_name.insert(*name, uses.clone());
      let axs = collect_axioms(*name, axiom_names, uses_by_name, axioms_cache);
      let mut info = Vec::new();
      if all.len() > 1 {
        let joined: Vec<&str> = all.iter().map(|&id| store.name_str(id)).collect();
        info.push(("mutual with".to_string(), joined.join(", ")));
      }
      out.push(DeclCard {
        name: *name,
        kind_idx: 4,
        flags: flags_for(store, *name, false),
        line_idx,
        ty_expr: *ty,
        val_expr: Some(*value),
        level_params: level_params.clone(),
        uses,
        axioms: Some(axs),
        info,
        rules: None,
        preview: store.preview_expr(*ty),
      });
    }
    UnitData::Opaque {
      name,
      level_params,
      ty,
      value,
      is_unsafe,
      all,
    } => {
      let uses = make_uses(store, *name, &[*ty, *value]);
      uses_by_name.insert(*name, uses.clone());
      let axs = collect_axioms(*name, axiom_names, uses_by_name, axioms_cache);
      let mut info = vec![("unsafe".to_string(), is_unsafe.to_string())];
      if all.len() > 1 {
        let joined: Vec<&str> = all.iter().map(|&id| store.name_str(id)).collect();
        info.push(("mutual with".to_string(), joined.join(", ")));
      }
      out.push(DeclCard {
        name: *name,
        kind_idx: 6,
        flags: flags_for(store, *name, *is_unsafe),
        line_idx,
        ty_expr: *ty,
        val_expr: Some(*value),
        level_params: level_params.clone(),
        uses,
        axioms: Some(axs),
        info,
        rules: None,
        preview: store.preview_expr(*ty),
      });
    }
    UnitData::Quot {
      name,
      level_params,
      ty,
      kind,
    } => {
      let uses = make_uses(store, *name, &[*ty]);
      uses_by_name.insert(*name, uses.clone());
      out.push(DeclCard {
        name: *name,
        kind_idx: 7,
        flags: flags_for(store, *name, false),
        line_idx,
        ty_expr: *ty,
        val_expr: None,
        level_params: level_params.clone(),
        uses,
        axioms: None,
        info: vec![("quot kind".to_string(), kind.clone())],
        rules: None,
        preview: store.preview_expr(*ty),
      });
    }
    UnitData::Inductive { ctors, recs, types } => {
      for t in types {
        let uses = make_uses(store, t.name, &[t.ty]);
        uses_by_name.insert(t.name, uses.clone());
        let cnames: Vec<&str> = t.ctors.iter().map(|&id| store.name_str(id)).collect();
        let mut info = vec![
          ("parameters".to_string(), t.num_params.to_string()),
          ("indices".to_string(), t.num_indices.to_string()),
          ("constructors".to_string(), cnames.join(", ")),
          ("recursive".to_string(), t.is_rec.to_string()),
          ("reflexive".to_string(), t.is_reflexive.to_string()),
          ("nested".to_string(), t.num_nested.to_string()),
        ];
        if t.all.len() > 1 {
          let all_names: Vec<&str> = t.all.iter().map(|&id| store.name_str(id)).collect();
          info.push(("mutual with".to_string(), all_names.join(", ")));
        }
        out.push(DeclCard {
          name: t.name,
          kind_idx: 0,
          flags: flags_for(store, t.name, t.is_unsafe),
          line_idx,
          ty_expr: t.ty,
          val_expr: None,
          level_params: t.level_params.clone(),
          uses,
          axioms: None,
          info,
          rules: None,
          preview: store.preview_expr(t.ty),
        });
      }
      for c in ctors {
        let uses = make_uses(store, c.name, &[c.ty]);
        uses_by_name.insert(c.name, uses.clone());
        let info = vec![
          ("inductive".to_string(), store.name_str(c.induct).to_string()),
          ("constructor index".to_string(), c.cidx.to_string()),
          ("parameters".to_string(), c.num_params.to_string()),
          ("fields".to_string(), c.num_fields.to_string()),
        ];
        out.push(DeclCard {
          name: c.name,
          kind_idx: 1,
          flags: flags_for(store, c.name, c.is_unsafe),
          line_idx,
          ty_expr: c.ty,
          val_expr: None,
          level_params: c.level_params.clone(),
          uses,
          axioms: None,
          info,
          rules: None,
          preview: store.preview_expr(c.ty),
        });
      }
      for r in recs {
        let mut exprs = vec![r.ty];
        exprs.extend(r.rules.iter().map(|rl| rl.rhs));
        let uses = make_uses(store, r.name, &exprs);
        uses_by_name.insert(r.name, uses.clone());
        let info = vec![
          ("parameters".to_string(), r.num_params.to_string()),
          ("indices".to_string(), r.num_indices.to_string()),
          ("motives".to_string(), r.num_motives.to_string()),
          ("minors".to_string(), r.num_minors.to_string()),
          ("k-like reduction".to_string(), r.k.to_string()),
        ];
        out.push(DeclCard {
          name: r.name,
          kind_idx: 2,
          flags: flags_for(store, r.name, r.is_unsafe),
          line_idx,
          ty_expr: r.ty,
          val_expr: None,
          level_params: r.level_params.clone(),
          uses,
          axioms: None,
          info,
          rules: Some(r.rules.clone()),
          preview: store.preview_expr(r.ty),
        });
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::time::{SystemTime, UNIX_EPOCH};

  #[test]
  fn round_trip_canonical_and_override() {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("lean_tools_ndjson_test_{stamp}"));
    fs_setup_and_check(&dir);
    let _ = std::fs::remove_dir_all(&dir);
  }

  fn fs_setup_and_check(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    let nd = dir.join("sample.ndjson");
    let lines = [
      r#"{"meta":{"exporter":{"name":"lean4export","version":"3.1.0"},"format":{"version":"3.1.0"},"lean":{"githash":"","version":"4.35.0"}}}"#,
      r#"{"in":1,"str":{"pre":0,"str":"P"}}"#,
      r#"{"il":1,"succ":0}"#,
      r#"{"ie":0,"sort":0}"#,
      r#"{"axiom":{"isUnsafe":false,"levelParams":[],"name":1,"type":0}}"#,
      r#"{"in":2,  "str":{"str":"Q","pre":0}}"#, // intentionally non-canonical whitespace & key order
    ];
    let body = lines.join("\n") + "\n";
    std::fs::write(&nd, &body).unwrap();
    let out = dir.join("out");
    let sum = write_ndjson_dump(&out, "sample", &nd).unwrap();
    assert_eq!(sum.total_lines, 6);
    assert_eq!(sum.total_bytes as usize, body.len());
    assert_eq!(sum.num_decls, 1);

    let js = crate::json::read_ltv_js_json(&out.join("data/ndjson/sample.js")).unwrap();
    let li = js.get("lineInline").unwrap();
    let overrides = li.get("rawOverrides").unwrap().as_arr().unwrap();
    // Line 0 (meta) and Line 5 (non-canonical whitespace/order) should be overridden; lines 1..4 canonical!
    assert_eq!(overrides.len(), 2);
    assert_eq!(overrides[0].as_arr().unwrap()[0].as_u64(), Some(0));
    assert_eq!(overrides[1].as_arr().unwrap()[0].as_u64(), Some(5));
  }
}
