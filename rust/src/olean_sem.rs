//! Semantic object annotator and compact dump writer for the byte-by-byte `.olean` viewer.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::Path;

use crate::base64::{encode_bytes, encode_u32_le};
use crate::json::{push_str, write_ltv_js};
use crate::region::{MultiRegion, ObjBody, ObjRef, PtrTarget};

pub const SEM_KINDS: &[&str] = &[
  "Unknown",              // 0
  "ModuleData",           // 1
  "Import",               // 2
  "Name.str",             // 3
  "Name.num",             // 4
  "Array",                // 5
  "String",               // 6
  "ByteArray",            // 7
  "MPZ",                  // 8
  "Thunk",                // 9
  "Task",                 // 10
  "List.cons",            // 11
  "Option.some",          // 12
  "Pair",                 // 13
  "ConstantInfo.axiom",   // 14
  "ConstantInfo.defn",    // 15
  "ConstantInfo.thm",     // 16
  "ConstantInfo.opaque",  // 17
  "ConstantInfo.quot",    // 18
  "ConstantInfo.induct",  // 19
  "ConstantInfo.ctor",    // 20
  "ConstantInfo.rec",     // 21
  "ConstantVal",          // 22
  "AxiomVal",             // 23
  "DefinitionVal",        // 24
  "TheoremVal",           // 25
  "OpaqueVal",            // 26
  "QuotVal",              // 27
  "InductiveVal",         // 28
  "ConstructorVal",       // 29
  "RecursorVal",          // 30
  "RecursorRule",         // 31
  "Hints.regular",        // 32
  "Level.succ",           // 33
  "Level.max",            // 34
  "Level.imax",           // 35
  "Level.param",          // 36
  "Level.mvar",           // 37
  "Expr.bvar",            // 38
  "Expr.fvar",            // 39
  "Expr.mvar",            // 40
  "Expr.sort",            // 41
  "Expr.const",           // 42
  "Expr.app",             // 43
  "Expr.lam",             // 44
  "Expr.forallE",         // 45
  "Expr.letE",            // 46
  "Expr.lit",             // 47
  "Expr.mdata",           // 48
  "Expr.proj",            // 49
  "Literal.nat",          // 50
  "Literal.str",          // 51
  "ExtEntries",           // 52
  "ExtEntry",             // 53
  "IR.fdecl",             // 54
  "IR.extern",            // 55
  "IR.Param",             // 56
  "IR.FnBody",            // 57
  "IR.Expr",              // 58
  "IR.CtorInfo",          // 59
  "IR.Alt",               // 60
  "IR.IRType",            // 61
  "IR.ExternEntry",       // 62
  "InitPair",             // 63
];

pub const SK_UNKNOWN: u16 = 0;
pub const SK_MODULE_DATA: u16 = 1;
pub const SK_IMPORT: u16 = 2;
pub const SK_NAME_STR: u16 = 3;
pub const SK_NAME_NUM: u16 = 4;
pub const SK_ARRAY: u16 = 5;
pub const SK_STRING: u16 = 6;
pub const SK_BYTE_ARRAY: u16 = 7;
pub const SK_MPZ: u16 = 8;
pub const SK_THUNK: u16 = 9;
pub const SK_TASK: u16 = 10;
pub const SK_LIST_CONS: u16 = 11;
pub const SK_OPTION_SOME: u16 = 12;
pub const SK_CI_BASE: u16 = 14;
pub const SK_CONST_VAL: u16 = 22;
pub const SK_VAL_BASE: u16 = 23;
pub const SK_REC_RULE: u16 = 31;
pub const SK_HINTS_REGULAR: u16 = 32;
pub const SK_LEVEL_SUCC: u16 = 33;
pub const SK_LEVEL_MAX: u16 = 34;
pub const SK_LEVEL_IMAX: u16 = 35;
pub const SK_LEVEL_PARAM: u16 = 36;
pub const SK_LEVEL_MVAR: u16 = 37;
pub const SK_EXPR_BVAR: u16 = 38;
pub const SK_EXPR_FVAR: u16 = 39;
pub const SK_EXPR_MVAR: u16 = 40;
pub const SK_EXPR_SORT: u16 = 41;
pub const SK_EXPR_CONST: u16 = 42;
pub const SK_EXPR_APP: u16 = 43;
pub const SK_EXPR_LAM: u16 = 44;
pub const SK_EXPR_FORALL: u16 = 45;
pub const SK_EXPR_LET: u16 = 46;
pub const SK_EXPR_LIT: u16 = 47;
pub const SK_EXPR_MDATA: u16 = 48;
pub const SK_EXPR_PROJ: u16 = 49;
pub const SK_LIT_NAT: u16 = 50;
pub const SK_LIT_STR: u16 = 51;
pub const SK_EXT_ENTRIES: u16 = 52;
pub const SK_EXT_ENTRY: u16 = 53;
pub const SK_IR_FDECL: u16 = 54;
pub const SK_IR_EXTERN: u16 = 55;
pub const SK_IR_PARAM: u16 = 56;
pub const SK_IR_FNBODY: u16 = 57;
pub const SK_IR_EXPR: u16 = 58;
pub const SK_IR_CTOR: u16 = 59;
pub const SK_IR_ALT: u16 = 60;
pub const SK_IR_TYPE: u16 = 61;
pub const SK_IR_EXT_ENTRY: u16 = 62;
pub const SK_INIT_PAIR: u16 = 63;

