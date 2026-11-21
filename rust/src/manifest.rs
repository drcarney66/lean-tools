//! Manifest and cross-viewer owner map merger (`data/manifest.js`, `data/owners.js`).

use std::collections::BTreeMap;
use std::path::Path;

use crate::json::{JsonVal, read_ltv_js_json, write_ltv_js};

#[derive(Clone)]
pub struct ModuleMeta {
  pub module: String,
  pub lib: String,
  pub src: String,
  pub total: u64,
  pub shown: u64,
  pub imports: Vec<String>,
  pub closure: Vec<(String, u64, u64)>,
  pub has_mod: bool,
  pub olean_bytes: Option<u64>,
  pub olean_parts: u64,
  pub ir_bytes: Option<u64>,
  pub ir_in_olean: bool,
  pub ir_decls: u64,
  pub ndjson_name: Option<String>,
}

#[derive(Clone)]
pub struct NdjsonMeta {
  pub name: String,
  pub source: String,
  pub total_bytes: u64,
  pub total_lines: u64,
  pub num_decls: u64,
  pub num_exprs: u64,
  pub lean_version: String,
  pub format_version: String,
}

pub struct SiteManifest {
  pub modules: BTreeMap<String, ModuleMeta>,
  pub core_roots: Vec<String>,
  pub core_mods: Vec<String>,
  pub ndjsons: BTreeMap<String, NdjsonMeta>,
  pub const_owners: BTreeMap<String, String>,
  pub ir_owners: BTreeMap<String, String>,
  pub ndjson_names: BTreeMap<String, String>,
}

impl SiteManifest {
  pub fn new() -> Self {
    Self {
      modules: BTreeMap::new(),
      core_roots: Vec::new(),
      core_mods: Vec::new(),
      ndjsons: BTreeMap::new(),
      const_owners: BTreeMap::new(),
      ir_owners: BTreeMap::new(),
      ndjson_names: BTreeMap::new(),
    }
  }

