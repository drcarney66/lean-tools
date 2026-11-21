//! Unified CLI for extracting and inspecting Lean 4 `.olean`, `.ir`, and `.ndjson` artifacts.

mod base64;
mod ir_sem;
mod json;
mod manifest;
mod ndjson;
mod olean_sem;
mod region;

use std::collections::{BTreeMap, HashSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use crate::json::{JsonVal, parse_json};
use crate::manifest::{NdjsonMeta, SiteManifest};

const VIEWER_FILES: &[&str] = &[
  "common.css",
  "common.js",
  "index.html",
  "index.js",
  "module.html",
  "module.js",
  "olean-bytes.html",
  "olean-bytes.js",
  "ir-bytes.html",
  "ir-bytes.js",
  "ndjson.html",
  "ndjson.js",
];

enum Mode {
  View,
  Olean,
  Ir,
  Ndjson,
}

struct Cli {
  mode: Mode,
  out_dir: PathBuf,
  viewer_dir: Option<PathBuf>,
  project_lake: Option<PathBuf>,
  no_project: bool,
  external_lakes: Vec<PathBuf>,
  lib_dirs: Vec<PathBuf>,
  import_libs: Vec<String>,
  core_roots: Option<Vec<String>>,
  core_mods: Option<Vec<String>>,
  no_core: bool,
  export_ndjson: bool,
  clean: bool,
  targets: Vec<String>,
}

fn usage() -> &'static str {
  "usage:
  lean-tools view   --out DIR [OPTIONS] [TARGETS...]
  lean-tools olean  --out DIR [OPTIONS] <FILE.olean | MODULE>...
  lean-tools ir     --out DIR [OPTIONS] <FILE.ir | MODULE>...
  lean-tools ndjson --out DIR [OPTIONS] <FILE.ndjson>...

options:
  --out DIR               Output site directory (default: build/views)
  --viewer-dir DIR        Override static viewer assets directory
  --project-lake DIR      Operating Lake project root (default: cwd if lakefile exists)
  --no-project            Do not auto-discover operating project modules
  --lake DIR              Add external Lake project (.lake/build/lib/lean + source maps)
  -L, --lib-dir DIR       Add external compiled .olean/.ir library root directory
  --import-lib SPEC       Import external library or module prefix (e.g. LeanRt, Calc.Fuel)
  --core-roots R1,R2,...  Core namespace roots for semantic closure
  --core-mods M1,M2,...   Whole core modules for semantic closure
  --no-core               Skip core Init closure extraction
  --export-ndjson         Also export modules via leanexport and build .ndjson dumps
  --clean                 Remove existing outdir/data before building"
}

fn parse_cli(args: &[String]) -> Result<Cli, String> {
  if args.is_empty() || args[0] == "-h" || args[0] == "--help" {
    return Err(usage().to_string());
  }
  let mode = match args[0].as_str() {
    "view" => Mode::View,
    "olean" => Mode::Olean,
    "ir" => Mode::Ir,
    "ndjson" => Mode::Ndjson,
    other => return Err(format!("unknown subcommand '{other}'\n\n{}", usage())),
  };
  let mut out_dir = PathBuf::from("build/views");
  let mut viewer_dir = None;
  let mut project_lake = None;
  let mut no_project = false;
  let mut external_lakes = Vec::new();
  let mut lib_dirs = Vec::new();
  let mut import_libs = Vec::new();
  let mut core_roots: Option<Vec<String>> = None;
  let mut core_mods: Option<Vec<String>> = None;
  let mut no_core = false;
  let mut export_ndjson = false;
  let mut clean = false;
  let mut targets = Vec::new();

  let mut i = 1;
  while i < args.len() {
    match args[i].as_str() {
      "-h" | "--help" => return Err(usage().to_string()),
      "--out" => {
        i += 1;
        out_dir = PathBuf::from(args.get(i).ok_or("--out requires a directory")?);
      }
      "--viewer-dir" => {
        i += 1;
        viewer_dir = Some(PathBuf::from(args.get(i).ok_or("--viewer-dir requires a directory")?));
      }
      "--project-lake" => {
        i += 1;
        project_lake = Some(PathBuf::from(args.get(i).ok_or("--project-lake requires a directory")?));
      }
      "--no-project" => no_project = true,
      "--lake" => {
        i += 1;
        external_lakes.push(PathBuf::from(args.get(i).ok_or("--lake requires a directory")?));
      }
      "-L" | "--lib-dir" => {
        i += 1;
        lib_dirs.push(PathBuf::from(args.get(i).ok_or("--lib-dir requires a directory")?));
      }
      "--import-lib" => {
        i += 1;
        import_libs.push(args.get(i).ok_or("--import-lib requires a module/library name")?.clone());
      }
      "--core-roots" => {
        i += 1;
        let s = args.get(i).ok_or("--core-roots requires a comma list")?;
        core_roots = Some(
          s.split(',')
            .map(str::trim)
            .filter(|x| !x.is_empty())
            .map(str::to_string)
            .collect(),
        );
      }
      "--core-mods" => {
        i += 1;
        let s = args.get(i).ok_or("--core-mods requires a comma list")?;
        core_mods = Some(
          s.split(',')
            .map(str::trim)
            .filter(|x| !x.is_empty())
            .map(str::to_string)
            .collect(),
        );
      }
      "--no-core" => no_core = true,
      "--export-ndjson" => export_ndjson = true,
      "--clean" => clean = true,
      flag if flag.starts_with('-') => {
        return Err(format!("unknown flag: {flag}\n\n{}", usage()));
      }
      pos => targets.push(pos.to_string()),
    }
    i += 1;
  }

  Ok(Cli {
    mode,
    out_dir,
    viewer_dir,
    project_lake,
    no_project,
    external_lakes,
    lib_dirs,
    import_libs,
    core_roots,
    core_mods,
    no_core,
    export_ndjson,
    clean,
    targets,
  })
}

