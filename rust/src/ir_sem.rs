//! Semantic IR decoder, visual instruction builder, and dump writer for `.ir` / `.ir.sig` (and `.olean` fallback).

use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::Path;

use crate::base64::{encode_bytes, encode_u32_le};
use crate::json::{push_str, write_ltv_js};
use crate::olean_sem::{
  Annotator, SEM_KINDS, SK_ARRAY, SK_EXT_ENTRIES, SK_EXT_ENTRY, SK_IMPORT, SK_INIT_PAIR,
  SK_IR_ALT, SK_IR_CTOR, SK_IR_EXPR, SK_IR_EXT_ENTRY, SK_IR_EXTERN, SK_IR_FDECL, SK_IR_FNBODY,
  SK_IR_PARAM, SK_IR_TYPE, SK_LIST_CONS, SK_MODULE_DATA, SK_MPZ, SK_OPTION_SOME,
};
use crate::region::{MultiRegion, ObjRef, PtrTarget};

#[derive(Clone)]
enum Tok {
  Plain(String),
  Kw(&'static str),
  Var(String),
  Jp(String),
  Fun(String),
  Const(String),
  Meta(String),
}

struct OpRow {
  indent: u32,
  obj: Option<ObjRef>,
  kind: &'static str,
  toks: Vec<Tok>,
}

struct IrDeclEntry {
  name: String,
  kind: &'static str, // "fdecl" | "extern"
  obj: ObjRef,
  params: Vec<(String, bool, String)>, // (varName, borrow, tyStr)
  ret_ty: String,
  sorry_dep: Option<String>,
  externs: Vec<(String, String)>,
  ops: Vec<OpRow>,
  callees: Vec<String>,
}

fn tok_list_json(out: &mut String, toks: &[Tok]) {
  out.push('[');
  for (i, t) in toks.iter().enumerate() {
    if i > 0 {
      out.push(',');
    }
    match t {
      Tok::Plain(s) => push_str(out, s),
      Tok::Kw(s) => {
        out.push_str("[0,");
        push_str(out, s);
        out.push(']');
      }
      Tok::Var(s) => {
        out.push_str("[1,");
        push_str(out, s);
        out.push(']');
      }
      Tok::Jp(s) => {
        out.push_str("[2,");
        push_str(out, s);
        out.push(']');
      }
      Tok::Fun(s) => {
        out.push_str("[3,");
        push_str(out, s);
        out.push(']');
      }
      Tok::Const(s) => {
        out.push_str("[4,");
        push_str(out, s);
        out.push(']');
      }
      Tok::Meta(s) => {
        out.push_str("[5,");
        push_str(out, s);
        out.push(']');
      }
    }
  }
  out.push(']');
}

fn decode_ir_ty(ann: &mut Annotator<'_>, p: u64) -> String {
  match ann.reg.resolve(p) {
    PtrTarget::Scalar(n) => match n {
      0 => "float".to_string(),
      1 => "uint8".to_string(),
      2 => "uint16".to_string(),
      3 => "uint32".to_string(),
      4 => "uint64".to_string(),
      5 => "usize".to_string(),
      6 => "erased".to_string(),
      7 => "obj".to_string(),
      8 => "tobj".to_string(),
      9 => "float32".to_string(),
      12 => "tagged".to_string(),
      13 => "void".to_string(),
      other => format!("ty#{other}"),
    },
    PtrTarget::Obj(r) => {
      ann.set(r, SK_IR_TYPE, None);
      let Some((tag, ptrs, _)) = ann.reg.ctor_fields(r) else {
        return "?".to_string();
      };
      let ptrs = ptrs.to_vec();
      match (tag, ptrs.as_slice()) {
        (10, &[opt_n, ts_p]) => {
          let sname = decode_opt_name(ann, opt_n).unwrap_or_else(|| "anon".to_string());
          let ts: Vec<String> = ann
            .reg
            .array_elems(ts_p)
            .unwrap_or_default()
            .into_iter()
            .map(|t| decode_ir_ty(ann, t))
            .collect();
          format!("struct {sname} ({})", ts.join(", "))
        }
        (11, &[n_p, ts_p]) => {
          let uname = ann.intern_name_chain(n_p).unwrap_or_else(|| "anon".to_string());
          let ts: Vec<String> = ann
            .reg
            .array_elems(ts_p)
            .unwrap_or_default()
            .into_iter()
            .map(|t| decode_ir_ty(ann, t))
            .collect();
          format!("union {uname} ({})", ts.join(", "))
        }
        _ => format!("ty_tag_{tag}"),
      }
    }
    _ => "?".to_string(),
  }
}

fn decode_opt_name(ann: &mut Annotator<'_>, p: u64) -> Option<String> {
  match ann.reg.resolve(p) {
    PtrTarget::Scalar(0) => None,
    PtrTarget::Obj(r) => {
      let (tag, ptrs, _) = ann.reg.ctor_fields(r)?;
      if tag == 1 && let Some(&np) = ptrs.first() {
        let nm = ann.intern_name_chain(np);
        ann.set(r, SK_OPTION_SOME, nm.as_deref());
        nm
      } else {
        None
      }
    }
    _ => None,
  }
}

fn decode_nat_label(ann: &mut Annotator<'_>, p: u64) -> String {
  let s = ann.reg.decode_nat_str(p).unwrap_or_else(|| "?".to_string());
  if let PtrTarget::Obj(r) = ann.reg.resolve(p) {
    ann.set(r, SK_MPZ, Some(&s));
  }
  s
}

fn push_arg_toks(ann: &mut Annotator<'_>, p: u64, out: &mut Vec<Tok>) {
  match ann.reg.resolve(p) {
    PtrTarget::Scalar(1) => out.push(Tok::Kw("◾")),
    PtrTarget::Obj(r) => {
      if let Some((tag, ptrs, _)) = ann.reg.ctor_fields(r)
        && tag == 0
        && let Some(&vp) = ptrs.first()
      {
        let vn = format!("x_{}", decode_nat_label(ann, vp));
        ann.set(r, SK_IR_EXPR, Some(&vn));
        out.push(Tok::Var(vn));
        return;
      }
      out.push(Tok::Plain("?".to_string()));
    }
    _ => out.push(Tok::Plain("?".to_string())),
  }
}

fn push_args_toks(ann: &mut Annotator<'_>, arr_p: u64, out: &mut Vec<Tok>) {
  if let PtrTarget::Obj(r) = ann.reg.resolve(arr_p) {
    ann.set(r, SK_ARRAY, None);
  }
  let elems = ann.reg.array_elems(arr_p).unwrap_or_default();
  for (i, ep) in elems.into_iter().enumerate() {
    if i > 0 {
      out.push(Tok::Plain(" ".to_string()));
    }
    push_arg_toks(ann, ep, out);
  }
}

struct CtorDecoded {
  name: String,
  cidx: String,
  size: String,
  usize_cnt: String,
  ssize: String,
}

fn decode_ctor_info(ann: &mut Annotator<'_>, p: u64) -> Option<CtorDecoded> {
  let PtrTarget::Obj(r) = ann.reg.resolve(p) else {
    return None;
  };
  let (tag, ptrs, _) = ann.reg.ctor_fields(r)?;
  if tag != 0 || ptrs.len() < 5 {
    return None;
  }
  let name = ann.intern_name_chain(ptrs[0]).unwrap_or_default();
  let cidx = decode_nat_label(ann, ptrs[1]);
  let size = decode_nat_label(ann, ptrs[2]);
  let usize_cnt = decode_nat_label(ann, ptrs[3]);
  let ssize = decode_nat_label(ann, ptrs[4]);
  ann.set(r, SK_IR_CTOR, Some(&name));
  Some(CtorDecoded {
    name,
    cidx,
    size,
    usize_cnt,
    ssize,
  })
}

fn push_expr_toks(
  ann: &mut Annotator<'_>,
  p: u64,
  out: &mut Vec<Tok>,
  callees: &mut Vec<String>,
  seen_callees: &mut HashSet<String>,
) {
  let PtrTarget::Obj(r) = ann.reg.resolve(p) else {
    out.push(Tok::Plain("?".to_string()));
    return;
  };
  let Some((tag, ptrs, sc)) = ann.reg.ctor_fields(r) else {
    out.push(Tok::Plain("?".to_string()));
    return;
  };
  let lbl = match tag {
    0 => "ctor",
    1 => "reset",
    2 => "reuse",
    3 => "proj",
    4 => "uproj",
    5 => "sproj",
    6 => "fap",
    7 => "pap",
    8 => "ap",
    9 => "box",
    10 => "unbox",
    11 => "lit",
    12 => "isShared",
    _ => "expr",
  };
  ann.set(r, SK_IR_EXPR, Some(lbl));
  match (tag, ptrs) {
    (0, &[ip, ysp]) => {
      out.push(Tok::Kw("ctor"));
      if let Some(ci) = decode_ctor_info(ann, ip) {
        out.push(Tok::Plain("_".to_string()));
        out.push(Tok::Meta(ci.cidx));
        out.push(Tok::Plain(" ".to_string()));
        out.push(Tok::Const(ci.name));
        let _ = (ci.size, ci.usize_cnt, ci.ssize);
      }
      out.push(Tok::Plain(" ".to_string()));
      push_args_toks(ann, ysp, out);
    }
    (1, &[np, xp]) => {
      out.push(Tok::Kw("reset"));
      out.push(Tok::Plain(format!("[{}] ", decode_nat_label(ann, np))));
      out.push(Tok::Var(format!("x_{}", decode_nat_label(ann, xp))));
    }
    (2, &[xp, ip, ysp]) => {
      let updt = sc.first().copied().unwrap_or(0) != 0;
      out.push(Tok::Kw("reuse"));
      out.push(Tok::Plain(" ".to_string()));
      out.push(Tok::Var(format!("x_{}", decode_nat_label(ann, xp))));
      out.push(Tok::Plain(if updt { " in ctor! " } else { " in ctor " }.to_string()));
      if let Some(ci) = decode_ctor_info(ann, ip) {
        out.push(Tok::Const(ci.name));
        out.push(Tok::Plain(" ".to_string()));
      }
      push_args_toks(ann, ysp, out);
    }
    (3, &[ip, xp]) => {
      out.push(Tok::Kw("proj"));
      out.push(Tok::Plain(format!("[{}] ", decode_nat_label(ann, ip))));
      out.push(Tok::Var(format!("x_{}", decode_nat_label(ann, xp))));
    }
    (4, &[ip, xp]) => {
      out.push(Tok::Kw("uproj"));
      out.push(Tok::Plain(format!("[{}] ", decode_nat_label(ann, ip))));
      out.push(Tok::Var(format!("x_{}", decode_nat_label(ann, xp))));
    }
    (5, &[np, op, xp]) => {
      out.push(Tok::Kw("sproj"));
      out.push(Tok::Plain(format!(
        "[{}, {}] ",
        decode_nat_label(ann, np),
        decode_nat_label(ann, op)
      )));
      out.push(Tok::Var(format!("x_{}", decode_nat_label(ann, xp))));
    }
    (6, &[cp, ysp]) | (7, &[cp, ysp]) => {
      let callee = ann.intern_name_chain(cp).unwrap_or_default();
      ann.set(r, SK_IR_EXPR, Some(&format!("{lbl} {callee}")));
      if !callee.is_empty() && seen_callees.insert(callee.clone()) {
        callees.push(callee.clone());
      }
      if tag == 7 {
        out.push(Tok::Kw("pap"));
        out.push(Tok::Plain(" ".to_string()));
      }
      out.push(Tok::Fun(callee));
      out.push(Tok::Plain(" ".to_string()));
      push_args_toks(ann, ysp, out);
    }
    (8, &[xp, ysp]) => {
      out.push(Tok::Kw("ap"));
      out.push(Tok::Plain(" ".to_string()));
      out.push(Tok::Var(format!("x_{}", decode_nat_label(ann, xp))));
      out.push(Tok::Plain(" ".to_string()));
      push_args_toks(ann, ysp, out);
    }
    (9, &[tp, xp]) => {
      out.push(Tok::Kw("box"));
      out.push(Tok::Plain(format!(" ({}) ", decode_ir_ty(ann, tp))));
      out.push(Tok::Var(format!("x_{}", decode_nat_label(ann, xp))));
    }
    (10, &[xp]) => {
      out.push(Tok::Kw("unbox"));
      out.push(Tok::Plain(" ".to_string()));
      out.push(Tok::Var(format!("x_{}", decode_nat_label(ann, xp))));
    }
    (11, &[lp]) => {
      if let PtrTarget::Obj(lr) = ann.reg.resolve(lp)
        && let Some((lt, lptrs, _)) = ann.reg.ctor_fields(lr)
      {
        match (lt, lptrs) {
          (0, &[np]) => {
            let dec = decode_nat_label(ann, np);
            ann.set(lr, SK_IR_EXPR, Some(&dec));
            out.push(Tok::Meta(dec));
          }
          (1, &[sp]) => {
            let s = ann.reg.decode_string(sp).unwrap_or_default();
            let quoted = format!("{s:?}");
            ann.set(lr, SK_IR_EXPR, Some(&quoted));
            out.push(Tok::Meta(quoted));
          }
          _ => out.push(Tok::Plain("lit?".to_string())),
        }
      }
    }
    (12, &[xp]) => {
      out.push(Tok::Kw("isShared"));
      out.push(Tok::Plain(" ".to_string()));
      out.push(Tok::Var(format!("x_{}", decode_nat_label(ann, xp))));
    }
    _ => out.push(Tok::Plain(format!("expr#{tag}"))),
  }
}

fn decode_params(ann: &mut Annotator<'_>, arr_p: u64) -> Vec<(String, bool, String)> {
  if let PtrTarget::Obj(r) = ann.reg.resolve(arr_p) {
    ann.set(r, SK_ARRAY, None);
  }
  let mut params = Vec::new();
  for pp in ann.reg.array_elems(arr_p).unwrap_or_default() {
    if let PtrTarget::Obj(r) = ann.reg.resolve(pp)
      && let Some((_, ptrs, sc)) = ann.reg.ctor_fields(r)
      && ptrs.len() >= 2
    {
      let vn = format!("x_{}", decode_nat_label(ann, ptrs[0]));
      let borrow = sc.first().copied().unwrap_or(0) != 0;
      let ty_str = decode_ir_ty(ann, ptrs[1]);
      ann.set(r, SK_IR_PARAM, Some(&vn));
      params.push((vn, borrow, ty_str));
    }
  }
  params
}

fn walk_fn_body(
  ann: &mut Annotator<'_>,
  mut p: u64,
  indent: u32,
  ops: &mut Vec<OpRow>,
  callees: &mut Vec<String>,
  seen_callees: &mut HashSet<String>,
) {
  let mut guard = 0usize;
  loop {
    guard += 1;
    if guard > 50_000 {
      break;
    }
    match ann.reg.resolve(p) {
      PtrTarget::Scalar(12) => {
        ops.push(OpRow {
          indent,
          obj: None,
          kind: "unreachable",
          toks: vec![Tok::Kw("unreachable")],
        });
        break;
      }
      PtrTarget::Obj(r) => {
        let Some((tag, ptrs, sc)) = ann.reg.ctor_fields(r) else {
          break;
        };
        match (tag, ptrs) {
          (0, &[xp, tp, ep, next]) => {
            let vn = format!("x_{}", decode_nat_label(ann, xp));
            let ty_s = decode_ir_ty(ann, tp);
            ann.set(r, SK_IR_FNBODY, Some(&format!("let {vn}")));
            let mut toks = vec![
              Tok::Kw("let"),
              Tok::Plain(" ".to_string()),
              Tok::Var(vn),
              Tok::Plain(" : ".to_string()),
              Tok::Meta(ty_s),
              Tok::Plain(" := ".to_string()),
            ];
            push_expr_toks(ann, ep, &mut toks, callees, seen_callees);
            ops.push(OpRow {
              indent,
              obj: Some(r),
              kind: "vdecl",
              toks,
            });
            p = next;
          }
          (1, &[jp, xsp, vp, next]) => {
            let jn = format!("block_{}", decode_nat_label(ann, jp));
            ann.set(r, SK_IR_FNBODY, Some(&format!("jp {jn}")));
            let jparams = decode_params(ann, xsp);
            let mut toks = vec![Tok::Kw("jp"), Tok::Plain(" ".to_string()), Tok::Jp(jn)];
            for (vn, borrow, ty_s) in jparams {
              toks.push(Tok::Plain(" (".to_string()));
              if borrow {
                toks.push(Tok::Kw("@&"));
              }
              toks.push(Tok::Var(vn));
              toks.push(Tok::Plain(" : ".to_string()));
              toks.push(Tok::Meta(ty_s));
              toks.push(Tok::Plain(")".to_string()));
            }
            toks.push(Tok::Plain(" :=".to_string()));
            ops.push(OpRow {
              indent,
              obj: Some(r),
              kind: "jdecl",
              toks,
            });
            walk_fn_body(ann, vp, indent + 1, ops, callees, seen_callees);
            p = next;
          }
          (2, &[xp, ip, yp, next]) => {
            ann.set(r, SK_IR_FNBODY, Some("set"));
            let mut toks = vec![
              Tok::Kw("set"),
              Tok::Plain(" ".to_string()),
              Tok::Var(format!("x_{}", decode_nat_label(ann, xp))),
              Tok::Plain(format!("[{}] := ", decode_nat_label(ann, ip))),
            ];
            push_arg_toks(ann, yp, &mut toks);
            ops.push(OpRow {
              indent,
              obj: Some(r),
              kind: "set",
              toks,
            });
            p = next;
          }
          (3, &[xp, cp, next]) => {
            ann.set(r, SK_IR_FNBODY, Some("setTag"));
            let toks = vec![
              Tok::Kw("setTag"),
              Tok::Plain(" ".to_string()),
              Tok::Var(format!("x_{}", decode_nat_label(ann, xp))),
              Tok::Plain(format!(" := {}", decode_nat_label(ann, cp))),
            ];
            ops.push(OpRow {
              indent,
              obj: Some(r),
              kind: "setTag",
              toks,
            });
            p = next;
          }
          (4, &[xp, ip, yp, next]) => {
            ann.set(r, SK_IR_FNBODY, Some("uset"));
            let toks = vec![
              Tok::Kw("uset"),
              Tok::Plain(" ".to_string()),
              Tok::Var(format!("x_{}", decode_nat_label(ann, xp))),
              Tok::Plain(format!("[{}] := ", decode_nat_label(ann, ip))),
              Tok::Var(format!("x_{}", decode_nat_label(ann, yp))),
            ];
            ops.push(OpRow {
              indent,
              obj: Some(r),
              kind: "uset",
              toks,
            });
            p = next;
          }
          (5, &[xp, ip, op_off, yp, tp, next]) => {
            ann.set(r, SK_IR_FNBODY, Some("sset"));
            let toks = vec![
              Tok::Kw("sset"),
              Tok::Plain(" ".to_string()),
              Tok::Var(format!("x_{}", decode_nat_label(ann, xp))),
              Tok::Plain(format!(
                "[{}, {}] : ",
                decode_nat_label(ann, ip),
                decode_nat_label(ann, op_off)
              )),
              Tok::Meta(decode_ir_ty(ann, tp)),
              Tok::Plain(" := ".to_string()),
              Tok::Var(format!("x_{}", decode_nat_label(ann, yp))),
            ];
            ops.push(OpRow {
              indent,
              obj: Some(r),
              kind: "sset",
              toks,
            });
            p = next;
          }
          (6, &[xp, np, next]) | (7, &[xp, np, next]) => {
            let kw = if tag == 6 { "inc" } else { "dec" };
            ann.set(r, SK_IR_FNBODY, Some(kw));
            let n_s = decode_nat_label(ann, np);
            let chk = sc.first().copied().unwrap_or(0) != 0;
            let per = sc.get(1).copied().unwrap_or(0) != 0;
            let mut note = String::new();
            if n_s != "1" {
              let _ = write!(note, "[{n_s}]");
            }
            if !chk {
              note.push_str("[nochk]");
            }
            if per {
              note.push_str("[pers]");
            }
            let toks = vec![
              Tok::Kw(kw),
              Tok::Plain(format!("{note} ")),
              Tok::Var(format!("x_{}", decode_nat_label(ann, xp))),
            ];
            ops.push(OpRow {
              indent,
              obj: Some(r),
              kind: kw,
              toks,
            });
            p = next;
          }
          (8, &[xp, next]) => {
            ann.set(r, SK_IR_FNBODY, Some("del"));
            ops.push(OpRow {
              indent,
              obj: Some(r),
              kind: "del",
              toks: vec![
                Tok::Kw("del"),
                Tok::Plain(" ".to_string()),
                Tok::Var(format!("x_{}", decode_nat_label(ann, xp))),
              ],
            });
            p = next;
          }
          (9, &[tid_p, xp, tp, cs_p]) => {
            let tid = ann.intern_name_chain(tid_p).unwrap_or_default();
            let ty_s = decode_ir_ty(ann, tp);
            ann.set(r, SK_IR_FNBODY, Some(&format!("case {tid}")));
            if let PtrTarget::Obj(ar) = ann.reg.resolve(cs_p) {
              ann.set(ar, SK_ARRAY, Some("alts"));
            }
            ops.push(OpRow {
              indent,
              obj: Some(r),
              kind: "case",
              toks: vec![
                Tok::Kw("case"),
                Tok::Plain(" ".to_string()),
                Tok::Var(format!("x_{}", decode_nat_label(ann, xp))),
                Tok::Plain(" : ".to_string()),
                Tok::Meta(ty_s),
                Tok::Plain(" (".to_string()),
                Tok::Const(tid),
                Tok::Plain(") ".to_string()),
                Tok::Kw("of"),
              ],
            });
            for ap in ann.reg.array_elems(cs_p).unwrap_or_default() {
              if let PtrTarget::Obj(alt_r) = ann.reg.resolve(ap)
                && let Some((atag, aptrs, _)) = ann.reg.ctor_fields(alt_r)
              {
                match (atag, aptrs) {
                  (0, &[ci_p, body_p]) => {
                    let ci = decode_ctor_info(ann, ci_p);
                    let cname = ci.as_ref().map_or_else(String::new, |c| c.name.clone());
                    ann.set(alt_r, SK_IR_ALT, Some(&cname));
                    ops.push(OpRow {
                      indent: indent + 1,
                      obj: Some(alt_r),
                      kind: "alt",
                      toks: vec![
                        Tok::Const(cname),
                        Tok::Plain(" →".to_string()),
                      ],
                    });
                    walk_fn_body(ann, body_p, indent + 2, ops, callees, seen_callees);
                  }
                  (1, &[body_p]) => {
                    ann.set(alt_r, SK_IR_ALT, Some("default"));
                    ops.push(OpRow {
                      indent: indent + 1,
                      obj: Some(alt_r),
                      kind: "alt",
                      toks: vec![Tok::Kw("default"), Tok::Plain(" →".to_string())],
                    });
                    walk_fn_body(ann, body_p, indent + 2, ops, callees, seen_callees);
                  }
                  _ => {}
                }
              }
            }
            break;
          }
          (10, &[xp]) => {
            ann.set(r, SK_IR_FNBODY, Some("ret"));
            let mut toks = vec![Tok::Kw("ret"), Tok::Plain(" ".to_string())];
            push_arg_toks(ann, xp, &mut toks);
            ops.push(OpRow {
              indent,
              obj: Some(r),
              kind: "ret",
              toks,
            });
            break;
          }
          (11, &[jp, ysp]) => {
            let jn = format!("block_{}", decode_nat_label(ann, jp));
            ann.set(r, SK_IR_FNBODY, Some(&format!("jmp {jn}")));
            let mut toks = vec![Tok::Kw("jmp"), Tok::Plain(" ".to_string()), Tok::Jp(jn), Tok::Plain(" ".to_string())];
            push_args_toks(ann, ysp, &mut toks);
            ops.push(OpRow {
              indent,
              obj: Some(r),
              kind: "jmp",
              toks,
            });
            break;
          }
          _ => break,
        }
      }
      _ => break,
    }
  }
}

fn decode_externs(ann: &mut Annotator<'_>, mut p: u64) -> Vec<(String, String)> {
  let mut out = Vec::new();
  let mut seen = HashSet::new();
  while let PtrTarget::Obj(r) = ann.reg.resolve(p) {
    if !seen.insert(r) {
      break;
    }
    let Some((tag, ptrs, _)) = ann.reg.ctor_fields(r) else {
      break;
    };
    if tag != 1 || ptrs.len() != 2 {
      break;
    }
    ann.set(r, SK_LIST_CONS, None);
    let item_p = ptrs[0];
    p = ptrs[1];
    match ann.reg.resolve(item_p) {
      PtrTarget::Scalar(3) => out.push(("all".to_string(), "opaque".to_string())),
      PtrTarget::Obj(er) => {
        if let Some((et, eptrs, _)) = ann.reg.ctor_fields(er) {
          match (et, eptrs) {
            (0, &[bp]) => {
              let b = ann.intern_name_chain(bp).unwrap_or_default();
              ann.set(er, SK_IR_EXT_ENTRY, Some(&format!("adhoc {b}")));
              out.push((b, "adhoc".to_string()));
            }
            (1, &[bp, pp]) => {
              let b = ann.intern_name_chain(bp).unwrap_or_default();
              let pat = ann.reg.decode_string(pp).unwrap_or_default();
              ann.set(er, SK_IR_EXT_ENTRY, Some(&format!("inline {b}: {pat}")));
              out.push((b, format!("inline {pat:?}")));
            }
            (2, &[bp, fp]) => {
              let b = ann.intern_name_chain(bp).unwrap_or_default();
              let fn_s = ann.reg.decode_string(fp).unwrap_or_default();
              ann.set(er, SK_IR_EXT_ENTRY, Some(&format!("std {b}: {fn_s}")));
              out.push((b, format!("standard {fn_s}")));
            }
            _ => {}
          }
        }
      }
      _ => {}
    }
  }
  out
}

fn decode_ir_decl(ann: &mut Annotator<'_>, dp: u64) -> Option<IrDeclEntry> {
  let PtrTarget::Obj(r) = ann.reg.resolve(dp) else {
    return None;
  };
  let (tag, ptrs, _) = ann.reg.ctor_fields(r)?;
  match (tag, ptrs) {
    (0, &[fp, xsp, tp, bp, infop]) => {
      let name = ann.intern_name_chain(fp)?;
      ann.set(r, SK_IR_FDECL, Some(&name));
      let params = decode_params(ann, xsp);
      let ret_ty = decode_ir_ty(ann, tp);
      let sorry_dep = decode_opt_name(ann, infop);
      let mut ops = Vec::new();
      let mut callees = Vec::new();
      let mut seen = HashSet::new();
      walk_fn_body(ann, bp, 0, &mut ops, &mut callees, &mut seen);
      Some(IrDeclEntry {
        name,
        kind: "fdecl",
        obj: r,
        params,
        ret_ty,
        sorry_dep,
        externs: Vec::new(),
        ops,
        callees,
      })
    }
    (1, &[fp, xsp, tp, extp]) => {
      let name = ann.intern_name_chain(fp)?;
      ann.set(r, SK_IR_EXTERN, Some(&name));
      let params = decode_params(ann, xsp);
      let ret_ty = decode_ir_ty(ann, tp);
      let externs = decode_externs(ann, extp);
      Some(IrDeclEntry {
        name,
        kind: "extern",
        obj: r,
        params,
        ret_ty,
        sorry_dep: None,
        externs,
        ops: Vec::new(),
        callees: Vec::new(),
      })
    }
    _ => None,
  }
}

pub fn annotate_ir_decl_array(ann: &mut Annotator<'_>, arr_p: u64) {
  for dp in ann.reg.array_elems(arr_p).unwrap_or_default() {
    let _ = decode_ir_decl(ann, dp);
  }
}

pub fn annotate_name_pairs(ann: &mut Annotator<'_>, arr_p: u64) {
  for pair_p in ann.reg.array_elems(arr_p).unwrap_or_default() {
    if let PtrTarget::Obj(pr) = ann.reg.resolve(pair_p)
      && let Some((_, pptrs, _)) = ann.reg.ctor_fields(pr)
      && pptrs.len() >= 2
    {
      let a = ann.intern_name_chain(pptrs[0]).unwrap_or_default();
      let b = ann.intern_name_chain(pptrs[1]).unwrap_or_default();
      let lbl = format!("{a} -> {b}");
      ann.set(pr, SK_INIT_PAIR, Some(&lbl));
    }
  }
}

pub struct IrExtractSummary {
  pub decl_names: Vec<String>,
  pub total_bytes: usize,
  pub ir_in_olean: bool,
}

pub fn write_ir_dump(
  out_dir: &Path,
  mod_name: &str,
  lib_label: &str,
  part_specs: &[(&str, &Path)],
  ir_in_olean: bool,
) -> Result<Option<IrExtractSummary>, String> {
  let reg = MultiRegion::load_files(part_specs)?;
  let mut ann = Annotator::new(&reg);

  let mut imports: Vec<(String, ObjRef)> = Vec::new();
  let mut inits: Vec<(String, String, ObjRef)> = Vec::new();
  let mut decls: Vec<IrDeclEntry> = Vec::new();
  let mut found_ir_table = false;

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

    if let PtrTarget::Obj(arr_r) = reg.resolve(ptrs[0]) {
      ann.set(arr_r, SK_ARRAY, Some("imports"));
    }
    if part_idx == reg.parts.len() - 1 {
      for ep in reg.array_elems(ptrs[0]).unwrap_or_default() {
        if let PtrTarget::Obj(ir) = reg.resolve(ep)
          && let Some((_, iptrs, _)) = reg.ctor_fields(ir)
          && let Some(&mp) = iptrs.first()
        {
          let mn = ann.intern_name_chain(mp).unwrap_or_default();
          ann.set(ir, SK_IMPORT, Some(&mn));
          imports.push((mn, ir));
        }
      }
    }

    if let PtrTarget::Obj(arr_r) = reg.resolve(ptrs[4]) {
      ann.set(arr_r, SK_EXT_ENTRIES, Some("entries"));
    }
    for pair_p in reg.array_elems(ptrs[4]).unwrap_or_default() {
      let PtrTarget::Obj(pr) = reg.resolve(pair_p) else {
        continue;
      };
      let Some((_, pptrs, _)) = reg.ctor_fields(pr) else {
        continue;
      };
      if pptrs.len() < 2 {
        continue;
      }
      let key = ann.intern_name_chain(pptrs[0]).unwrap_or_default();
      ann.set(pr, SK_EXT_ENTRY, Some(&key));
      if key == "Lean.IR.declMapExt" {
        found_ir_table = true;
        if let PtrTarget::Obj(tr) = reg.resolve(pptrs[1]) {
          ann.set(tr, SK_ARRAY, Some("Lean.IR.declMapExt"));
        }
        for dp in reg.array_elems(pptrs[1]).unwrap_or_default() {
          if let Some(d) = decode_ir_decl(&mut ann, dp) {
            decls.push(d);
          }
        }
      } else if key == "Lean.regularInitAttr" {
        if let PtrTarget::Obj(tr) = reg.resolve(pptrs[1]) {
          ann.set(tr, SK_ARRAY, Some("Lean.regularInitAttr"));
        }
        for ip in reg.array_elems(pptrs[1]).unwrap_or_default() {
          if let PtrTarget::Obj(ir) = reg.resolve(ip)
            && let Some((_, iptrs, _)) = reg.ctor_fields(ir)
            && iptrs.len() >= 2
          {
            let a = ann.intern_name_chain(iptrs[0]).unwrap_or_default();
            let b = ann.intern_name_chain(iptrs[1]).unwrap_or_default();
            ann.set(ir, SK_INIT_PAIR, Some(&format!("{a} -> {b}")));
            inits.push((a, b, ir));
          }
        }
      }
    }
  }