  pub fn load_existing(out_dir: &Path) -> Self {
    let mut m = Self::new();
    let man_path = out_dir.join("data/manifest.js");
    if man_path.exists()
      && let Ok(val) = read_ltv_js_json(&man_path)
    {
      if let Some(arr) = val.get("coreRoots").and_then(JsonVal::as_arr) {
        m.core_roots = arr.iter().filter_map(JsonVal::as_str).map(str::to_string).collect();
      }
      if let Some(arr) = val.get("coreMods").and_then(JsonVal::as_arr) {
        m.core_mods = arr.iter().filter_map(JsonVal::as_str).map(str::to_string).collect();
      }
      if let Some(mods) = val.get("modules").and_then(JsonVal::as_arr) {
        for item in mods {
          let Some(module) = item.get("module").and_then(JsonVal::as_str).map(str::to_string) else {
            continue;
          };
          let lib = item.get("lib").and_then(JsonVal::as_str).unwrap_or("project").to_string();
          let src = item.get("src").and_then(JsonVal::as_str).unwrap_or("").to_string();
          let total = item.get("total").and_then(JsonVal::as_u64).unwrap_or(0);
          let shown = item.get("shown").and_then(JsonVal::as_u64).unwrap_or(0);
          let imports = item
            .get("imports")
            .and_then(JsonVal::as_arr)
            .map(|a| a.iter().filter_map(JsonVal::as_str).map(str::to_string).collect())
            .unwrap_or_default();
          let closure = item
            .get("closure")
            .and_then(JsonVal::as_arr)
            .map(|a| {
              a.iter()
                .filter_map(|row| {
                  let r = row.as_arr()?;
                  Some((
                    r.first()?.as_str()?.to_string(),
                    r.get(1)?.as_u64()?,
                    r.get(2)?.as_u64()?,
                  ))
                })
                .collect()
            })
            .unwrap_or_default();
          m.modules.insert(
            module.clone(),
            ModuleMeta {
              module,
              lib,
              src,
              total,
              shown,
              imports,
              closure,
              has_mod: item.get("hasMod").and_then(JsonVal::as_bool).unwrap_or(false),
              olean_bytes: item.get("oleanBytes").and_then(JsonVal::as_u64),
              olean_parts: item.get("oleanParts").and_then(JsonVal::as_u64).unwrap_or(0),
              ir_bytes: item.get("irBytes").and_then(JsonVal::as_u64),
              ir_in_olean: item.get("irInOlean").and_then(JsonVal::as_bool).unwrap_or(false),
              ir_decls: item.get("irDecls").and_then(JsonVal::as_u64).unwrap_or(0),
              ndjson_name: item.get("ndjson").and_then(JsonVal::as_str).map(str::to_string),
            },
          );
        }
      }
      if let Some(nds) = val.get("ndjsons").and_then(JsonVal::as_arr) {
        for item in nds {
          let Some(name) = item.get("name").and_then(JsonVal::as_str).map(str::to_string) else {
            continue;
          };
          m.ndjsons.insert(
            name.clone(),
            NdjsonMeta {
              name,
              source: item.get("source").and_then(JsonVal::as_str).unwrap_or("").to_string(),
              total_bytes: item.get("totalBytes").and_then(JsonVal::as_u64).unwrap_or(0),
              total_lines: item.get("totalLines").and_then(JsonVal::as_u64).unwrap_or(0),
              num_decls: item.get("numDecls").and_then(JsonVal::as_u64).unwrap_or(0),
              num_exprs: item.get("numExprs").and_then(JsonVal::as_u64).unwrap_or(0),
              lean_version: item.get("leanVersion").and_then(JsonVal::as_str).unwrap_or("").to_string(),
              format_version: item
                .get("formatVersion")
                .and_then(JsonVal::as_str)
                .unwrap_or("")
                .to_string(),
            },
          );
        }
      }
    }

    let own_path = out_dir.join("data/owners.js");
    if own_path.exists()
      && let Ok(val) = read_ltv_js_json(&own_path)
    {
      if let Some(pairs) = val.get("consts").and_then(JsonVal::as_obj) {
        for (k, v) in pairs {
          if let Some(s) = v.as_str() {
            m.const_owners.insert(k.clone(), s.to_string());
          }
        }
      }
      if let Some(pairs) = val.get("ir").and_then(JsonVal::as_obj) {
        for (k, v) in pairs {
          if let Some(s) = v.as_str() {
            m.ir_owners.insert(k.clone(), s.to_string());
          }
        }
      }
      if let Some(pairs) = val.get("ndjson").and_then(JsonVal::as_obj) {
        for (k, v) in pairs {
          if let Some(s) = v.as_str() {
            m.ndjson_names.insert(k.clone(), s.to_string());
          }
        }
      }
    }
    m
  }

  pub fn ensure_module(&mut self, mod_name: &str, lib: &str) -> &mut ModuleMeta {
    let entry = self.modules.entry(mod_name.to_string()).or_insert_with(|| ModuleMeta {
      module: mod_name.to_string(),
      lib: lib.to_string(),
      src: String::new(),
      total: 0,
      shown: 0,
      imports: Vec::new(),
      closure: Vec::new(),
      has_mod: false,
      olean_bytes: None,
      olean_parts: 0,
      ir_bytes: None,
      ir_in_olean: false,
      ir_decls: 0,
      ndjson_name: None,
    });
    if (entry.lib == "core" && lib != "core") || (!lib.is_empty() && entry.lib.is_empty()) {
      entry.lib = lib.to_string();
    }
    entry
  }