fn is_lake_dir(dir: &Path) -> bool {
  dir.join("lakefile.toml").exists() || dir.join("lakefile.lean").exists()
}

fn resolve_lake_root(dir: &Path) -> PathBuf {
  let abs = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
  if is_lake_dir(&abs) {
    abs
  } else if is_lake_dir(&abs.join("lean")) {
    abs.join("lean")
  } else {
    abs
  }
}

fn collect_lake_workspace(
  lake_root: &Path,
  lib_dirs: &mut Vec<PathBuf>,
  src_maps: &mut Vec<(String, PathBuf)>,
) {
  let build_lib = lake_root.join(".lake/build/lib/lean");
  if build_lib.is_dir() && !lib_dirs.contains(&build_lib) {
    lib_dirs.push(build_lib);
  }
  let build_ir = lake_root.join(".lake/build/ir");
  if build_ir.is_dir() && !lib_dirs.contains(&build_ir) {
    lib_dirs.push(build_ir);
  }
  let (libs, _exes) = parse_lakefile_targets(lake_root);
  for (lib_name, src_dir) in libs {
    let dir = if src_dir.is_empty() || src_dir == "." {
      lake_root.to_path_buf()
    } else {
      lake_root.join(&src_dir)
    };
    if dir.is_dir() {
      src_maps.push((lib_name, dir));
    }
  }
  if let Ok(entries) = fs::read_dir(lake_root) {
    for ent in entries.flatten() {
      let path = ent.path();
      let name = ent.file_name().to_string_lossy().to_string();
      if name.starts_with('.') {
        continue;
      }
      if path.is_dir() {
        src_maps.push((name, lake_root.to_path_buf()));
      } else if let Some(stem) = name.strip_suffix(".lean")
        && path.is_file()
      {
        src_maps.push((stem.to_string(), lake_root.to_path_buf()));
      }
    }
  }
  let pkgs_dir = lake_root.join(".lake/packages");
  if let Ok(pkgs) = fs::read_dir(&pkgs_dir) {
    for pkg in pkgs.flatten() {
      let pkg_root = pkg.path();
      if !pkg_root.is_dir() {
        continue;
      }
      let pkg_lib = pkg_root.join(".lake/build/lib/lean");
      if pkg_lib.is_dir() && !lib_dirs.contains(&pkg_lib) {
        lib_dirs.push(pkg_lib);
      }
      if let Ok(entries) = fs::read_dir(&pkg_root) {
        for ent in entries.flatten() {
          let name = ent.file_name().to_string_lossy().to_string();
          if !name.starts_with('.') && ent.path().is_dir() {
            src_maps.push((name, pkg_root.clone()));
          }
        }
      }
    }
  }
}

fn lean_sysroot_libdir(repo_root: &Path, project_lake: Option<&Path>) -> Option<PathBuf> {
  if let Ok(sr) = env::var("LEAN_SYSROOT")
    && !sr.is_empty()
  {
    let libdir = PathBuf::from(&sr).join("lib/lean");
    if libdir.is_dir() {
      return Some(libdir);
    }
  }
  let lean_bin = find_tool_bin("lean", repo_root, project_lake)?;
  let out = Command::new(lean_bin).arg("--print-libdir").output().ok()?;
  if !out.status.success() {
    return None;
  }
  let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
  if s.is_empty() {
    None
  } else {
    Some(PathBuf::from(s))
  }
}

fn walk_oleans_under(root: &Path, dir: &Path, out: &mut Vec<String>) {
  let Ok(entries) = fs::read_dir(dir) else {
    return;
  };
  for ent in entries.flatten() {
    let p = ent.path();
    if p.is_dir() {
      walk_oleans_under(root, &p, out);
    } else if let Some(fname) = p.file_name().and_then(|n| n.to_str())
      && fname.ends_with(".olean")
      && let Ok(rel) = p.strip_prefix(root)
    {
      let rel_s = rel.to_string_lossy();
      let mod_name = rel_s.strip_suffix(".olean").unwrap_or(&rel_s).replace(['/', '\\'], ".");
      out.push(mod_name);
    }
  }
}

fn walk_irs_under(root: &Path, dir: &Path, out: &mut Vec<String>) {
  let Ok(entries) = fs::read_dir(dir) else {
    return;
  };
  for ent in entries.flatten() {
    let p = ent.path();
    if p.is_dir() {
      walk_irs_under(root, &p, out);
    } else if let Some(fname) = p.file_name().and_then(|n| n.to_str())
      && fname.ends_with(".ir")
      && let Ok(rel) = p.strip_prefix(root)
    {
      let rel_s = rel.to_string_lossy();
      let mod_name = rel_s.strip_suffix(".ir").unwrap_or(&rel_s).replace(['/', '\\'], ".");
      out.push(mod_name);
    }
  }
}