#[derive(Clone, Copy)]
pub struct ObjAnnotation {
  pub sem_kind: u16,
  pub label_idx: u32,
}

impl Default for ObjAnnotation {
  fn default() -> Self {
    Self {
      sem_kind: SK_UNKNOWN,
      label_idx: u32::MAX,
    }
  }
}

pub struct StrInterner {
  map: HashMap<String, u32>,
  pub list: Vec<String>,
}

impl StrInterner {
  pub fn new() -> Self {
    Self {
      map: HashMap::new(),
      list: Vec::new(),
    }
  }

  pub fn intern(&mut self, s: &str) -> u32 {
    let clipped = clip_preview(s, 160);
    if let Some(&id) = self.map.get(&clipped) {
      return id;
    }
    let id = self.list.len() as u32;
    self.map.insert(clipped.clone(), id);
    self.list.push(clipped);
    id
  }
}

fn clip_preview(s: &str, max_chars: usize) -> String {
  let mut out = String::new();
  for (i, ch) in s.chars().enumerate() {
    if i >= max_chars {
      out.push_str("...");
      break;
    }
    out.push(ch);
  }
  out
}

pub struct Annotator<'a> {
  pub reg: &'a MultiRegion,
  pub anns: Vec<Vec<ObjAnnotation>>,
  pub strs: StrInterner,
  pub name_cache: HashMap<ObjRef, String>,
}

impl<'a> Annotator<'a> {
  pub fn new(reg: &'a MultiRegion) -> Self {
    let anns = reg
      .parts
      .iter()
      .map(|p| vec![ObjAnnotation::default(); p.objects.len()])
      .collect();
    Self {
      reg,
      anns,
      strs: StrInterner::new(),
      name_cache: HashMap::new(),
    }
  }

  pub fn set(&mut self, r: ObjRef, kind: u16, label: Option<&str>) {
    if let Some(slot) = self.anns.get_mut(r.part).and_then(|v| v.get_mut(r.idx)) {
      if slot.sem_kind == SK_UNKNOWN || kind != SK_UNKNOWN {
        slot.sem_kind = kind;
      }
      if let Some(lbl) = label
        && !lbl.is_empty()
      {
        slot.label_idx = self.strs.intern(lbl);
      }
    }
  }

  pub fn get_kind(&self, r: ObjRef) -> u16 {
    self
      .anns
      .get(r.part)
      .and_then(|v| v.get(r.idx))
      .map_or(SK_UNKNOWN, |a| a.sem_kind)
  }

  pub fn intern_name_chain(&mut self, p: u64) -> Option<String> {
    let PtrTarget::Obj(root_r) = self.reg.resolve(p) else {
      return match self.reg.resolve(p) {
        PtrTarget::Scalar(0) => Some(String::new()),
        _ => None,
      };
    };
    let full = self.reg.decode_name(p, &mut self.name_cache)?;
    let mut cur = p;
    let mut seen = HashSet::new();
    while let PtrTarget::Obj(r) = self.reg.resolve(cur) {
      if !seen.insert(r) {
        break;
      }
      let Some((tag, ptrs, _)) = self.reg.ctor_fields(r) else {
        break;
      };
      if ptrs.len() != 2 || (tag != 1 && tag != 2) {
        break;
      }
      let nm = self.reg.decode_name(cur, &mut self.name_cache).unwrap_or_default();
      let sk = if tag == 1 { SK_NAME_STR } else { SK_NAME_NUM };
      self.set(r, sk, Some(&nm));
      if tag == 1
        && let PtrTarget::Obj(sr) = self.reg.resolve(ptrs[1])
      {
        let s = self.reg.decode_string(ptrs[1]).unwrap_or_default();
        self.set(sr, SK_STRING, Some(&s));
      } else if tag == 2
        && let PtrTarget::Obj(nr) = self.reg.resolve(ptrs[1])
        && let Some(dec) = self.reg.decode_nat_str(ptrs[1])
      {
        self.set(nr, SK_MPZ, Some(&dec));
      }
      cur = ptrs[0];
    }
    let _ = root_r;
    Some(full)
  }