  if ir_in_olean && !found_ir_table && decls.is_empty() && inits.is_empty() {
    return Ok(None);
  }

  ann.fill_defaults();

  let mut json = String::with_capacity(4096);
  json.push_str("{\"fmt\":1,\"mod\":");
  push_str(&mut json, mod_name);
  json.push_str(",\"lib\":");
  push_str(&mut json, lib_label);
  let _ = write!(json, ",\"irInOlean\":{ir_in_olean}");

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

  json.push_str("],\"imports\":[");
  for (i, (mn, ir)) in imports.iter().enumerate() {
    if i > 0 {
      json.push(',');
    }
    json.push('[');
    push_str(&mut json, mn);
    let _ = write!(json, ",{},{}]", ir.part, ir.idx);
  }

  json.push_str("],\"inits\":[");
  for (i, (a, b, ir)) in inits.iter().enumerate() {
    if i > 0 {
      json.push(',');
    }
    json.push('[');
    push_str(&mut json, a);
    json.push(',');
    push_str(&mut json, b);
    let _ = write!(json, ",{},{}]", ir.part, ir.idx);
  }

  json.push_str("],\"decls\":[");
  let mut decl_names = Vec::with_capacity(decls.len());
  for (i, d) in decls.iter().enumerate() {
    if i > 0 {
      json.push(',');
    }
    decl_names.push(d.name.clone());
    json.push_str("{\"name\":");
    push_str(&mut json, &d.name);
    json.push_str(",\"kind\":");
    push_str(&mut json, d.kind);
    let _ = write!(json, ",\"obj\":[{},{}]", d.obj.part, d.obj.idx);
    json.push_str(",\"params\":[");
    for (pi, (vn, borrow, ty_s)) in d.params.iter().enumerate() {
      if pi > 0 {
        json.push(',');
      }
      json.push('[');
      push_str(&mut json, vn);
      let _ = write!(json, ",{borrow},");
      push_str(&mut json, ty_s);
      json.push(']');
    }
    json.push_str("],\"retTy\":");
    push_str(&mut json, &d.ret_ty);
    json.push_str(",\"sorryDep\":");
    match &d.sorry_dep {
      Some(s) => push_str(&mut json, s),
      None => json.push_str("null"),
    }
    json.push_str(",\"externs\":[");
    for (ei, (bk, desc)) in d.externs.iter().enumerate() {
      if ei > 0 {
        json.push(',');
      }
      json.push('[');
      push_str(&mut json, bk);
      json.push(',');
      push_str(&mut json, desc);
      json.push(']');
    }
    json.push_str("],\"callees\":[");
    for (ci, c) in d.callees.iter().enumerate() {
      if ci > 0 {
        json.push(',');
      }
      push_str(&mut json, c);
    }
    json.push_str("],\"ops\":[");
    for (oi, op) in d.ops.iter().enumerate() {
      if oi > 0 {
        json.push(',');
      }
      let (op_p, op_idx) = match op.obj {
        Some(r) => (r.part as i64, r.idx as i64),
        None => (-1, -1),
      };
      let _ = write!(json, "[{},{op_p},{op_idx},", op.indent);
      push_str(&mut json, op.kind);
      json.push(',');
      tok_list_json(&mut json, &op.toks);
      json.push(']');
    }
    json.push_str("]}");
  }
  json.push_str("]}");

  let dump_path = out_dir.join("data/ir").join(format!("{mod_name}.js"));
  let key = format!("ir:{mod_name}");
  write_ltv_js(&dump_path, &key, &json)?;

  Ok(Some(IrExtractSummary {
    decl_names,
    total_bytes,
    ir_in_olean,
  }))
}