fn parse_lakefile_targets(lake_root: &Path) -> (Vec<(String, String)>, Vec<String>) {
  let mut libs: Vec<(String, String)> = Vec::new();
  let mut exes = Vec::new();
  let Ok(toml) = fs::read_to_string(lake_root.join("lakefile.toml")) else {
    return (libs, exes);
  };
  #[derive(Clone, Copy, PartialEq, Eq)]
  enum Sec {
    Top,
    Lib,
    Exe,
    Other,
  }
  let mut sec = Sec::Top;
  let mut default_src_dir = ".".to_string();
  let mut cur_lib_name: Option<String> = None;
  let mut cur_lib_src_dir: Option<String> = None;
  let flush_lib = |libs: &mut Vec<(String, String)>,
                   name: &mut Option<String>,
                   src_dir: &mut Option<String>,
                   default_dir: &str| {
    let dir = src_dir.take().unwrap_or_else(|| default_dir.to_string());
    if let Some(n) = name.take() {
      libs.push((n, dir));
    }
  };
  for line in toml.lines() {
    let t = line.trim();
    if t.is_empty() || t.starts_with('#') {
      continue;
    }
    if t.starts_with('[') {
      if sec == Sec::Lib {
        flush_lib(&mut libs, &mut cur_lib_name, &mut cur_lib_src_dir, &default_src_dir);
      }
      sec = if t == "[[lean_lib]]" {
        Sec::Lib
      } else if t == "[[lean_exe]]" {
        Sec::Exe
      } else {
        Sec::Other
      };
      continue;
    }
    let extract_quoted = |key: &str| -> Option<String> {
      let rest = t.strip_prefix(key)?.trim_start();
      let rest = rest.strip_prefix('=')?.trim_start();
      let rest = rest.strip_prefix('"')?;
      let end = rest.find('"')?;
      Some(rest[..end].to_string())
    };
    match sec {
      Sec::Top => {
        if let Some(dir) = extract_quoted("srcDir") {
          default_src_dir = dir;
        }
      }
      Sec::Lib => {
        if let Some(name) = extract_quoted("name") {
          cur_lib_name = Some(name);
        } else if let Some(dir) = extract_quoted("srcDir") {
          cur_lib_src_dir = Some(dir);
        }
      }
      Sec::Exe => {
        if let Some(root) = extract_quoted("root") {
          exes.push(root);
        }
      }
      Sec::Other => {}
    }
  }
  if sec == Sec::Lib {
    flush_lib(&mut libs, &mut cur_lib_name, &mut cur_lib_src_dir, &default_src_dir);
  }
  (libs, exes)
}

fn discover_project_modules(lake_root: &Path) -> Vec<String> {
  let build_lib = lake_root.join(".lake/build/lib/lean");
  let mut mods = Vec::new();
  walk_oleans_under(&build_lib, &build_lib, &mut mods);
  let (libs, exes) = parse_lakefile_targets(lake_root);
  if !libs.is_empty() {
    mods.retain(|m| libs.iter().any(|(l, _)| m == l || m.starts_with(&format!("{l}."))));
  }
  if !exes.is_empty() {
    mods.retain(|m| !exes.iter().any(|e| m == e || m.starts_with(&format!("{e}."))));
  }
  mods.sort();
  mods.dedup();
  mods
}

fn resolve_import_spec(spec: &str, search_dirs: &[PathBuf]) -> Vec<String> {
  let rel = spec.replace('.', "/");
  let mut found = Vec::new();
  for dir in search_dirs {
    let file = dir.join(format!("{rel}.olean"));
    let sub = dir.join(&rel);
    let mut matched_here = false;
    if file.is_file() {
      found.push(spec.to_string());
      matched_here = true;
    }
    if sub.is_dir() {
      let mut sub_mods = Vec::new();
      walk_oleans_under(dir, &sub, &mut sub_mods);
      if !sub_mods.is_empty() {
        found.extend(sub_mods);
        matched_here = true;
      }
    }
    if matched_here {
      break;
    }
  }
  found.sort();
  found.dedup();
  found
}

fn find_module_file(mod_name: &str, ext: &str, search_dirs: &[PathBuf]) -> Option<PathBuf> {
  let rel = format!("{}.{ext}", mod_name.replace('.', "/"));
  for dir in search_dirs {
    let cand = dir.join(&rel);
    if cand.is_file() {
      return Some(cand);
    }
  }
  None
}

fn infer_mod_from_path(path: &Path, ext: &str) -> String {
  let abs = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
  let s = abs.to_string_lossy();
  for marker in ["/lib/lean/", "\\lib\\lean\\", "/build/ir/", "\\build\\ir\\"] {
    if let Some(pos) = s.rfind(marker) {
      let rest = &s[pos + marker.len()..];
      if let Some(stripped) = rest.strip_suffix(ext) {
        return stripped.replace(['/', '\\'], ".");
      }
    }
  }
  path
    .file_name()
    .and_then(|n| n.to_str())
    .and_then(|n| n.strip_suffix(ext))
    .unwrap_or("module")
    .to_string()
}