  pub fn mark_list(&mut self, mut p: u64, mut elem_fn: impl FnMut(&mut Self, u64)) {
    let mut seen = HashSet::new();
    while let PtrTarget::Obj(r) = self.reg.resolve(p) {
      if !seen.insert(r) {
        break;
      }
      let Some((tag, ptrs, _)) = self.reg.ctor_fields(r) else {
        break;
      };
      if tag == 1 && ptrs.len() == 2 {
        self.set(r, SK_LIST_CONS, None);
        elem_fn(self, ptrs[0]);
        p = ptrs[1];
      } else {
        break;
      }
    }
  }

  pub fn mark_level(&mut self, root_p: u64) {
    let mut stack = vec![root_p];
    while let Some(p) = stack.pop() {
      let PtrTarget::Obj(r) = self.reg.resolve(p) else {
        continue;
      };
      if self.get_kind(r) != SK_UNKNOWN {
        continue;
      }
      let Some((tag, ptrs, _)) = self.reg.ctor_fields(r) else {
        continue;
      };
      let ptrs = ptrs.to_vec();
      match (tag, ptrs.as_slice()) {
        (1, &[a]) => {
          self.set(r, SK_LEVEL_SUCC, None);
          stack.push(a);
        }
        (2, &[a, b]) => {
          self.set(r, SK_LEVEL_MAX, None);
          stack.push(a);
          stack.push(b);
        }
        (3, &[a, b]) => {
          self.set(r, SK_LEVEL_IMAX, None);
          stack.push(a);
          stack.push(b);
        }
        (4, &[n]) => {
          let nm = self.intern_name_chain(n);
          self.set(r, SK_LEVEL_PARAM, nm.as_deref());
        }
        (5, &[n]) => {
          let nm = self.intern_name_chain(n);
          self.set(r, SK_LEVEL_MVAR, nm.as_deref());
        }
        _ => {}
      }
    }
  }

