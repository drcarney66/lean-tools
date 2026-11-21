// Shared utilities, data loader, cross-viewer link resolver, and term renderer.
"use strict";

window.LTV_DATA = window.LTV_DATA || {};

const $ = (tag, attrs = {}, ...kids) => {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (v === null || v === undefined) continue;
    if (k === "class") e.className = v;
    else if (k === "text") e.textContent = v;
    else if (k.startsWith("on")) e.addEventListener(k.slice(2), v);
    else e.setAttribute(k, v);
  }
  for (const k of kids) if (k != null) e.append(k);
  return e;
};

const store = {
  get(k, d) {
    try {
      const v = localStorage.getItem("leantools." + k);
      return v === null ? d : JSON.parse(v);
    } catch {
      return d;
    }
  },
  set(k, v) {
    try {
      localStorage.setItem("leantools." + k, JSON.stringify(v));
    } catch {}
  },
};

const KINDS = ["inductive", "constructor", "recursor", "def", "theorem", "axiom", "opaque", "quot"];
const BAD_AXIOMS = new Set(["Classical.choice", "sorryAx", "Lean.ofReduceBool", "Lean.trustCompiler"]);

const fmtNum = n => Number(n).toLocaleString("en-US");
const fmtBytes = n => {
  const v = Number(n);
  if (v < 1024) return `${v} B`;
  if (v < 1048576) return `${(v / 1024).toFixed(1)} KB`;
  return `${(v / 1048576).toFixed(2)} MB`;
};
const hexPad = (n, w = 4) => "0x" + BigInt(n).toString(16).padStart(w, "0");

const _loadedScripts = Object.create(null);
function loadData(key, relPath) {
  if (Object.prototype.hasOwnProperty.call(window.LTV_DATA, key)) {
    return Promise.resolve(window.LTV_DATA[key]);
  }
  if (_loadedScripts[relPath]) return _loadedScripts[relPath].then(() => window.LTV_DATA[key]);
  _loadedScripts[relPath] = new Promise((resolve, reject) => {
    const s = document.createElement("script");
    s.src = relPath;
    s.onload = () => resolve(window.LTV_DATA[key]);
    s.onerror = () => reject(new Error(`failed to load ${relPath}`));
    document.head.appendChild(s);
  });
  return _loadedScripts[relPath];
}

let _sitePromise = null;
function initSite() {
  if (_sitePromise) return _sitePromise;
  _sitePromise = Promise.all([
    loadData("manifest", "data/manifest.js"),
    loadData("owners", "data/owners.js").catch(() => ({ consts: {}, ir: {}, ndjson: {} })),
  ]).then(([manifest, owners]) => {
    const modMap = Object.create(null);
    for (const m of manifest.modules || []) modMap[m.module] = m;
    const constOwner = Object.assign(Object.create(null), owners?.consts || {});
    const irOwner = Object.assign(Object.create(null), owners?.ir || {});
    const ndjsonOwner = Object.assign(Object.create(null), owners?.ndjson || {});
    const site = { manifest, modMap, constOwner, irOwner, ndjsonOwner };
    window.LTV_SITE = site;
    return site;
  });
  return _sitePromise;
}