fn find_repo_root(project_lake: Option<&Path>) -> PathBuf {
  if let Some(p) = project_lake
    && p.join("viewer").is_dir()
  {
    return p.to_path_buf();
  }
  if let Ok(cwd) = env::current_dir()
    && cwd.join("viewer").is_dir()
  {
    return cwd;
  }
  if let Ok(exe) = env::current_exe() {
    for anc in exe.ancestors() {
      if anc.join("viewer").is_dir() {
        return anc.to_path_buf();
      }
    }
  }
  PathBuf::from(".")
}

fn find_tool_bin(name: &str, repo_root: &Path, project_lake: Option<&Path>) -> Option<PathBuf> {
  let mut candidates = Vec::new();
  if let Ok(bin_dir) = env::var("LEAN_TOOLS_BIN_DIR")
    && !bin_dir.is_empty()
  {
    candidates.push(PathBuf::from(bin_dir).join(name));
  }
  if let Ok(exe) = env::current_exe() {
    if let Some(dir) = exe.parent() {
      candidates.push(dir.join(name));
    }
    if let Ok(canon) = fs::canonicalize(&exe)
      && let Some(dir) = canon.parent()
    {
      candidates.push(dir.join(name));
    }
  }
  if let Some(p) = project_lake {
    candidates.push(p.join(".lake/build/bin").join(name));
  }
  candidates.push(repo_root.join(".lake/build/bin").join(name));
  if let Ok(cwd) = env::current_dir() {
    candidates.push(cwd.join(".lake/build/bin").join(name));
  }
  for c in candidates {
    if c.is_file() {
      return Some(c);
    }
  }
  Some(PathBuf::from(name))
}

fn find_viewer_dir(cli_viewer_dir: Option<&Path>, repo_root: &Path) -> Result<PathBuf, String> {
  if let Some(d) = cli_viewer_dir {
    if d.is_dir() {
      return Ok(d.to_path_buf());
    }
    return Err(format!("--viewer-dir directory not found: {}", d.display()));
  }
  if let Ok(d) = env::var("LEAN_TOOLS_VIEWER_DIR")
    && !d.is_empty()
  {
    let p = PathBuf::from(d);
    if p.is_dir() {
      return Ok(p);
    }
  }
  if let Ok(exe) = env::current_exe() {
    let canon = fs::canonicalize(&exe).ok();
    for start in [Some(exe), canon].into_iter().flatten() {
      for anc in start.ancestors() {
        let share_v = anc.join("share/lean-tools/viewer");
        if share_v.is_dir() {
          return Ok(share_v);
        }
        let repo_v = anc.join("viewer");
        if repo_v.is_dir() {
          return Ok(repo_v);
        }
      }
    }
  }
  let repo_v = repo_root.join("viewer");
  if repo_v.is_dir() {
    return Ok(repo_v);
  }
  Err(format!(
    "viewer assets directory not found (checked --viewer-dir, LEAN_TOOLS_VIEWER_DIR, exe ancestors, and {})",
    repo_v.display()
  ))
}

fn copy_viewer_assets(viewer_dir: &Path, out_dir: &Path) -> Result<(), String> {
  if !viewer_dir.is_dir() {
    return Err(format!("viewer assets directory not found: {}", viewer_dir.display()));
  }
  fs::create_dir_all(out_dir).map_err(|e| format!("{}: {e}", out_dir.display()))?;
  for fname in VIEWER_FILES {
    let src = viewer_dir.join(fname);
    let dst = out_dir.join(fname);
    let bytes = fs::read(&src).map_err(|e| format!("read {}: {e}", src.display()))?;
    if dst.exists() {
      let _ = fs::remove_file(&dst);
    }
    fs::write(&dst, bytes).map_err(|e| format!("write {}: {e}", dst.display()))?;
  }
  Ok(())
}

fn process_olean_parts(
  out_dir: &Path,
  mod_name: &str,
  lib_label: &str,
  base_olean: &Path,
  manifest: &mut SiteManifest,
) -> Result<(), String> {
  let serv = PathBuf::from(format!("{}.server", base_olean.display()));
  let priv_p = PathBuf::from(format!("{}.private", base_olean.display()));
  let mut owned_paths: Vec<(&str, PathBuf)> = vec![("olean", base_olean.to_path_buf())];
  if serv.is_file() {
    owned_paths.push(("server", serv));
  }
  if priv_p.is_file() {
    owned_paths.push(("private", priv_p));
  }
  let refs: Vec<(&str, &Path)> = owned_paths.iter().map(|(k, p)| (*k, p.as_path())).collect();
  let sum = olean_sem::write_olean_dump(out_dir, mod_name, lib_label, &refs)?;
  {
    let m = manifest.ensure_module(mod_name, lib_label);
    m.olean_bytes = Some(sum.total_bytes as u64);
    m.olean_parts = sum.part_count as u64;
    if m.imports.is_empty() {
      m.imports = sum.imports;
    }
    if m.total == 0 {
      m.total = sum.consts.len() as u64;
    }
  }
  for (cname, _) in sum.consts {
    manifest
      .const_owners
      .entry(cname)
      .or_insert_with(|| mod_name.to_string());
  }
  Ok(())
}