  pub fn mark_expr(&mut self, root_p: u64) {
    let mut stack = vec![root_p];
    while let Some(p) = stack.pop() {
      let PtrTarget::Obj(r) = self.reg.resolve(p) else {
        continue;
      };
      if self.get_kind(r) != SK_UNKNOWN {
        continue;
      }
      let Some((tag, ptrs, _)) = self.reg.ctor_fields(r) else {
        continue;
      };
      let ptrs = ptrs.to_vec();
      match (tag, ptrs.as_slice()) {
        (0, &[n]) => {
          let lbl = self.reg.decode_nat_str(n).map(|s| format!("#{s}"));
          if let PtrTarget::Obj(nr) = self.reg.resolve(n) {
            self.set(nr, SK_MPZ, lbl.as_deref());
          }
          self.set(r, SK_EXPR_BVAR, lbl.as_deref());
        }
        (1, &[n]) => {
          let nm = self.intern_name_chain(n);
          self.set(r, SK_EXPR_FVAR, nm.as_deref());
        }
        (2, &[n]) => {
          let nm = self.intern_name_chain(n);
          self.set(r, SK_EXPR_MVAR, nm.as_deref());
        }
        (3, &[u]) => {
          self.set(r, SK_EXPR_SORT, None);
          self.mark_level(u);
        }
        (4, &[n, us]) => {
          let nm = self.intern_name_chain(n);
          self.set(r, SK_EXPR_CONST, nm.as_deref());
          self.mark_list(us, |this, lp| this.mark_level(lp));
        }
        (5, &[f, a]) => {
          self.set(r, SK_EXPR_APP, None);
          stack.push(a);
          stack.push(f);
        }
        (6, &[n, ty, body]) => {
          let nm = self.intern_name_chain(n);
          self.set(r, SK_EXPR_LAM, nm.as_deref());
          stack.push(body);
          stack.push(ty);
        }
        (7, &[n, ty, body]) => {
          let nm = self.intern_name_chain(n);
          self.set(r, SK_EXPR_FORALL, nm.as_deref());
          stack.push(body);
          stack.push(ty);
        }
        (8, &[n, ty, val, body]) => {
          let nm = self.intern_name_chain(n);
          self.set(r, SK_EXPR_LET, nm.as_deref());
          stack.push(body);
          stack.push(val);
          stack.push(ty);
        }
        (9, &[lit]) => {
          let mut lbl = None;
          if let PtrTarget::Obj(lr) = self.reg.resolve(lit)
            && let Some((lt, lptrs, _)) = self.reg.ctor_fields(lr)
          {
            let lptrs = lptrs.to_vec();
            match (lt, lptrs.as_slice()) {
              (0, &[n]) => {
                let dec = self.reg.decode_nat_str(n);
                if let PtrTarget::Obj(nr) = self.reg.resolve(n) {
                  self.set(nr, SK_MPZ, dec.as_deref());
                }
                self.set(lr, SK_LIT_NAT, dec.as_deref());
                lbl = dec;
              }
              (1, &[s]) => {
                let st = self.reg.decode_string(s);
                if let PtrTarget::Obj(sr) = self.reg.resolve(s) {
                  self.set(sr, SK_STRING, st.as_deref());
                }
                self.set(lr, SK_LIT_STR, st.as_deref());
                lbl = st;
              }
              _ => {}
            }
          }
          self.set(r, SK_EXPR_LIT, lbl.as_deref());
        }
        (10, &[md, e]) => {
          self.set(r, SK_EXPR_MDATA, None);
          let _ = md;
          stack.push(e);
        }
        (11, &[tn, idx, st]) => {
          let nm = self.intern_name_chain(tn);
          let idx_s = self.reg.decode_nat_str(idx).unwrap_or_default();
          let lbl = nm.map(|n| format!("{n}.{idx_s}"));
          self.set(r, SK_EXPR_PROJ, lbl.as_deref());
          stack.push(st);
        }
        _ => {}
      }
    }
  }

  fn mark_constant_val(&mut self, p: u64) -> Option<String> {
    let PtrTarget::Obj(r) = self.reg.resolve(p) else {
      return None;
    };
    let (_, ptrs, _) = self.reg.ctor_fields(r)?;
    if ptrs.len() < 3 {
      return None;
    }
    let name = self.intern_name_chain(ptrs[0]);
    self.set(r, SK_CONST_VAL, name.as_deref());
    self.mark_list(ptrs[1], |this, np| {
      let _ = this.intern_name_chain(np);
    });
    self.mark_expr(ptrs[2]);
    name
  }

  fn mark_hints(&mut self, p: u64) {
    if let PtrTarget::Obj(r) = self.reg.resolve(p)
      && let Some((tag, _, _)) = self.reg.ctor_fields(r)
      && tag == 2
    {
      self.set(r, SK_HINTS_REGULAR, None);
    }
  }

