// Exported .ndjson (lean4export 3.1.0) viewer + line/byte-offset DAG inspector (?f=<Export>).
"use strict";

(async () => {
  const params = new URLSearchParams(location.search);
  const expName = params.get("f");
  if (!expName) {
    location.replace("index.html");
    return;
  }

  const site = await initSite();
  const modMeta = site.modMap[expName] || null;
  const ndMeta = (site.manifest.ndjsons || []).find(n => n.name === expName) || { name: expName };
  let data;
  try {
    data = await loadData("ndjson:" + expName, `data/ndjson/${encodeURIComponent(expName)}.js`);
  } catch (err) {
    renderTopBar({ viewer: "ndjson", title: expName, modMeta, ndjsonMeta: ndMeta });
    document.getElementById("declsBody").append($("div", { class: "empty", text: String(err) }));
    return;
  }

  document.title = `${expName}.ndjson`;
  renderTopBar({
    viewer: "ndjson",
    title: data.name,
    lib: `Lean ${data.meta?.leanVersion || "?"}`,
    modMeta,
    ndjsonMeta: ndMeta,
    source: data.source,
  });

  // Decode name table (`in #0..#N`)
  const nameParents = decodeB64U32(data.nameParentsB64);
  const namePayloads = data.namePayloads || [];
  const names = new Array(namePayloads.length);
  names[0] = "";
  for (let i = 1; i < namePayloads.length; i++) {
    const rawP = nameParents[i];
    if (rawP === 0xFFFFFFFF) {
      names[i] = "";
      continue;
    }
    const pre = rawP & 0x7FFFFFFF;
    const preS = names[pre] || "";
    const pay = namePayloads[i] || "";
    names[i] = preS ? `${preS}.${pay}` : pay;
  }
  const nameStr = id => (id === 0 ? "" : names[id] || `name#${id}`);

  // Decode level table (`il #0..#M`)
  const levelsU32 = decodeB64U32(data.levelsB64);
  const levelStr = id => {
    const go = (cur, depth) => {
      if (depth > 32) return "...";
      if (cur === 0) return "0";
      const w0 = levelsU32[cur * 2];
      const w1 = levelsU32[cur * 2 + 1];
      if (w0 === undefined) return `l#${cur}`;
      const kind = (w0 >>> 28) & 0xF;
      const a = w0 & 0x0FFFFFFF;
      if (kind === 0) return "0";
      if (kind === 1) {
        let k = 1;
        let base = a;
        while (base > 0 && levelsU32[base * 2] !== undefined && ((levelsU32[base * 2] >>> 28) & 0xF) === 1 && k < 64) {
          k++;
          base = levelsU32[base * 2] & 0x0FFFFFFF;
        }
        if (base === 0) return String(k);
        return `(${go(base, depth + 1)} + ${k})`;
      }
      if (kind === 2) return `max ${go(a, depth + 1)} ${go(w1, depth + 1)}`;
      if (kind === 3) return `imax ${go(a, depth + 1)} ${go(w1, depth + 1)}`;
      if (kind === 4) return nameStr(a);
      return `l#${cur}`;
    };
    return go(id, 0);
  };

  // Sharded expression & line chunk loaders
  const exprChunkSize = data.exprChunkSize || 65536;
  const lineChunkSize = data.lineChunkSize || 65536;
  const exprShards = new Array(data.exprShardCount || 1).fill(null);
  const lineShards = new Array(data.lineShardCount || 1).fill(null);

  function unpackExprShard(raw) {
    return {
      exprs: decodeB64U32(raw.exprsB64),
      extra: decodeB64U32(raw.extraU32B64),
      lits: raw.lits || [],
    };
  }
  function unpackLineShard(raw) {
    const lens = decodeB64U32(raw.lensB64);
    const recs = decodeB64U32(raw.recsB64);
    const offsets = new Float64Array(lens.length);
    let cur = Number(raw.startByte || 0);
    for (let i = 0; i < lens.length; i++) {
      offsets[i] = cur;
      cur += lens[i];
    }
    const overrides = new Map(raw.rawOverrides || []);
    return { lens, recs, offsets, overrides };
  }

  if (data.exprInline) exprShards[0] = unpackExprShard(data.exprInline);
  if (data.lineInline) lineShards[0] = unpackLineShard(data.lineInline);

  async function getExprShard(k) {
    if (exprShards[k]) return exprShards[k];
    const raw = await loadData(`ndjson:${expName}:e${k}`, `data/ndjson/${encodeURIComponent(expName)}.e${k}.js`);
    exprShards[k] = unpackExprShard(raw);
    return exprShards[k];
  }

  async function getLineShard(k) {
    if (lineShards[k]) return lineShards[k];
    const raw = await loadData(`ndjson:${expName}:l${k}`, `data/ndjson/${encodeURIComponent(expName)}.l${k}.js`);
    lineShards[k] = unpackLineShard(raw);
    return lineShards[k];
  }

  function getExprSync(eid) {
    const k = Math.floor(eid / exprChunkSize);
    const sh = exprShards[k];
    if (!sh) return null;
    const loc = eid % exprChunkSize;
    const base = loc * 4;
    if (base + 3 >= sh.exprs.length) return null;
    const w0 = sh.exprs[base];
    const w1 = sh.exprs[base + 1];
    const w2 = sh.exprs[base + 2];
    const w3 = sh.exprs[base + 3];
    const op = (w0 >>> 24) & 0xFF;
    const flags = (w0 >>> 16) & 0xFF;
    const low = w0 & 0xFFFF;
    return { op, flags, low, w0, w1, w2, w3, sh };
  }

  async function ensureExprTreeLoaded(roots) {
    const seen = new Set();
    const stack = [...roots];
    while (stack.length) {
      const eid = stack.pop();
      if (eid < 0 || seen.has(eid)) continue;
      seen.add(eid);
      const k = Math.floor(eid / exprChunkSize);
      if (!exprShards[k]) await getExprShard(k);
      const e = getExprSync(eid);
      if (!e) continue;
      if (e.op === 3) stack.push(e.w1, e.w2);
      else if (e.op === 4 || e.op === 5) stack.push(e.w2, e.w3);
      else if (e.op === 6) stack.push(e.w2, e.sh.extra[e.w3], e.sh.extra[e.w3 + 1]);
      else if (e.op === 7) stack.push(e.w3);
    }
  }

  // Reconstruct canonical NDJSON line text for exact line/byte inspection
  const BINDER_INFOS = ["default", "implicit", "strictImplicit", "instImplicit"];
  function canonicalUnitLine(u) {
    const kind = u[0];
    if (kind === "axiom") {
      return JSON.stringify({ axiom: { isUnsafe: u[4], levelParams: u[2], name: u[1], type: u[3] } });
    }
    if (kind === "def") {
      const hints = typeof u[5] === "number" ? { regular: u[5] } : u[5];
      return JSON.stringify({ def: { all: u[7], hints, levelParams: u[2], name: u[1], safety: u[6], type: u[3], value: u[4] } });
    }
    if (kind === "thm") {
      return JSON.stringify({ thm: { all: u[5], levelParams: u[2], name: u[1], type: u[3], value: u[4] } });
    }
    if (kind === "opaque") {
      return JSON.stringify({ opaque: { all: u[6], isUnsafe: u[5], levelParams: u[2], name: u[1], type: u[3], value: u[4] } });
    }
    if (kind === "quot") {
      return JSON.stringify({ quot: { kind: u[4], levelParams: u[2], name: u[1], type: u[3] } });
    }
    if (kind === "inductive") {
      const ctors = u[1].map(c => ({ cidx: c[4], induct: c[3], isUnsafe: c[7], levelParams: c[1], name: c[0], numFields: c[6], numParams: c[5], type: c[2] }));
      const recs = u[2].map(r => ({
        all: r[3],
        isUnsafe: r[10],
        k: r[9],
        levelParams: r[1],
        name: r[0],
        numIndices: r[5],
        numMinors: r[7],
        numMotives: r[6],
        numParams: r[4],
        rules: r[8].map(rl => ({ ctor: rl[0], nfields: rl[1], rhs: rl[2] })),
        type: r[2],
      }));
      const types = u[3].map(t => ({
        all: t[3],
        ctors: t[4],
        isRec: t[8],
        isReflexive: t[10],
        isUnsafe: t[9],
        levelParams: t[1],
        name: t[0],
        numIndices: t[6],
        numNested: t[7],
        numParams: t[5],
        type: t[2],
      }));
      return JSON.stringify({ inductive: { ctors, recs, types } });
    }
    return "{}";
  }

  function reconstructLineText(recKind, recId, sh, localIdx) {
    if (sh.overrides.has(localIdx)) return sh.overrides.get(localIdx);
    if (recKind === 1) {
      const rawP = nameParents[recId];
      const isNum = (rawP >>> 31) !== 0;
      const pre = rawP & 0x7FFFFFFF;
      const pay = namePayloads[recId] || "";
      if (isNum) return `{"in":${recId},"num":{"i":${pay},"pre":${pre}}}`;
      return `{"in":${recId},"str":{"pre":${pre},"str":${JSON.stringify(pay)}}}`;
    }
    if (recKind === 2) {
      const w0 = levelsU32[recId * 2];
      const w1 = levelsU32[recId * 2 + 1];
      const kind = (w0 >>> 28) & 0xF;
      const a = w0 & 0x0FFFFFFF;
      if (kind === 1) return `{"il":${recId},"succ":${a}}`;
      if (kind === 2) return `{"il":${recId},"max":[${a},${w1}]}`;
      if (kind === 3) return `{"il":${recId},"imax":[${a},${w1}]}`;
      if (kind === 4) return `{"il":${recId},"param":${a}}`;
    }
    if (recKind === 3) {
      const e = getExprSync(recId);
      if (!e) return `{"ie":${recId}}`;
      const bi = BINDER_INFOS[e.w0 & 0xF] || "default";
      if (e.op === 0) return `{"bvar":${e.w1},"ie":${recId}}`;
      if (e.op === 1) return `{"ie":${recId},"sort":${e.w1}}`;
      if (e.op === 2) {
        const us = [...e.sh.extra.subarray(e.w2, e.w2 + e.w3)];
        return `{"const":{"name":${e.w1},"us":${JSON.stringify(us)}},"ie":${recId}}`;
      }
      if (e.op === 3) return `{"app":{"arg":${e.w2},"fn":${e.w1}},"ie":${recId}}`;
      if (e.op === 4) return `{"ie":${recId},"lam":{"binderInfo":${JSON.stringify(bi)},"body":${e.w3},"name":${e.w1},"type":${e.w2}}}`;
      if (e.op === 5) return `{"forallE":{"binderInfo":${JSON.stringify(bi)},"body":${e.w3},"name":${e.w1},"type":${e.w2}},"ie":${recId}}`;
      if (e.op === 6) {
        const val = e.sh.extra[e.w3];
        const body = e.sh.extra[e.w3 + 1];
        const nondep = (e.w0 & 1) !== 0;
        return `{"ie":${recId},"letE":{"body":${body},"name":${e.w1},"nondep":${nondep},"type":${e.w2},"value":${val}}}`;
      }
      if (e.op === 7) return `{"ie":${recId},"proj":{"idx":${e.w2},"struct":${e.w3},"typeName":${e.w1}}}`;
      if (e.op === 8) return `{"ie":${recId},"natVal":${JSON.stringify(e.sh.lits[e.w1] || "")}}`;
      if (e.op === 9) return `{"ie":${recId},"strVal":${JSON.stringify(e.sh.lits[e.w1] || "")}}`;
    }
    if (recKind === 4 && data.units[recId]) {
      return canonicalUnitLine(data.units[recId]);
    }
    return "{}";
  }

  // Build line lookup indexes for in, il, ie (scanning inline shard or loaded shards)
  const nameLine = new Map();
  const levelLine = new Map();
  const exprLine = new Map();
  function indexLineShard(k, sh) {
    const base = k * lineChunkSize;
    for (let i = 0; i < sh.lens.length; i++) {
      const rk = sh.recs[i * 2] & 0xFF;
      const rid = sh.recs[i * 2 + 1];
      if (rk === 1) nameLine.set(rid, base + i);
      else if (rk === 2) levelLine.set(rid, base + i);
      else if (rk === 3) exprLine.set(rid, base + i);
    }
  }
  if (lineShards[0]) indexLineShard(0, lineShards[0]);

  async function ensureAllLinesIndexed() {
    for (let k = 0; k < lineShards.length; k++) {
      if (!lineShards[k]) {
        const sh = await getLineShard(k);
        indexLineShard(k, sh);
      }
    }
  }

  // Pretty-print an expression DAG with binder resolution
  function exprToText(rootId, showIe = false) {
    const binders = [];
    const hasBVar = (eid, target, depth = 0) => {
      if (depth > 40) return true;
      const e = getExprSync(eid);
      if (!e) return false;
      if (e.op === 0) return e.w1 === target;
      if (e.op === 3) return hasBVar(e.w1, target, depth + 1) || hasBVar(e.w2, target, depth + 1);
      if (e.op === 4 || e.op === 5) return hasBVar(e.w2, target, depth + 1) || hasBVar(e.w3, target + 1, depth + 1);
      if (e.op === 6) return hasBVar(e.w2, target, depth + 1) || hasBVar(e.sh.extra[e.w3], target, depth + 1) || hasBVar(e.sh.extra[e.w3 + 1], target + 1, depth + 1);
      if (e.op === 7) return hasBVar(e.w3, target, depth + 1);
      return false;
    };
    const go = (eid, prec = 0, depth = 0) => {
      if (depth > 80) return "...";
      const e = getExprSync(eid);
      if (!e) return `#${eid}`;
      const tag = showIe ? `/*#${eid}*/` : "";
      if (e.op === 0) {
        const rev = binders.length - 1 - e.w1;
        return (rev >= 0 && binders[rev] ? binders[rev] : `#${e.w1}`) + tag;
      }
      if (e.op === 1) {
        if (e.w1 === 0) return "Prop" + tag;
        return `Sort.${levelStr(e.w1)}` + tag;
      }
      if (e.op === 2) {
        const nm = nameStr(e.w1);
        if (e.w3 === 0) return nm + tag;
        const us = [...e.sh.extra.subarray(e.w2, e.w2 + e.w3)].map(levelStr);
        return `${nm}.{${us.join(", ")}}` + tag;
      }
      if (e.op === 3) {
        const s = `${go(e.w1, 1, depth + 1)} ${go(e.w2, 2, depth + 1)}${tag}`;
        return prec > 1 ? `(${s})` : s;
      }
      if (e.op === 4) {
        const bn = nameStr(e.w1) || "_";
        const ty = go(e.w2, 0, depth + 1);
        binders.push(bn);
        const body = go(e.w3, 0, depth + 1);
        binders.pop();
        const bi = e.w0 & 0xF;
        const bWrap = bi === 1 ? `{${bn} : ${ty}}` : bi === 2 ? `{{${bn} : ${ty}}}` : bi === 3 ? `[${bn} : ${ty}]` : `(${bn} : ${ty})`;
        const s = `fun ${bWrap} => ${body}${tag}`;
        return prec > 0 ? `(${s})` : s;
      }
      if (e.op === 5) {
        const bn = nameStr(e.w1) || "_";
        const ty = go(e.w2, 0, depth + 1);
        const dep = hasBVar(e.w3, 0);
        binders.push(bn);
        const body = go(e.w3, 0, depth + 1);
        binders.pop();
        const bi = e.w0 & 0xF;
        let s;
        if (!dep && bi === 0) {
          s = `${go(e.w2, 1, depth + 1)} -> ${body}${tag}`;
        } else {
          const bWrap = bi === 1 ? `{${bn} : ${ty}}` : bi === 2 ? `{{${bn} : ${ty}}}` : bi === 3 ? `[${bn} : ${ty}]` : `(${bn} : ${ty})`;
          s = `forall ${bWrap}, ${body}${tag}`;
        }
        return prec > 0 ? `(${s})` : s;
      }
      if (e.op === 6) {
        const bn = nameStr(e.w1) || "_";
        const ty = go(e.w2, 0, depth + 1);
        const val = go(e.sh.extra[e.w3], 0, depth + 1);
        binders.push(bn);
        const body = go(e.sh.extra[e.w3 + 1], 0, depth + 1);
        binders.pop();
        const s = `let ${bn} : ${ty} := ${val}; ${body}${tag}`;
        return prec > 0 ? `(${s})` : s;
      }
      if (e.op === 7) {
        return `${go(e.w3, 2, depth + 1)}.${e.w2}${tag}`;
      }
      if (e.op === 8 || e.op === 9) {
        const lit = e.sh.lits[e.w1] || "";
        return (e.op === 9 ? JSON.stringify(lit) : lit) + tag;
      }
      return `<mdata>${tag}`;
    };
    return go(rootId, 0, 0);
  }

  // Parse declaration cards
  const decls = (data.decls || []).map(row => ({
    name: nameStr(row[0]),
    nameId: row[0],
    kind: KINDS[row[1]] || "def",
    generated: (row[2] & 2) !== 0,
    isUnsafe: (row[2] & 4) !== 0,
    lineIdx: row[3],
    tyExpr: row[4],
    valExpr: row[5] >= 0 ? row[5] : null,
    levels: (row[6] || []).map(nameStr),
    uses: (row[7] || []).map(nameStr),
    axioms: row[8] === null ? null : (row[8] || []).map(nameStr),
    info: row[9] || [],
    rules: row[10] ? row[10].map(r => ({ ctor: nameStr(r[0]), fields: r[1], rhsExpr: r[2] })) : null,
    preview: row[11] || "",
  }));
  const here = new Set(decls.map(d => d.name));
  const resolveHref = name => resolveConstHref(name, here, "ndjson", expName);

  const state = {
    q: "",
    clean: store.get("clean", true),
    dagRefs: store.get("ndjson.dagRefs", false),
    layout: store.get("ndjson.layout", "split"), // split | decls | stream
    kind: new Set(store.get("filter.kind", [])),
    origin: new Set(store.get("filter.origin", ["written"])),
  };

  const counts = Object.create(null);
  const origin = d => (d.generated ? "generated" : "written");
  for (const d of decls) {
    counts[d.kind] = (counts[d.kind] || 0) + 1;
    counts[origin(d)] = (counts[origin(d)] || 0) + 1;
  }

  const workspace = document.getElementById("workspace");
  const declsPane = document.getElementById("declsPane");
  const streamPane = document.getElementById("streamPane");
  function applyLayout() {
    if (state.layout === "decls") {
      declsPane.style.display = "";
      streamPane.style.display = "none";
      workspace.style.gridTemplateColumns = "1fr";
    } else if (state.layout === "stream") {
      declsPane.style.display = "none";
      streamPane.style.display = "grid";
      workspace.style.gridTemplateColumns = "1fr";
    } else {
      declsPane.style.display = "";
      streamPane.style.display = "grid";
      workspace.style.gridTemplateColumns = "";
    }
  }

  const bar2 = document.getElementById("bar2");
  const search = $("input", { type: "search", placeholder: "filter declarations", class: "inp" });
  search.addEventListener("input", () => {
    state.q = search.value.toLowerCase();
    applyDeclFilter();
  });

  const kindChips = KINDS.filter(v => counts[v]).map(v => {
    const b = $("button", { class: "chip", type: "button", "data-value": v, style: `color: var(--k-${v})` }, v, $("span", { class: "n", text: counts[v] }));
    const sync = () => b.setAttribute("aria-pressed", state.kind.has(v));
    b.addEventListener("click", () => {
      state.kind.has(v) ? state.kind.delete(v) : state.kind.add(v);
      store.set("filter.kind", [...state.kind]);
      sync();
      applyDeclFilter();
    });
    sync();
    return b;
  });
  const originChips = ["written", "generated"].filter(v => counts[v]).map(v => {
    const b = $("button", { class: "chip", type: "button", "data-value": v }, v, $("span", { class: "n", text: counts[v] }));
    const sync = () => b.setAttribute("aria-pressed", state.origin.has(v));
    b.addEventListener("click", () => {
      state.origin.has(v) ? state.origin.delete(v) : state.origin.add(v);
      store.set("filter.origin", [...state.origin]);
      sync();
      applyDeclFilter();
    });
    sync();
    return b;
  });

  const layoutBtns = [
    ["split", "Split"],
    ["decls", "Decls Only"],
    ["stream", "Stream & Bytes"],
  ].map(([val, lbl]) => {
    const b = $("button", {
      class: "btn" + (state.layout === val ? " active" : ""),
      type: "button",
      text: lbl,
      onclick: () => {
        state.layout = val;
        store.set("ndjson.layout", val);
        layoutBtns.forEach((x, idx) => x.classList.toggle("active", ["split", "decls", "stream"][idx] === val));
        applyLayout();
      },
    });
    return b;
  });

  const cleanBtn = $("button", {
    class: "chip",
    type: "button",
    text: "clean names",
    "aria-pressed": state.clean,
    onclick: () => {
      state.clean = !state.clean;
      store.set("clean", state.clean);
      cleanBtn.setAttribute("aria-pressed", state.clean);
      rerenderOpen();
    },
  });
  const dagBtn = $("button", {
    class: "chip",
    type: "button",
    text: "DAG ids",
    "aria-pressed": state.dagRefs,
    onclick: () => {
      state.dagRefs = !state.dagRefs;
      store.set("ndjson.dagRefs", state.dagRefs);
      dagBtn.setAttribute("aria-pressed", state.dagRefs);
      rerenderOpen();
    },
  });

  bar2.append(search, ...kindChips, $("span", { class: "sep-v" }), ...originChips, $("span", { class: "sep-v" }), cleanBtn, dagBtn, ...layoutBtns);
  applyLayout();

  // Render Declarations Pane
  const declsHead = document.getElementById("declsHead");
  const declsBody = document.getElementById("declsBody");
  const declStats = $("div", { class: "stats" });
  declsBody.append(declStats);

  const sec = (label, ...kids) => $("div", { class: "sec" }, $("div", { class: "lbl", text: label }), ...kids);
  const refChip = n => {
    const href = resolveHref(n);
    return href ? $("a", { class: "ref", href, text: n }) : $("span", { class: "ref", text: n });
  };

  async function renderExprBlock(eid, uses) {
    await ensureExprTreeLoaded([eid]);
    const txt = exprToText(eid, state.dagRefs);
    const wrap = $("div");
    wrap.append(
      $(
        "div",
        { style: "display: flex; justify-content: flex-end; margin-bottom: 3px;" },
        $("button", {
          class: "jump-pill",
          type: "button",
          text: `ie #${eid} in stream`,
          onclick: () => jumpToRecord("ie", eid),
        })
      ),
      renderLinkedTerm({
        text: txt,
        raw: true,
        clean: state.clean,
        uses,
        resolveHref,
      })
    );
    return wrap;
  }

  async function buildDeclBody(d) {
    const b = $("div", { class: "body" });
    const tyWrap = $("div");
    b.append(sec("type", tyWrap));
    tyWrap.append(await renderExprBlock(d.tyExpr, d.uses));
    if (d.valExpr != null) {
      const vw = $("div");
      b.append(sec(d.kind === "theorem" ? "proof" : "value", vw));
      vw.append(await renderExprBlock(d.valExpr, d.uses));
    }
    if (d.rules) {
      const rNodes = [];
      for (const r of d.rules) {
        const rw = $("div", { class: "rule" }, $("div", { class: "rc" }, refChip(r.ctor), ` (${r.fields} fields)`));
        rw.append(await renderExprBlock(r.rhsExpr, d.uses));
        rNodes.push(rw);
      }
      b.append(sec("reduction rules", ...rNodes));
    }
    const facts = [...d.info];
    if (d.levels.length) facts.unshift(["universe levels", d.levels.join(", ")]);
    facts.unshift(["ndjson line", `L${d.lineIdx + 1}`]);
    b.append(
      sec(
        "facts",
        $(
          "table",
          { class: "facts" },
          ...facts.map(([k, v]) => $("tr", {}, $("td", { text: k }), $("td", { text: v })))
        )
      )
    );
    if (d.axioms) {
      b.append(
        sec(
          "axioms",
          d.axioms.length
            ? $("div", { class: "refs" }, ...d.axioms.map(a => {
                const href = resolveHref(a);
                const cls = "ref" + (BAD_AXIOMS.has(a) ? " ax-bad" : "");
                return href ? $("a", { class: cls, href, text: a }) : $("span", { class: cls, text: a });
              }))
            : $("div", { class: "ax-none", text: "none" })
        )
      );
    }
    if (d.uses.length) b.append(sec("uses", $("div", { class: "refs" }, ...d.uses.map(refChip))));
    return b;
  }

  const cards = decls.map(d => {
    const flags = [d.generated && "generated", d.isUnsafe && "unsafe"].filter(Boolean);
    const jumpBtn = $("button", {
      class: "jump-pill",
      type: "button",
      text: `L${d.lineIdx + 1}`,
      title: "jump to NDJSON line & bytes",
      onclick: e => {
        e.stopPropagation();
        selectLine(d.lineIdx, true);
      },
    });
    const el = $(
      "details",
      { class: "c", id: "decl-" + d.name },
      $(
        "summary",
        {},
        $("span", { class: "kind", style: `--kc: var(--k-${d.kind})`, text: d.kind }),
        $("span", { class: "name" }, d.name, ...flags.map(f => $("span", { class: "flag", text: f }))),
        $("span", { class: "ln" }, jumpBtn),
        $("span", { class: "preview", text: state.clean ? cleanText(d.preview) : d.preview })
      )
    );
    const card = { d, el, rendered: false, hay: (d.name + " " + d.preview).toLowerCase() };
    el.addEventListener("toggle", async () => {
      if (el.open && !card.rendered) {
        card.rendered = true;
        const body = await buildDeclBody(d);
        if (el.open) el.append(body);
        else card.rendered = false;
      }
    });
    el.querySelector("summary").addEventListener("click", () => {
      const hash = "#decl=" + encodeURIComponent(d.name);
      if (!el.open) history.replaceState(null, "", hash);
    });
    declsBody.append(el);
    return card;
  });

  function rerenderOpen() {
    for (const c of cards) {
      if (c.rendered) {
        const b = c.el.querySelector(".body");
        if (b) b.remove();
        c.rendered = false;
        if (c.el.open) c.el.dispatchEvent(new Event("toggle"));
      }
    }
  }

  function applyDeclFilter() {
    let shown = 0;
    for (const { d, el, hay } of cards) {
      const pass = (g, v) => state[g].size === 0 || state[g].has(v);
      const ok = pass("kind", d.kind) && pass("origin", origin(d)) && (!state.q || hay.includes(state.q));
      el.hidden = !ok;
      if (ok) shown++;
    }
    declsHead.textContent = `Declarations (${shown} / ${decls.length})`;
    declStats.textContent = `${fmtNum(data.totalLines)} NDJSON lines · ${fmtBytes(data.totalBytes)} · ${fmtNum(data.numNames)} names · ${fmtNum(data.numExprs)} exprs`;
  }

  // Stream & Byte Inspector
  const streamHead = document.getElementById("streamHead");
  const streamBody = document.getElementById("streamBody");
  const lineDetBody = document.getElementById("lineDetBody");

  const streamJump = $("input", {
    class: "inp",
    style: "max-width: 210px; padding: 3px 8px; font-size: 12px;",
    placeholder: "L42 | ie:10 | in:1 | il:1 | 0xoff",
  });
  const streamJumpBtn = $("button", { class: "btn", type: "button", text: "Jump", onclick: handleStreamJump });
  streamJump.addEventListener("keydown", e => { if (e.key === "Enter") handleStreamJump(); });
  streamHead.textContent = "";
  streamHead.append(
    $("span", { text: `NDJSON Stream (${fmtNum(data.totalLines)} lines · ${fmtBytes(data.totalBytes)})` }),
    $("div", { style: "margin-left: auto; display: flex; gap: 4px;" }, streamJump, streamJumpBtn)
  );

  let selLineIdx = 0;
  const REC_LABELS = ["meta", "in", "il", "ie", "decl", "raw"];

  const vStream = new VirtualList(streamBody, 28, lineIdx => {
    const k = Math.floor(lineIdx / lineChunkSize);
    const loc = lineIdx % lineChunkSize;
    const sh = lineShards[k];
    const row = $("div", {
      class: "nd-row" + (lineIdx === selLineIdx ? " sel" : ""),
      onclick: () => selectLine(lineIdx, false),
    });
    if (!sh) {
      getLineShard(k).then(() => vStream.draw());
      row.append($("span", { class: "nd-ln", text: String(lineIdx + 1) }), $("span", { class: "nd-txt", text: "Loading chunk..." }));
      return row;
    }
    const rk = sh.recs[loc * 2] & 0xFF;
    const rid = sh.recs[loc * 2 + 1];
    const startByte = sh.offsets[loc];
    const byteLen = sh.lens[loc];
    const ek = Math.floor(rid / exprChunkSize);
    if (rk === 3 && !exprShards[ek]) {
      getExprShard(ek).then(() => vStream.draw());
    }
    const txt = reconstructLineText(rk, rid, sh, loc);
    let badge = REC_LABELS[rk] || "raw";
    if (rk === 1 || rk === 2 || rk === 3) badge = `${badge} #${rid}`;
    row.append(
      $("span", { class: "nd-ln", text: String(lineIdx + 1) }),
      $("span", { class: "nd-off", text: `${hexPad(startByte, 5)} (${byteLen}B)` }),
      $("span", { class: "badge", text: badge }),
      $("span", { class: "nd-txt", text: txt })
    );
    return row;
  });
  vStream.setCount(data.totalLines);

  async function jumpToRecord(kind, id) {
    await ensureAllLinesIndexed();
    let line = null;
    if (kind === "in") line = id === 0 ? 0 : nameLine.get(id);
    else if (kind === "il") line = id === 0 ? 0 : levelLine.get(id);
    else if (kind === "ie") line = exprLine.get(id);
    if (line !== undefined && line !== null) {
      if (state.layout === "decls") {
        state.layout = "split";
        applyLayout();
      }
      selectLine(line, true);
    }
  }

  function makeRefLink(kind, id) {
    if (id === 0 && (kind === "in" || kind === "il")) {
      return $("span", { class: "nd-str", text: `0 (${kind === "in" ? "anon" : "zero"})` });
    }
    const tip =
      kind === "in"
        ? `in #${id}: ${nameStr(id)}`
        : kind === "il"
          ? `il #${id}: ${levelStr(id)}`
          : `ie #${id}: ${exprToText(id, false).slice(0, 100)}`;
    return $("a", {
      class: "nd-ref",
      href: `#${kind}=${id}`,
      "data-tip": tip,
      text: `${kind}:${id}`,
      onclick: e => {
        e.preventDefault();
        jumpToRecord(kind, id);
      },
    });
  }

  function renderInteractiveRecord(rk, rid, text) {
    const pre = $("div", { class: "nd-json" });
    let obj;
    try {
      obj = JSON.parse(text);
    } catch {
      pre.textContent = text;
      return pre;
    }

    const renderVal = (v, keyHint) => {
      if (typeof v === "number") {
        if (keyHint === "pre" || keyHint === "name" || keyHint === "typeName" || keyHint === "ctor" || keyHint === "induct" || keyHint === "param" || keyHint === "all_item" || keyHint === "ctors_item" || keyHint === "levelParams_item") {
          return makeRefLink("in", v);
        }
        if (keyHint === "sort" || keyHint === "succ" || keyHint === "max_item" || keyHint === "imax_item" || keyHint === "us_item") {
          return makeRefLink("il", v);
        }
        if (keyHint === "fn" || keyHint === "arg" || keyHint === "type" || keyHint === "body" || keyHint === "value" || keyHint === "struct" || keyHint === "rhs") {
          return makeRefLink("ie", v);
        }
        return document.createTextNode(String(v));
      }
      if (typeof v === "string") return $("span", { class: "nd-str", text: JSON.stringify(v) });
      if (typeof v === "boolean") return $("span", { class: "kw", text: String(v) });
      if (Array.isArray(v)) {
        const span = $("span", {}, "[");
        const itemKey = keyHint + "_item";
        v.forEach((item, idx) => {
          if (idx > 0) span.append(", ");
          span.append(renderVal(item, itemKey));
        });
        span.append("]");
        return span;
      }
      if (v && typeof v === "object") {
        const span = $("span", {}, "{");
        const entries = Object.entries(v);
        entries.forEach(([k, val], idx) => {
          if (idx > 0) span.append(", ");
          span.append($("span", { class: "nd-key", text: JSON.stringify(k) }), ": ", renderVal(val, k));
        });
        span.append("}");
        return span;
      }
      return document.createTextNode(String(v));
    };
    pre.append(renderVal(obj, ""));
    return pre;
  }

  const utf8Enc = new TextEncoder();

  async function selectLine(lineIdx, scroll = true) {
    if (lineIdx < 0 || lineIdx >= data.totalLines) return;
    selLineIdx = lineIdx;
    const k = Math.floor(lineIdx / lineChunkSize);
    const sh = await getLineShard(k);
    const loc = lineIdx % lineChunkSize;
    const w0 = sh.recs[loc * 2];
    const rk = w0 & 0xFF;
    const flags = (w0 >>> 8) & 0xFF;
    const rid = sh.recs[loc * 2 + 1];
    if (rk === 3) {
      const ek = Math.floor(rid / exprChunkSize);
      if (!exprShards[ek]) await getExprShard(ek);
      await ensureExprTreeLoaded([rid]);
    }
    if (scroll) vStream.scrollToRow(lineIdx, true);
    else vStream.draw();

    const startByte = sh.offsets[loc];
    const byteLen = sh.lens[loc];
    const lineText = reconstructLineText(rk, rid, sh, loc);
    const eol = (flags & 2 ? "\r" : "") + (flags & 1 ? "\n" : "");
    const lineBytes = utf8Enc.encode(lineText + eol);

    lineDetBody.textContent = "";
    const hdr = $(
      "div",
      { style: "display: flex; flex-wrap: wrap; gap: 8px; align-items: center; margin-bottom: 6px;" },
      $("strong", { text: `Line ${lineIdx + 1}` }),
      $("span", { class: "badge", text: `${hexPad(startByte)}..${hexPad(startByte + byteLen)} (${byteLen} bytes)` }),
      rk === 1 ? $("span", { class: "ref", text: `Name: ${nameStr(rid)}` }) : null,
      rk === 2 ? $("span", { class: "ref", text: `Level: ${levelStr(rid)}` }) : null,
      rk === 3 ? $("span", { class: "ref", text: `Expr: ${exprToText(rid, false).slice(0, 90)}` }) : null
    );
    lineDetBody.append(hdr, renderInteractiveRecord(rk, rid, lineText));

    // Byte-by-byte UTF-8 hex grid of this line
    const rows = [];
    for (let o = 0; o < lineBytes.length; o += 16) {
      const slice = lineBytes.subarray(o, Math.min(o + 16, lineBytes.length));
      const hex = [...slice].map(b => b.toString(16).padStart(2, "0")).join(" ");
      let asc = "";
      for (const b of slice) asc += b >= 32 && b < 127 ? String.fromCharCode(b) : ".";
      rows.push(`${hexPad(startByte + o, 6)}  ${hex.padEnd(47, " ")}  |${asc}|`);
    }
    lineDetBody.append(
      $("div", { class: "lbl", style: "margin-top: 8px;", text: "Byte-by-Byte Line Dump (UTF-8)" }),
      $("pre", { style: "max-height: 150px; font-size: 11.5px;", text: rows.join("\n") })
    );
  }

  async function handleStreamJump() {
    const q = streamJump.value.trim();
    if (!q) return;
    if (q.startsWith("L") || q.startsWith("l")) {
      const n = parseInt(q.slice(1), 10);
      if (n >= 1 && n <= data.totalLines) selectLine(n - 1, true);
    } else if (q.startsWith("ie:")) {
      await jumpToRecord("ie", parseInt(q.slice(3), 10));
    } else if (q.startsWith("in:")) {
      await jumpToRecord("in", parseInt(q.slice(3), 10));
    } else if (q.startsWith("il:")) {
      await jumpToRecord("il", parseInt(q.slice(3), 10));
    } else if (q.startsWith("0x")) {
      const target = parseInt(q, 16);
      await ensureAllLinesIndexed();
      for (let k = 0; k < lineShards.length; k++) {
        const sh = lineShards[k];
        for (let i = 0; i < sh.lens.length; i++) {
          if (target >= sh.offsets[i] && target < sh.offsets[i] + sh.lens[i]) {
            selectLine(k * lineChunkSize + i, true);
            return;
          }
        }
      }
    } else if (/^\d+$/.test(q)) {
      const n = parseInt(q, 10);
      if (n >= 1 && n <= data.totalLines) selectLine(n - 1, true);
    }
  }

  async function applyHash() {
    const h = decodeURIComponent(location.hash.slice(1));
    if (!h) {
      if (data.totalLines > 0) await selectLine(0, false);
      return;
    }
    if (h.startsWith("decl=")) {
      const nm = h.slice(5);
      const card = cards.find(c => c.d.name === nm);
      if (card) {
        if (card.el.hidden) {
          for (const [group, v, chips] of [
            ["kind", card.d.kind, kindChips],
            ["origin", origin(card.d), originChips],
          ]) {
            if (state[group].size && !state[group].has(v)) {
              const b = chips.find(x => x.getAttribute("data-value") === v);
              if (b) b.click();
            }
          }
          if (state.q) {
            search.value = "";
            state.q = "";
            applyDeclFilter();
          }
        }
        card.el.open = true;
        card.el.scrollIntoView({ block: "start" });
        await selectLine(card.d.lineIdx, true);
      }
    } else if (h.startsWith("line=")) {
      await selectLine(parseInt(h.slice(5), 10) - 1, true);
    } else if (h.startsWith("ie=")) {
      await jumpToRecord("ie", parseInt(h.slice(3), 10));
    } else if (h.startsWith("in=")) {
      await jumpToRecord("in", parseInt(h.slice(3), 10));
    } else if (h.startsWith("il=")) {
      await jumpToRecord("il", parseInt(h.slice(3), 10));
    }
  }

  applyDeclFilter();
  await applyHash();
  window.addEventListener("hashchange", applyHash);
})();