fn process_ir_for_module(
  out_dir: &Path,
  mod_name: &str,
  lib_label: &str,
  ir_path: Option<&Path>,
  olean_path: Option<&Path>,
  manifest: &mut SiteManifest,
) -> Result<(), String> {
  let result = if let Some(ir_p) = ir_path {
    let sig_p = PathBuf::from(format!("{}.sig", ir_p.display()));
    let mut specs: Vec<(&str, PathBuf)> = Vec::new();
    if sig_p.is_file() {
      specs.push(("sig", sig_p));
    }
    specs.push(("ir", ir_p.to_path_buf()));
    let refs: Vec<(&str, &Path)> = specs.iter().map(|(k, p)| (*k, p.as_path())).collect();
    ir_sem::write_ir_dump(out_dir, mod_name, lib_label, &refs, false)?
  } else if let Some(ol_p) = olean_path {
    let serv = PathBuf::from(format!("{}.server", ol_p.display()));
    let priv_p = PathBuf::from(format!("{}.private", ol_p.display()));
    let mut specs: Vec<(&str, PathBuf)> = vec![("olean", ol_p.to_path_buf())];
    if serv.is_file() {
      specs.push(("server", serv));
    }
    if priv_p.is_file() {
      specs.push(("private", priv_p));
    }
    let refs: Vec<(&str, &Path)> = specs.iter().map(|(k, p)| (*k, p.as_path())).collect();
    ir_sem::write_ir_dump(out_dir, mod_name, lib_label, &refs, true)?
  } else {
    None
  };

  if let Some(sum) = result {
    let m = manifest.ensure_module(mod_name, lib_label);
    m.ir_bytes = Some(sum.total_bytes as u64);
    m.ir_in_olean = sum.ir_in_olean;
    m.ir_decls = sum.decl_names.len() as u64;
    for dname in sum.decl_names {
      manifest.ir_owners.insert(dname, mod_name.to_string());
    }
  }
  Ok(())
}

fn find_leanexport_bin(repo_root: &Path, project_lake: Option<&Path>) -> PathBuf {
  if let Ok(sr) = env::var("LEAN_SYSROOT")
    && !sr.is_empty()
  {
    let cand = PathBuf::from(sr).join("bin/leanexport");
    if cand.is_file() {
      return cand;
    }
  }
  if let Ok(path_os) = env::var("PATH") {
    for bin_name in ["leanexport", "lean4export"] {
      for dir in env::split_paths(&path_os) {
        let cand = dir.join(bin_name);
        if cand.is_file() {
          return cand;
        }
      }
    }
  }
  find_tool_bin("leanexport", repo_root, project_lake)
    .unwrap_or_else(|| PathBuf::from("leanexport"))
}

fn run_export_ndjson_for_mod(
  out_dir: &Path,
  mod_name: &str,
  repo_root: &Path,
  project_lake: Option<&Path>,
  lean_path_env: &str,
  manifest: &mut SiteManifest,
) -> Result<(), String> {
  let Some(export_names_bin) = find_tool_bin("export-names", repo_root, project_lake) else {
    return Err("export-names binary not found".to_string());
  };
  let names_out = Command::new(&export_names_bin)
    .arg(mod_name)
    .env("LEAN_PATH", lean_path_env)
    .output()
    .map_err(|e| format!("{}: {e}", export_names_bin.display()))?;
  if !names_out.status.success() {
    return Err(format!(
      "export-names {mod_name} failed: {}",
      String::from_utf8_lossy(&names_out.stderr)
    ));
  }
  let names_str = String::from_utf8_lossy(&names_out.stdout);
  let names: Vec<&str> = names_str.lines().filter(|l| !l.is_empty()).collect();
  if names.is_empty() {
    return Ok(());
  }

  let export_dir = out_dir.join("exports");
  fs::create_dir_all(&export_dir).map_err(|e| format!("{}: {e}", export_dir.display()))?;
  let ndjson_path = export_dir.join(format!("{mod_name}.ndjson"));

  let leanexport_bin = find_leanexport_bin(repo_root, project_lake);
  let mut cmd = Command::new(leanexport_bin);
  cmd.arg(mod_name).env("LEAN_PATH", lean_path_env);
  if !names.is_empty() {
    cmd.arg("--").args(&names);
  }
  let exp_out = cmd
    .output()
    .map_err(|e| format!("leanexport {mod_name}: {e}"))?;
  if !exp_out.status.success() {
    return Err(format!(
      "leanexport {mod_name} failed: {}",
      String::from_utf8_lossy(&exp_out.stderr)
    ));
  }
  fs::write(&ndjson_path, &exp_out.stdout)
    .map_err(|e| format!("{}: {e}", ndjson_path.display()))?;

  process_ndjson_file(out_dir, mod_name, &ndjson_path, manifest)?;
  if let Some(m) = manifest.modules.get_mut(mod_name) {
    m.ndjson_name = Some(mod_name.to_string());
  }
  Ok(())
}