  pub fn mark_constant_info(&mut self, p: u64) -> Option<(ObjRef, String, &'static str)> {
    let PtrTarget::Obj(ci_r) = self.reg.resolve(p) else {
      return None;
    };
    let (ci_tag, ci_ptrs, _) = self.reg.ctor_fields(ci_r)?;
    if ci_tag > 7 || ci_ptrs.is_empty() {
      return None;
    }
    let kind_str = match ci_tag {
      0 => "axiom",
      1 => "def",
      2 => "theorem",
      3 => "opaque",
      4 => "quot",
      5 => "inductive",
      6 => "constructor",
      7 => "recursor",
      _ => return None,
    };
    let val_p = ci_ptrs[0];
    let PtrTarget::Obj(val_r) = self.reg.resolve(val_p) else {
      return None;
    };
    let (_, val_ptrs, _) = self.reg.ctor_fields(val_r)?;
    let name = self.mark_constant_val(val_ptrs[0]).unwrap_or_default();
    self.set(ci_r, SK_CI_BASE + u16::from(ci_tag), Some(&name));
    self.set(val_r, SK_VAL_BASE + u16::from(ci_tag), Some(&name));

    match ci_tag {
      1 => {
        // DefinitionVal: [toConstantVal, value, hints, all]
        if let Some(&v) = val_ptrs.get(1) {
          self.mark_expr(v);
        }
        if let Some(&h) = val_ptrs.get(2) {
          self.mark_hints(h);
        }
        if let Some(&all) = val_ptrs.get(3) {
          self.mark_list(all, |this, np| {
            let _ = this.intern_name_chain(np);
          });
        }
      }
      2 | 3 => {
        // TheoremVal / OpaqueVal: [toConstantVal, value, all]
        if let Some(&v) = val_ptrs.get(1) {
          self.mark_expr(v);
        }
        if let Some(&all) = val_ptrs.get(2) {
          self.mark_list(all, |this, np| {
            let _ = this.intern_name_chain(np);
          });
        }
      }
      5 => {
        // InductiveVal: [toConstantVal, numParams, numIndices, all, ctors, numNested]
        if let Some(&all) = val_ptrs.get(3) {
          self.mark_list(all, |this, np| {
            let _ = this.intern_name_chain(np);
          });
        }
        if let Some(&ctors) = val_ptrs.get(4) {
          self.mark_list(ctors, |this, np| {
            let _ = this.intern_name_chain(np);
          });
        }
      }
      6 => {
        // ConstructorVal: [toConstantVal, induct, ...]
        if let Some(&ind) = val_ptrs.get(1) {
          let _ = self.intern_name_chain(ind);
        }
      }
      7 => {
        // RecursorVal: [toConstantVal, all, numParams, numIndices, numMotives, numMinors, rules]
        if let Some(&all) = val_ptrs.get(1) {
          self.mark_list(all, |this, np| {
            let _ = this.intern_name_chain(np);
          });
        }
        if let Some(&rules) = val_ptrs.get(6) {
          self.mark_list(rules, |this, rp| {
            if let PtrTarget::Obj(rr) = this.reg.resolve(rp)
              && let Some((_, rptrs, _)) = this.reg.ctor_fields(rr)
            {
              let cn = rptrs.first().and_then(|&x| this.intern_name_chain(x));
              this.set(rr, SK_REC_RULE, cn.as_deref());
              if let Some(&rhs) = rptrs.get(2) {
                this.mark_expr(rhs);
              }
            }
          });
        }
      }
      _ => {}
    }

    Some((ci_r, name, kind_str))
  }

  pub fn fill_defaults(&mut self) {
    for part_idx in 0..self.reg.parts.len() {
      let n_objs = self.reg.parts[part_idx].objects.len();
      for obj_idx in 0..n_objs {
        let r = ObjRef {
          part: part_idx,
          idx: obj_idx,
        };
        if self.anns[part_idx][obj_idx].sem_kind != SK_UNKNOWN {
          continue;
        }
        let obj = &self.reg.parts[part_idx].objects[obj_idx];
        match &obj.body {
          ObjBody::String { utf8, .. } => {
            let s = String::from_utf8_lossy(utf8);
            self.set(r, SK_STRING, Some(&s));
          }
          ObjBody::Array { size, .. } => {
            let lbl = format!("Array[{size}]");
            self.set(r, SK_ARRAY, Some(&lbl));
          }
          ObjBody::ScalarArray { size, elem_size, .. } => {
            let lbl = format!("ScalarArray[{size} x {elem_size}B]");
            self.set(r, SK_BYTE_ARRAY, Some(&lbl));
          }
          ObjBody::Mpz { .. } => {
            let dec = self
              .reg
              .decode_nat_str(self.reg.parts[part_idx].header.base + u64::from(obj.byte_off));
            self.set(r, SK_MPZ, dec.as_deref());
          }
          ObjBody::Thunk => self.set(r, SK_THUNK, None),
          ObjBody::Task => self.set(r, SK_TASK, None),
          ObjBody::Ctor { .. } => {}
        }
      }
    }
  }
}