  pub fn write(&self, out_dir: &Path) -> Result<(), String> {
    let mut mod_arr = Vec::with_capacity(self.modules.len());
    for m in self.modules.values() {
      let imports_val = JsonVal::Arr(m.imports.iter().cloned().map(JsonVal::Str).collect());
      let closure_val = JsonVal::Arr(
        m.closure
          .iter()
          .map(|(r, nm, nc)| {
            JsonVal::Arr(vec![
              JsonVal::Str(r.clone()),
              JsonVal::UInt(*nm),
              JsonVal::UInt(*nc),
            ])
          })
          .collect(),
      );
      mod_arr.push(JsonVal::Obj(vec![
        ("module".to_string(), JsonVal::Str(m.module.clone())),
        ("lib".to_string(), JsonVal::Str(m.lib.clone())),
        ("src".to_string(), JsonVal::Str(m.src.clone())),
        ("total".to_string(), JsonVal::UInt(m.total)),
        ("shown".to_string(), JsonVal::UInt(m.shown)),
        ("imports".to_string(), imports_val),
        ("closure".to_string(), closure_val),
        ("hasMod".to_string(), JsonVal::Bool(m.has_mod)),
        (
          "oleanBytes".to_string(),
          m.olean_bytes.map_or(JsonVal::Null, JsonVal::UInt),
        ),
        ("oleanParts".to_string(), JsonVal::UInt(m.olean_parts)),
        (
          "irBytes".to_string(),
          m.ir_bytes.map_or(JsonVal::Null, JsonVal::UInt),
        ),
        ("irInOlean".to_string(), JsonVal::Bool(m.ir_in_olean)),
        ("irDecls".to_string(), JsonVal::UInt(m.ir_decls)),
        (
          "ndjson".to_string(),
          m.ndjson_name
            .as_ref()
            .map_or(JsonVal::Null, |s| JsonVal::Str(s.clone())),
        ),
      ]));
    }

    let nd_arr: Vec<JsonVal> = self
      .ndjsons
      .values()
      .map(|n| {
        JsonVal::Obj(vec![
          ("name".to_string(), JsonVal::Str(n.name.clone())),
          ("source".to_string(), JsonVal::Str(n.source.clone())),
          ("totalBytes".to_string(), JsonVal::UInt(n.total_bytes)),
          ("totalLines".to_string(), JsonVal::UInt(n.total_lines)),
          ("numDecls".to_string(), JsonVal::UInt(n.num_decls)),
          ("numExprs".to_string(), JsonVal::UInt(n.num_exprs)),
          ("leanVersion".to_string(), JsonVal::Str(n.lean_version.clone())),
          ("formatVersion".to_string(), JsonVal::Str(n.format_version.clone())),
        ])
      })
      .collect();

    let manifest_val = JsonVal::Obj(vec![
      ("fmt".to_string(), JsonVal::UInt(1)),
      ("modules".to_string(), JsonVal::Arr(mod_arr)),
      (
        "coreRoots".to_string(),
        JsonVal::Arr(self.core_roots.iter().cloned().map(JsonVal::Str).collect()),
      ),
      (
        "coreMods".to_string(),
        JsonVal::Arr(self.core_mods.iter().cloned().map(JsonVal::Str).collect()),
      ),
      ("ndjsons".to_string(), JsonVal::Arr(nd_arr)),
    ]);
    write_ltv_js(
      &out_dir.join("data/manifest.js"),
      "manifest",
      &manifest_val.to_compact_string(),
    )?;

    let owners_val = JsonVal::Obj(vec![
      (
        "consts".to_string(),
        JsonVal::Obj(
          self
            .const_owners
            .iter()
            .map(|(k, v)| (k.clone(), JsonVal::Str(v.clone())))
            .collect(),
        ),
      ),
      (
        "ir".to_string(),
        JsonVal::Obj(
          self
            .ir_owners
            .iter()
            .map(|(k, v)| (k.clone(), JsonVal::Str(v.clone())))
            .collect(),
        ),
      ),
      (
        "ndjson".to_string(),
        JsonVal::Obj(
          self
            .ndjson_names
            .iter()
            .map(|(k, v)| (k.clone(), JsonVal::Str(v.clone())))
            .collect(),
        ),
      ),
    ]);
    write_ltv_js(
      &out_dir.join("data/owners.js"),
      "owners",
      &owners_val.to_compact_string(),
    )?;
    Ok(())
  }
}