fn process_ndjson_file(
  out_dir: &Path,
  export_name: &str,
  ndjson_path: &Path,
  manifest: &mut SiteManifest,
) -> Result<(), String> {
  let sum = ndjson::write_ndjson_dump(out_dir, export_name, ndjson_path)?;
  let nd_js = out_dir.join("data/ndjson").join(format!("{export_name}.js"));
  if let Ok(val) = crate::json::read_ltv_js_json(&nd_js)
    && let Some(parents) = val.get("namePayloads").and_then(JsonVal::as_arr)
    && let Some(decls) = val.get("decls").and_then(JsonVal::as_arr)
  {
    // Reconstruct names so owners.ndjson maps constants in this export
    let np_b64 = val.get("nameParentsB64").and_then(JsonVal::as_str).unwrap_or("");
    let name_strs = decode_ndjson_names(np_b64, parents);
    for d in decls {
      if let Some(arr) = d.as_arr()
        && let Some(nid) = arr.first().and_then(JsonVal::as_u64)
        && let Some(cname) = name_strs.get(nid as usize)
        && !cname.is_empty()
      {
        manifest
          .ndjson_names
          .entry(cname.clone())
          .or_insert_with(|| export_name.to_string());
      }
    }
  }
  println!(
    "lean-tools: wrote ndjson:{export_name} ({} bytes, {} lines, {} decls)",
    sum.total_bytes, sum.total_lines, sum.num_decls
  );
  manifest.ndjsons.insert(
    export_name.to_string(),
    NdjsonMeta {
      name: sum.name,
      source: sum.source,
      total_bytes: sum.total_bytes,
      total_lines: sum.total_lines as u64,
      num_decls: sum.num_decls as u64,
      num_exprs: sum.num_exprs as u64,
      lean_version: sum.lean_version,
      format_version: sum.format_version,
    },
  );
  if let Some(m) = manifest.modules.get_mut(export_name) {
    m.ndjson_name = Some(export_name.to_string());
  }
  Ok(())
}

fn decode_ndjson_names(b64: &str, payloads: &[JsonVal]) -> Vec<String> {
  let bytes = decode_b64(b64);
  let mut parents = Vec::with_capacity(bytes.len() / 4);
  let (chunks, _) = bytes.as_chunks::<4>();
  for &c in chunks {
    parents.push(u32::from_le_bytes(c));
  }
  let mut out = vec![String::new(); payloads.len()];
  for i in 1..payloads.len() {
    let raw_p = parents.get(i).copied().unwrap_or(0);
    if raw_p == u32::MAX {
      continue;
    }
    let pre = (raw_p & 0x7FFF_FFFF) as usize;
    let pay = payloads[i].as_str().unwrap_or("");
    let pre_s = out.get(pre).map_or("", String::as_str);
    out[i] = if pre_s.is_empty() {
      pay.to_string()
    } else {
      format!("{pre_s}.{pay}")
    };
  }
  out
}

fn decode_b64(s: &str) -> Vec<u8> {
  let mut out = Vec::with_capacity(s.len() * 3 / 4);
  let mut buf = 0u32;
  let mut bits = 0u32;
  for &b in s.as_bytes() {
    let val = match b {
      b'A'..=b'Z' => u32::from(b - b'A'),
      b'a'..=b'z' => u32::from(b - b'a' + 26),
      b'0'..=b'9' => u32::from(b - b'0' + 52),
      b'+' => 62,
      b'/' => 63,
      _ => continue,
    };
    buf = (buf << 6) | val;
    bits += 6;
    if bits >= 8 {
      bits -= 8;
      out.push((buf >> bits) as u8);
    }
  }
  out
}

fn merge_semantic_meta(out_dir: &Path, manifest: &mut SiteManifest) -> Result<(), String> {
  let meta_path = out_dir.join("data/semantic-meta.json");
  if !meta_path.is_file() {
    return Ok(());
  }
  let text = fs::read_to_string(&meta_path).map_err(|e| format!("{}: {e}", meta_path.display()))?;
  let val = parse_json(&text)?;
  if let Some(arr) = val.get("coreRoots").and_then(JsonVal::as_arr)
    && !arr.is_empty()
  {
    manifest.core_roots = arr.iter().filter_map(JsonVal::as_str).map(str::to_string).collect();
  }
  if let Some(arr) = val.get("coreMods").and_then(JsonVal::as_arr)
    && !arr.is_empty()
  {
    manifest.core_mods = arr.iter().filter_map(JsonVal::as_str).map(str::to_string).collect();
  }
  if let Some(mods) = val.get("modules").and_then(JsonVal::as_arr) {
    for item in mods {
      let Some(mod_name) = item.get("module").and_then(JsonVal::as_str).map(str::to_string) else {
        continue;
      };
      let lib = item.get("lib").and_then(JsonVal::as_str).unwrap_or("project");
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

      if let Some(cnames) = item.get("constNames").and_then(JsonVal::as_arr) {
        for cn in cnames.iter().filter_map(JsonVal::as_str) {
          if lib == "core" {
            manifest
              .const_owners
              .entry(cn.to_string())
              .or_insert_with(|| mod_name.clone());
          } else {
            manifest.const_owners.insert(cn.to_string(), mod_name.clone());
          }
        }
      }

      let m = manifest.ensure_module(&mod_name, lib);
      if lib != "core" || m.lib == "core" {
        m.lib = lib.to_string();
      }
      if !src.is_empty() {
        m.src = src;
      }
      m.total = total;
      m.shown = shown;
      m.imports = imports;
      m.closure = closure;
      m.has_mod = true;
    }
  }
  let _ = fs::remove_file(&meta_path);
  Ok(())
}