pub struct OleanExtractSummary {
  pub consts: Vec<(String, &'static str)>,
  pub imports: Vec<String>,
  pub total_bytes: usize,
  pub part_count: usize,
}

pub fn write_olean_dump(
  out_dir: &Path,
  mod_name: &str,
  lib_label: &str,
  part_specs: &[(&str, &Path)],
) -> Result<OleanExtractSummary, String> {
  let reg = MultiRegion::load_files(part_specs)?;
  let mut ann = Annotator::new(&reg);

  let mut const_map: HashMap<String, (ObjRef, &'static str)> = HashMap::new();
  let mut const_order: Vec<String> = Vec::new();
  let mut imports_out: Vec<(String, bool, bool, bool, ObjRef)> = Vec::new();
  let mut seen_imports: HashSet<String> = HashSet::new();
  let mut ext_tables: Vec<(String, usize, ObjRef)> = Vec::new();
  let mut seen_exts: HashSet<String> = HashSet::new();

  for part_idx in 0..reg.parts.len() {
    let Some(root_r) = reg.root_ref(part_idx) else {
      continue;
    };
    ann.set(root_r, SK_MODULE_DATA, Some(mod_name));
    let Some((_, ptrs, _)) = reg.ctor_fields(root_r) else {
      continue;
    };
    if ptrs.len() < 5 {
      continue;
    }

    // imports (ptr[0])
    if let PtrTarget::Obj(arr_r) = reg.resolve(ptrs[0]) {
      ann.set(arr_r, SK_ARRAY, Some("imports"));
    }
    if let Some(elems) = reg.array_elems(ptrs[0]) {
      for ep in elems {
        if let PtrTarget::Obj(ir) = reg.resolve(ep)
          && let Some((_, iptrs, isc)) = reg.ctor_fields(ir)
          && let Some(mp) = iptrs.first().copied()
        {
          let mname = ann.intern_name_chain(mp).unwrap_or_default();
          ann.set(ir, SK_IMPORT, Some(&mname));
          let import_all = isc.first().copied().unwrap_or(0) != 0;
          let is_exported = isc.get(1).copied().unwrap_or(1) != 0;
          let is_meta = isc.get(2).copied().unwrap_or(0) != 0;
          if seen_imports.insert(mname.clone()) {
            imports_out.push((mname, import_all, is_exported, is_meta, ir));
          }
        }
      }
    }

    // constNames (ptr[1])
    if let PtrTarget::Obj(arr_r) = reg.resolve(ptrs[1]) {
      ann.set(arr_r, SK_ARRAY, Some("constNames"));
    }
    if let Some(elems) = reg.array_elems(ptrs[1]) {
      for np in elems {
        let _ = ann.intern_name_chain(np);
      }
    }

    // constants (ptr[2])
    if let PtrTarget::Obj(arr_r) = reg.resolve(ptrs[2]) {
      ann.set(arr_r, SK_ARRAY, Some("constants"));
    }
    if let Some(elems) = reg.array_elems(ptrs[2]) {
      for cp in elems {
        if let Some((ci_r, cname, kind_str)) = ann.mark_constant_info(cp) {
          if !const_map.contains_key(&cname) {
            const_order.push(cname.clone());
          }
          const_map.insert(cname, (ci_r, kind_str));
        }
      }
    }

    // extraConstNames (ptr[3])
    if let PtrTarget::Obj(arr_r) = reg.resolve(ptrs[3]) {
      ann.set(arr_r, SK_ARRAY, Some("extraConstNames"));
    }
    if let Some(elems) = reg.array_elems(ptrs[3]) {
      for np in elems {
        let _ = ann.intern_name_chain(np);
      }
    }

    // entries (ptr[4])
    if let PtrTarget::Obj(arr_r) = reg.resolve(ptrs[4]) {
      ann.set(arr_r, SK_EXT_ENTRIES, Some("entries"));
    }
    if let Some(elems) = reg.array_elems(ptrs[4]) {
      for pair_p in elems {
        if let PtrTarget::Obj(pr) = reg.resolve(pair_p)
          && let Some((_, pptrs, _)) = reg.ctor_fields(pr)
          && pptrs.len() >= 2
        {
          let key = ann.intern_name_chain(pptrs[0]).unwrap_or_default();
          ann.set(pr, SK_EXT_ENTRY, Some(&key));
          let count = reg.array_elems(pptrs[1]).map_or(0, |v| v.len());
          if let PtrTarget::Obj(tr) = reg.resolve(pptrs[1]) {
            let lbl = format!("{key} ({count})");
            ann.set(tr, SK_ARRAY, Some(&lbl));
            if key == "Lean.IR.declMapExt" {
              crate::ir_sem::annotate_ir_decl_array(&mut ann, pptrs[1]);
            } else if matches!(
              key.as_str(),
              "Lean.builtinInitAttr" | "Lean.regularInitAttr" | "Lean.exportAttr"
            ) {
              crate::ir_sem::annotate_name_pairs(&mut ann, pptrs[1]);
            }
          }
          if seen_exts.insert(key.clone()) {
            ext_tables.push((key, count, pr));
          }
        }
      }
    }
  }

  ann.fill_defaults();

  let mut json = String::with_capacity(4096);
  json.push_str("{\"fmt\":1,\"mod\":");
  push_str(&mut json, mod_name);
  json.push_str(",\"lib\":");
  push_str(&mut json, lib_label);

  json.push_str(",\"semKinds\":[");
  for (i, k) in SEM_KINDS.iter().enumerate() {
    if i > 0 {
      json.push(',');
    }
    push_str(&mut json, k);
  }
  json.push_str("],\"strings\":[");
  for (i, s) in ann.strs.list.iter().enumerate() {
    if i > 0 {
      json.push(',');
    }
    push_str(&mut json, s);
  }

  json.push_str("],\"parts\":[");
  let mut total_bytes = 0usize;
  for (p_idx, part) in reg.parts.iter().enumerate() {
    if p_idx > 0 {
      json.push(',');
    }
    total_bytes += part.bytes.len();
    let mut obj_words = Vec::with_capacity(part.objects.len() * 4);
    for (o_idx, obj) in part.objects.iter().enumerate() {
      let a = ann.anns[p_idx][o_idx];
      let packed_meta =
        (u32::from(a.sem_kind) << 16) | (u32::from(obj.tag) << 8) | u32::from(obj.other);
      obj_words.push(obj.byte_off);
      obj_words.push(obj.byte_len);
      obj_words.push(packed_meta);
      obj_words.push(a.label_idx);
    }
    json.push_str("{\"part\":");
    push_str(&mut json, &part.kind);
    json.push_str(",\"file\":");
    push_str(&mut json, &part.file_path);
    let _ = write!(
      json,
      ",\"byteLen\":{},\"baseHex\":\"{:#x}\",\"rootHex\":\"{:#x}\",\"rootRef\":",
      part.bytes.len(),
      part.header.base,
      part.header.root
    );
    match reg.root_ref(p_idx) {
      Some(rr) => {
        let _ = write!(json, "[{},{}]", rr.part, rr.idx);
      }
      None => json.push_str("null"),
    }
    json.push_str(",\"header\":{\"version\":");
    let _ = write!(json, "{},\"flags\":{},\"leanVersion\":", part.header.version, part.header.flags);
    push_str(&mut json, &part.header.lean_version);
    json.push_str(",\"gitHash\":");
    push_str(&mut json, &part.header.git_hash);
    json.push_str("},\"bytesB64\":");
    push_str(&mut json, &encode_bytes(&part.bytes));
    json.push_str(",\"objTableB64\":");
    push_str(&mut json, &encode_u32_le(&obj_words));
    json.push('}');
  }

  json.push_str("],\"constants\":[");
  let mut consts_summary = Vec::with_capacity(const_order.len());
  for (i, cname) in const_order.iter().enumerate() {
    if i > 0 {
      json.push(',');
    }
    let (r, kind_str) = const_map[cname];
    consts_summary.push((cname.clone(), kind_str));
    json.push('[');
    push_str(&mut json, cname);
    let _ = write!(json, ",{},{},", r.part, r.idx);
    push_str(&mut json, kind_str);
    json.push(']');
  }

  json.push_str("],\"imports\":[");
  let mut imports_summary = Vec::with_capacity(imports_out.len());
  for (i, (mname, ia, ie, im, ir)) in imports_out.iter().enumerate() {
    if i > 0 {
      json.push(',');
    }
    imports_summary.push(mname.clone());
    json.push('[');
    push_str(&mut json, mname);
    let _ = write!(json, ",{ia},{ie},{im},{},{}]", ir.part, ir.idx);
  }

  json.push_str("],\"extTables\":[");
  for (i, (key, cnt, pr)) in ext_tables.iter().enumerate() {
    if i > 0 {
      json.push(',');
    }
    json.push('[');
    push_str(&mut json, key);
    let _ = write!(json, ",{cnt},{},{}]", pr.part, pr.idx);
  }
  json.push_str("]}");

  let dump_path = out_dir.join("data/olean").join(format!("{mod_name}.js"));
  let key = format!("olean:{mod_name}");
  write_ltv_js(&dump_path, &key, &json)?;

  Ok(OleanExtractSummary {
    consts: consts_summary,
    imports: imports_summary,
    total_bytes,
    part_count: reg.parts.len(),
  })
}