function decodeB64Bytes(b64) {
  if (!b64) return new Uint8Array(0);
  const bin = atob(b64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

function decodeB64U32(b64) {
  const bytes = decodeB64Bytes(b64);
  return new Uint32Array(bytes.buffer);
}

const _utf8Dec = new TextDecoder("utf-8", { fatal: false });
function utf8Slice(u8, start, end) {
  return _utf8Dec.decode(u8.subarray(start, end));
}

// Cross-viewer link builders
function moduleHref(mod, constName) {
  const q = `module.html?m=${encodeURIComponent(mod)}`;
  return constName ? `${q}#${encodeURIComponent(constName)}` : q;
}

function oleanHref(mod, opts = {}) {
  const params = new URLSearchParams({ m: mod });
  if (opts.part) params.set("part", opts.part);
  let hash = "";
  if (opts.constName) hash = `#const=${encodeURIComponent(opts.constName)}`;
  else if (opts.obj != null) hash = `#obj=${opts.partIdx ?? 0}:${opts.obj}`;
  else if (opts.off != null) hash = `#off=${opts.off}`;
  return `olean-bytes.html?${params.toString()}${hash}`;
}

function irHref(mod, opts = {}) {
  const params = new URLSearchParams({ m: mod });
  if (opts.part) params.set("part", opts.part);
  let hash = "";
  if (opts.decl) hash = `#decl=${encodeURIComponent(opts.decl)}`;
  else if (opts.obj != null) hash = `#obj=${opts.partIdx ?? 0}:${opts.obj}`;
  else if (opts.off != null) hash = `#off=${opts.off}`;
  return `ir-bytes.html?${params.toString()}${hash}`;
}

function ndjsonHref(exp, opts = {}) {
  const params = new URLSearchParams({ f: exp });
  let hash = "";
  if (opts.decl) hash = `#decl=${encodeURIComponent(opts.decl)}`;
  else if (opts.line != null) hash = `#line=${opts.line}`;
  else if (opts.ie != null) hash = `#ie=${opts.ie}`;
  else if (opts.inId != null) hash = `#in=${opts.inId}`;
  else if (opts.ilId != null) hash = `#il=${opts.ilId}`;
  return `ndjson.html?${params.toString()}${hash}`;
}

function resolveConstHref(name, hereSet, currentViewer = "module", currentTarget = "") {
  if (hereSet && hereSet.has(name)) {
    return currentViewer === "ndjson"
      ? `#decl=${encodeURIComponent(name)}`
      : `#${encodeURIComponent(name)}`;
  }
  const site = window.LTV_SITE;
  if (!site) return null;
  const owner = site.constOwner[name];
  if (owner && site.modMap[owner]) {
    if (site.modMap[owner].hasMod) return moduleHref(owner, name);
    if (site.modMap[owner].oleanBytes != null) return oleanHref(owner, { constName: name });
  }
  const nd = site.ndjsonOwner[name];
  if (nd && (currentViewer !== "ndjson" || nd !== currentTarget)) {
    return ndjsonHref(nd, { decl: name });
  }
  return null;
}

function resolveIrCalleeHref(name, hereDecls, currentMod) {
  if (hereDecls && hereDecls.has(name)) {
    return `#decl=${encodeURIComponent(name)}`;
  }
  const site = window.LTV_SITE;
  if (!site) return null;
  const irMod = site.irOwner[name];
  if (irMod && irMod !== currentMod) return irHref(irMod, { decl: name });
  const cMod = site.constOwner[name];
  if (cMod && site.modMap[cMod]?.hasMod) return moduleHref(cMod, name);
  return null;
}

function renderTopBar({ viewer, title, lib, modMeta, ndjsonMeta, source }) {
  const bar = document.getElementById("bar1");
  bar.textContent = "";
  const crumbs = $("div", { class: "crumbs" },
    $("a", { href: "index.html", text: "lean-tools" }),
    $("span", { class: "sep", text: "/" }),
    $("span", { text: title }));
  if (lib) crumbs.append($("span", { class: "lib-tag", text: lib }));
  bar.append(crumbs);

  if (viewer !== "index") {
    const tabs = $("div", { class: "nav-tabs" });
    const modName = modMeta?.module || (viewer !== "ndjson" ? title : null);
    const ndName = ndjsonMeta?.name || modMeta?.ndjson || (viewer === "ndjson" ? title : null);

    if (modName) {
      const hasMod = modMeta ? modMeta.hasMod : viewer === "module";
      const hasOlean = modMeta ? modMeta.oleanBytes != null : viewer === "olean";
      const hasIr = modMeta ? modMeta.irBytes != null : viewer === "ir";
      tabs.append(
        $("a", {
          class: "nav-tab" + (viewer === "module" ? " active" : !hasMod ? " disabled" : ""),
          href: hasMod ? moduleHref(modName) : "#",
          text: "Constants",
        }),
        $("a", {
          class: "nav-tab" + (viewer === "olean" ? " active" : !hasOlean ? " disabled" : ""),
          href: hasOlean ? oleanHref(modName) : "#",
          text: ".olean Bytes",
        }),
        $("a", {
          class: "nav-tab" + (viewer === "ir" ? " active" : !hasIr ? " disabled" : ""),
          href: hasIr ? irHref(modName) : "#",
          text: modMeta?.irInOlean ? ".ir (in .olean)" : ".ir Bytes",
        })
      );
    }
    if (ndName) {
      tabs.append(
        $("a", {
          class: "nav-tab" + (viewer === "ndjson" ? " active" : ""),
          href: ndjsonHref(ndName),
          text: ".ndjson",
        })
      );
    }
    bar.append(tabs);
  }
  if (source) {
    bar.append($("span", { class: "src", title: source, text: source }));
  }
}

// --- Term cleaning, layout, and linked rendering (shared by module.js & ndjson.js) ---

const HYG = /([^\s()\[\]{},:⟨⟩]+?)\._@(?:\.[^\s()\[\]{},:⟨⟩]*?)?\._hyg\.\d+/g;
const HYG_HEAD = new RegExp("^" + HYG.source);
const TOKEN = /[^\s()\[\]{},:⟨⟩]+/g;

function cleanParts(text) {
  const used = new Set(text.replace(HYG, " ").match(TOKEN) || []);
  const fresh = new Map();
  const parts = [];
  let last = 0;
  for (const m of text.matchAll(HYG)) {
    if (!fresh.has(m[0])) {
      let name = m[1];
      for (let i = 1; used.has(name); i++) name = `${m[1]}_${i}`;
      used.add(name);
      fresh.set(m[0], name);
    }
    parts.push(text.slice(last, m.index), { name: fresh.get(m[0]), orig: m[0] });
    last = m.index + m[0].length;
  }
  parts.push(text.slice(last));
  return parts;
}
const cleanText = text => cleanParts(text).map(p => (typeof p === "string" ? p : p.name)).join("");

const WIDTH = 100;
const CLOSE = new Map([["(", ")"], ["[", "]"], ["{", "}"]]);
const RAW_TOKEN = /[^\s()\[\]{}]+\.\{[^{}]*\}|[()\[\]{}]|[^\s()\[\]{}]+/g;

function parseTerm(text) {
  const root = { open: "", close: "", kids: [] };
  const stack = [root];
  for (const t of text.match(RAW_TOKEN) || []) {
    const top = stack[stack.length - 1];
    if (CLOSE.has(t)) {
      const g = { open: t, close: CLOSE.get(t), kids: [] };
      top.kids.push(g);
      stack.push(g);
    } else if (stack.length > 1 && t === top.close) stack.pop();
    else top.kids.push(t);
  }
  const measure = n =>
    typeof n === "string"
      ? n.length
      : (n.len =
          n.open.length +
          n.close.length +
          Math.max(0, n.kids.length - 1) +
          n.kids.reduce((s, k) => s + measure(k), 0));
  measure(root);
  return root;
}

const joinKids = parts => parts.reduce((s, p, i) => (i === 0 ? p : s + (p === "," ? "" : " ") + p), "");
const flat = n => (typeof n === "string" ? n : n.open + joinKids(n.kids.map(flat)) + n.close);
const NO_BREAK_BEFORE = new Set([",", "->", "=>", ":=", ":"]);

function renderTerm(n, col) {
  if (typeof n === "string") return n;
  if (col + n.len <= WIDTH) return flat(n);
  const indent = "\n" + " ".repeat(col + 2);
  let out = n.open;
  let cur = col + n.open.length;
  let first = true;
  for (const k of n.kids) {
    const len = typeof k === "string" ? k.length : k.len;
    if (first) first = false;
    else if (k === ",") {
    } else if (NO_BREAK_BEFORE.has(k)) {
      out += " ";
      cur += 1;
    } else if (cur + 1 + len > WIDTH) {
      out += indent;
      cur = col + 2;
    } else {
      out += " ";
      cur += 1;
    }
    const piece = renderTerm(k, cur);
    out += piece;
    const nl = piece.lastIndexOf("\n");
    cur = nl < 0 ? cur + piece.length : piece.length - nl - 1;
  }
  return out + n.close;
}
const layoutTerm = text => renderTerm(parseTerm(text), 0);

const KEYWORDS = new Set([
  "fun", "forall", "∀", "∃", "exists", "=>", "↦", "->", "→", "↔", "¬",
  "let", "have", "match", "with", "Sort", "Type", "Prop", ":=", "|",
]);
const TERM_TOKEN = /(\s+)|([()\[\]{}⟨⟩,])|([^\s()\[\]{}⟨⟩,]+\.\{[^{}]*\}|[^\s()\[\]{}⟨⟩,]+)/g;

function renderLinkedTerm({ text, raw, clean = true, uses = [], spans = [], resolveHref }) {
  const hyg = new Map();
  if (raw) {
    if (clean) {
      text = cleanParts(text)
        .map(p => {
          if (typeof p === "string") return p;
          hyg.set(p.name, { text: p.name, orig: p.orig });
          return p.name;
        })
        .join("");
    }
    text = layoutTerm(text);
  } else {
    for (const p of cleanParts(text)) {
      if (typeof p !== "string") hyg.set(p.orig, { text: clean ? p.name : p.orig, orig: p.orig });
    }
  }
  const at = new Map(spans.map(([o, , n]) => [o, n]));
  const out = $("pre");
  let plain = "";
  const emit = node => {
    if (plain) {
      out.append(plain);
      plain = "";
    }
    out.append(node);
  };
  const link = (name, label = name) =>
    $("a", { class: "tm", href: resolveHref(name), "data-tip": name, text: label });
  const variable = v => {
    const h = hyg.get(v);
    if (!h) plain += v;
    else if (h.text === h.orig) plain += v;
    else emit($("span", { class: "hyg", "data-tip": h.orig, text: h.text }));
  };
  const field = (f, off) => {
    plain += ".";
    if (at.has(off) && resolveHref(at.get(off))) {
      emit(link(at.get(off), f));
      return;
    }
    if (/^\d+$/.test(f)) {
      plain += f;
      return;
    }
    const found = uses.filter(u => u.endsWith("." + f));
    if (found.length === 1 && resolveHref(found[0])) emit(link(found[0], f));
    else if (found.length > 1) emit($("span", { class: "amb", "data-tip": "one of: " + found.join(", "), text: f }));
    else plain += f;
  };
  const fieldsFrom = (word, off, i) => {
    for (const f of word.slice(i + 1).split(".")) {
      field(f, off + i + 1);
      i += f.length + 1;
    }
  };
  for (const m of text.matchAll(TERM_TOKEN)) {
    const word = m[3];
    if (!word) {
      plain += m[0];
      continue;
    }
    const [, ex, name, univ] = /^(@?)(.*?)(\.\{.*\})?$/.exec(word);
    const hm = raw ? null : HYG_HEAD.exec(word);
    if (hyg.has(word)) variable(word);
    else if (hm) {
      variable(hm[0]);
      fieldsFrom(word, m.index, hm[0].length);
    } else if (resolveHref(name)) {
      plain += ex;
      emit(link(name));
      if (univ) emit($("span", { class: "univ", text: univ }));
    } else if (KEYWORDS.has(word)) emit($("span", { class: "kw", text: word }));
    else if (/^\.[^.{]/.test(word)) fieldsFrom(word, m.index, 0);
    else if (univ) {
      plain += ex + name;
      emit($("span", { class: "univ", text: univ }));
    } else if (word.includes(".")) {
      const parts = word.split(".");
      let i = parts.length - 1;
      while (i > 0 && !resolveHref(parts.slice(0, i).join("."))) i--;
      const head = parts.slice(0, Math.max(i, 1)).join(".");
      if (i > 0) emit(link(head));
      else variable(head);
      fieldsFrom(word, m.index, head.length);
    } else plain += word;
  }
  if (plain) out.append(plain);
  return out;
}

// Fast hover tooltips
function installTips() {
  const box = $("div", { class: "tip", role: "tooltip", hidden: "" });
  document.body.append(box);
  let cur = null;
  let timer = 0;
  const hide = () => {
    clearTimeout(timer);
    cur = null;
    box.hidden = true;
  };
  document.addEventListener("mouseover", e => {
    const t = e.target.closest ? e.target.closest("[data-tip]") : null;
    if (t === cur) return;
    hide();
    if (!t) return;
    cur = t;
    timer = setTimeout(() => {
      box.textContent = t.getAttribute("data-tip");
      box.hidden = false;
      const r = t.getBoundingClientRect();
      const b = box.getBoundingClientRect();
      const x = Math.max(8, Math.min(r.left, innerWidth - b.width - 8));
      const y = r.bottom + 4 + b.height > innerHeight - 8 ? r.top - b.height - 4 : r.bottom + 4;
      box.style.left = x + "px";
      box.style.top = y + "px";
    }, 80);
  });
  addEventListener("scroll", hide, true);
}
installTips();

// Reusable virtualized fixed-row-height scroller
class VirtualList {
  constructor(container, rowHeight, renderRow) {
    this.container = container;
    this.rowHeight = rowHeight;
    this.renderRow = renderRow;
    this.totalRows = 0;
    this.spacer = $("div", { class: "vscroll-spacer" });
    this.win = $("div", { class: "vscroll-win" });
    this.spacer.append(this.win);
    this.container.textContent = "";
    this.container.append(this.spacer);
    this._raf = 0;
    this.container.addEventListener("scroll", () => {
      if (!this._raf) {
        this._raf = requestAnimationFrame(() => {
          this._raf = 0;
          this.draw();
        });
      }
    });
    window.addEventListener("resize", () => this.draw());
  }

  setCount(n) {
    this.totalRows = n;
    this.spacer.style.height = n * this.rowHeight + "px";
    this.draw();
  }

  scrollToRow(idx, center = true) {
    const top = Math.max(0, idx * this.rowHeight - (center ? this.container.clientHeight * 0.35 : 0));
    this.container.scrollTop = top;
    this.draw();
  }

  draw() {
    const h = this.container.clientHeight || 600;
    const st = this.container.scrollTop;
    const overscan = 12;
    const first = Math.max(0, Math.floor(st / this.rowHeight) - overscan);
    const last = Math.min(this.totalRows, Math.ceil((st + h) / this.rowHeight) + overscan);
    this.win.style.transform = `translateY(${first * this.rowHeight}px)`;
    const frag = document.createDocumentFragment();
    for (let i = first; i < last; i++) frag.append(this.renderRow(i));
    this.win.textContent = "";
    this.win.append(frag);
  }
}