fn run_main(cli: Cli) -> Result<(), String> {
  if cli.clean && cli.out_dir.join("data").exists() {
    fs::remove_dir_all(cli.out_dir.join("data"))
      .map_err(|e| format!("clean {}: {e}", cli.out_dir.display()))?;
  }
  fs::create_dir_all(cli.out_dir.join("data"))
    .map_err(|e| format!("{}: {e}", cli.out_dir.display()))?;

  let cwd = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
  let project_lake = match &cli.project_lake {
    Some(p) => Some(resolve_lake_root(p)),
    None if !cli.no_project && is_lake_dir(&cwd) => Some(resolve_lake_root(&cwd)),
    _ => None,
  };
  let repo_root = find_repo_root(project_lake.as_deref());
  let viewer_dir = find_viewer_dir(cli.viewer_dir.as_deref(), &repo_root)?;
  copy_viewer_assets(&viewer_dir, &cli.out_dir)?;

  let mut manifest = SiteManifest::load_existing(&cli.out_dir);

  // Collect library search directories and source root mappings
  let mut lib_dirs: Vec<PathBuf> = Vec::new();
  let mut src_maps: Vec<(String, PathBuf)> = Vec::new();

  for d in &cli.lib_dirs {
    let abs = fs::canonicalize(d).unwrap_or_else(|_| d.clone());
    if !lib_dirs.contains(&abs) {
      lib_dirs.push(abs);
    }
  }
  for lake_arg in &cli.external_lakes {
    let root = resolve_lake_root(lake_arg);
    collect_lake_workspace(&root, &mut lib_dirs, &mut src_maps);
  }
  if let Some(proj) = &project_lake {
    collect_lake_workspace(proj, &mut lib_dirs, &mut src_maps);
  }

  let lean_path_dirs: Vec<PathBuf> = env::var("LEAN_PATH")
    .ok()
    .map(|lp| env::split_paths(&lp).filter(|p| p.is_dir()).collect())
    .unwrap_or_default();
  for part in &lean_path_dirs {
    if part.ends_with(".lake/build/lib/lean")
      && let Some(root) = part.ancestors().nth(4)
      && is_lake_dir(root)
    {
      collect_lake_workspace(root, &mut lib_dirs, &mut src_maps);
    }
  }

  let mut search_dirs = lib_dirs.clone();
  for part in lean_path_dirs {
    if !search_dirs.contains(&part) {
      search_dirs.push(part);
    }
  }
  if let Some(sys_lib) = lean_sysroot_libdir(&repo_root, project_lake.as_deref())
    && !search_dirs.contains(&sys_lib)
  {
    search_dirs.push(sys_lib);
  }

  let lean_path_joined = env::join_paths(&search_dirs)
    .map_err(|e| format!("LEAN_PATH join: {e}"))?
    .to_string_lossy()
    .into_owned();

  let mut mod_queue: BTreeMap<String, String> = BTreeMap::new(); // mod -> lib_label
  let mut olean_files: Vec<(String, String, PathBuf)> = Vec::new();
  let mut ir_files: Vec<(String, String, PathBuf)> = Vec::new();
  let mut ndjson_files: Vec<(String, PathBuf)> = Vec::new();

  // Resolve --import-lib specs
  for spec in &cli.import_libs {
    let matched = resolve_import_spec(spec, &search_dirs);
    if matched.is_empty() {
      return Err(format!("--import-lib '{spec}': no matching .olean modules found in search path"));
    }
    for m in matched {
      mod_queue.entry(m).or_insert_with(|| spec.clone());
    }
  }

  // Classify positional targets
  for t in &cli.targets {
    let p = Path::new(t);
    if t.ends_with(".ndjson") {
      if !p.is_file() {
        return Err(format!("ndjson file not found: {t}"));
      }
      let name = p
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_suffix(".ndjson"))
        .unwrap_or("export")
        .to_string();
      ndjson_files.push((name, p.to_path_buf()));
    } else if t.ends_with(".olean") {
      if !p.is_file() {
        return Err(format!("olean file not found: {t}"));
      }
      let mod_name = infer_mod_from_path(p, ".olean");
      olean_files.push((mod_name, "file".to_string(), p.to_path_buf()));
    } else if t.ends_with(".ir") {
      if !p.is_file() {
        return Err(format!("ir file not found: {t}"));
      }
      let mod_name = infer_mod_from_path(p, ".ir");
      ir_files.push((mod_name, "file".to_string(), p.to_path_buf()));
    } else {
      let lib_label = if t.starts_with("Init.") || t == "Init" || t.starts_with("Std.") || t == "Std" {
        "core".to_string()
      } else {
        "target".to_string()
      };
      mod_queue.entry(t.clone()).or_insert(lib_label);
    }
  }

  // In `view` mode with no explicit modules / --import-lib / targets, auto-discover operating project
  if matches!(cli.mode, Mode::View)
    && mod_queue.is_empty()
    && olean_files.is_empty()
    && ir_files.is_empty()
    && ndjson_files.is_empty()
    && let Some(proj) = &project_lake
  {
    for m in discover_project_modules(proj) {
      mod_queue.entry(m).or_insert_with(|| "project".to_string());
    }
  }

  // Determine whether core library semantic closure should run
  let should_run_core = matches!(cli.mode, Mode::View)
    && !cli.no_core
    && (cli.core_roots.is_some()
      || cli.core_mods.is_some()
      || (manifest.core_roots.is_empty() && manifest.core_mods.is_empty()));

  let core_roots = cli.core_roots.unwrap_or_else(|| {
    if should_run_core {
      vec![
        "Nat".to_string(),
        "List".to_string(),
        "Option".to_string(),
        "Bool".to_string(),
        "Eq".to_string(),
      ]
    } else {
      Vec::new()
    }
  });
  let core_mods = cli.core_mods.unwrap_or_else(|| {
    if should_run_core {
      vec!["Init.Prelude".to_string()]
    } else {
      Vec::new()
    }
  });

  // 1) Semantic extraction via olean-extract
  if matches!(cli.mode, Mode::View) && (!mod_queue.is_empty() || should_run_core) {
    let extract_bin = find_tool_bin("olean-extract", &repo_root, project_lake.as_deref())
      .ok_or("olean-extract binary not found")?;
    let mut cmd = Command::new(&extract_bin);
    for dir in &lib_dirs {
      cmd.arg("--search-dir").arg(dir);
    }
    let mut dedup_maps = HashSet::new();
    for (pfx, dir) in &src_maps {
      if dedup_maps.insert((pfx.clone(), dir.clone())) {
        cmd.arg("--src-map").arg(format!("{pfx}={}", dir.display()));
      }
    }
    for (m, lib) in &mod_queue {
      cmd.arg("--mod").arg(format!("{lib}:{m}"));
    }
    if should_run_core {
      if !core_roots.is_empty() {
        cmd.arg("--core-roots").arg(core_roots.join(","));
      }
      if !core_mods.is_empty() {
        cmd.arg("--core-mods").arg(core_mods.join(","));
      }
    }
    cmd.arg(&cli.out_dir);
    let status = cmd
      .status()
      .map_err(|e| format!("running {}: {e}", extract_bin.display()))?;
    if !status.success() {
      return Err(format!("{} exited with {status}", extract_bin.display()));
    }
    merge_semantic_meta(&cli.out_dir, &mut manifest)?;
  }

  // 2) Byte-by-byte .olean and .ir dumps for queued modules
  for (mod_name, lib_label) in &mod_queue {
    let olean_path = find_module_file(mod_name, "olean", &search_dirs);
    let ir_path = find_module_file(mod_name, "ir", &search_dirs);

    if matches!(cli.mode, Mode::View | Mode::Olean)
      && let Some(ref op) = olean_path
    {
      process_olean_parts(&cli.out_dir, mod_name, lib_label, op, &mut manifest)?;
      println!("lean-tools: wrote olean:{mod_name}");
    } else if matches!(cli.mode, Mode::Olean) && olean_path.is_none() {
      return Err(format!("could not find {mod_name}.olean in search path"));
    }

    if matches!(cli.mode, Mode::View | Mode::Ir) {
      process_ir_for_module(
        &cli.out_dir,
        mod_name,
        lib_label,
        ir_path.as_deref(),
        olean_path.as_deref(),
        &mut manifest,
      )?;
      if manifest.modules.get(mod_name).and_then(|m| m.ir_bytes).is_some() {
        println!("lean-tools: wrote ir:{mod_name}");
      } else if matches!(cli.mode, Mode::Ir) {
        return Err(format!("no .ir or Lean.IR.declMapExt found for {mod_name}"));
      }
    }

    if cli.export_ndjson {
      run_export_ndjson_for_mod(
        &cli.out_dir,
        mod_name,
        &repo_root,
        project_lake.as_deref(),
        &lean_path_joined,
        &mut manifest,
      )?;
    }
  }

  // 3) Direct .olean file targets
  for (mod_name, lib_label, path) in &olean_files {
    process_olean_parts(&cli.out_dir, mod_name, lib_label, path, &mut manifest)?;
    println!("lean-tools: wrote olean:{mod_name}");
    let sibling_ir = path.with_extension("ir");
    if sibling_ir.is_file() {
      process_ir_for_module(
        &cli.out_dir,
        mod_name,
        lib_label,
        Some(&sibling_ir),
        Some(path),
        &mut manifest,
      )?;
    }
  }

  // 4) Direct .ir file targets
  for (mod_name, lib_label, path) in &ir_files {
    process_ir_for_module(&cli.out_dir, mod_name, lib_label, Some(path), None, &mut manifest)?;
    println!("lean-tools: wrote ir:{mod_name}");
  }

  // 5) Direct .ndjson file targets
  for (export_name, path) in &ndjson_files {
    process_ndjson_file(&cli.out_dir, export_name, path, &mut manifest)?;
  }

  // Also ensure any core modules extracted into manifest get their IR/olean byte links if directly targeted?
  // (Core modules stay fast without dumping 300 Init .oleans unless explicitly requested.)
  let _ = walk_irs_under;

  manifest.write(&cli.out_dir)?;
  println!(
    "lean-tools: manifest updated ({} modules, {} ndjson exports) in {}",
    manifest.modules.len(),
    manifest.ndjsons.len(),
    cli.out_dir.display()
  );
  Ok(())
}

fn main() -> ExitCode {
  let args: Vec<String> = env::args().skip(1).collect();
  match parse_cli(&args).and_then(run_main) {
    Ok(()) => ExitCode::SUCCESS,
    Err(err) => {
      eprintln!("{err}");
      ExitCode::FAILURE
    }
  }
}
