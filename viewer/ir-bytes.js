// Byte-by-byte .ir / .ir.sig (or embedded .olean IR) + synchronized IR code viewer (?m=<Module>).
"use strict";

(async () => {
  const params = new URLSearchParams(location.search);
  const modName = params.get("m");
  if (!modName) {
    location.replace("index.html");
    return;
  }

  const site = await initSite();
  const modMeta = site.modMap[modName] || null;
  let data;
  try {
    data = await loadData("ir:" + modName, `data/ir/${encodeURIComponent(modName)}.js`);
  } catch (err) {
    renderTopBar({ viewer: "ir", title: modName, modMeta });
    document.getElementById("codeBody").append($("div", { class: "empty", text: String(err) }));
    return;
  }

  document.title = `${modName} · .ir bytes`;
  renderTopBar({
    viewer: "ir",
    title: data.mod,
    lib: data.lib,
    modMeta,
    source: data.parts[data.parts.length - 1]?.file,
  });

  const semKinds = data.semKinds || [];
  const strings = data.strings || [];

  const parts = data.parts.map((raw, partIdx) => {
    const bytes = decodeB64Bytes(raw.bytesB64);
    const dv = new DataView(bytes.buffer);
    const objU32 = decodeB64U32(raw.objTableB64);
    const count = objU32.length / 4;
    const objects = new Array(count);
    const byteMap = new Int32Array(bytes.length).fill(-1);
    const byteRole = new Uint8Array(bytes.length);
    for (let i = 0; i < Math.min(96, bytes.length); i++) byteRole[i] = 1;

    for (let idx = 0; idx < count; idx++) {
      const off = objU32[idx * 4];
      const len = objU32[idx * 4 + 1];
      const meta = objU32[idx * 4 + 2];
      const lblIdx = objU32[idx * 4 + 3];
      const semKindIdx = (meta >>> 16) & 0xFFFF;
      const tag = (meta >>> 8) & 0xFF;
      const other = meta & 0xFF;
      const rc = dv.getInt32(off, true);
      const csSz = dv.getUint16(off + 4, true);

      const obj = {
        partIdx,
        idx,
        off,
        len,
        end: off + len,
        rc,
        csSz,
        other,
        tag,
        semKind: semKinds[semKindIdx] || "Unknown",
        label: lblIdx === 0xFFFFFFFF ? "" : strings[lblIdx] || "",
      };
      objects[idx] = obj;
      for (let b = off; b < obj.end; b++) byteMap[b] = idx;
      for (let b = off; b < Math.min(off + 8, obj.end); b++) byteRole[b] = 2;

      if (tag <= 243) {
        const ptrEnd = Math.min(off + 8 + 8 * other, obj.end);
        for (let wOff = off + 8; wOff < ptrEnd; wOff += 8) {
          const w = dv.getBigUint64(wOff, true);
          const role = (w & 1n) === 0n && w !== 0n ? 3 : 4;
          for (let b = wOff; b < wOff + 8; b++) byteRole[b] = role;
        }
        const rawEnd = Math.min(off + Math.max(csSz, 8 + 8 * other), obj.end);
        for (let b = ptrEnd; b < rawEnd; b++) byteRole[b] = 4;
      } else if (tag === 246) {
        for (let b = off + 8; b < Math.min(off + 24, obj.end); b++) byteRole[b] = 6;
        for (let wOff = off + 24; wOff + 8 <= obj.end; wOff += 8) {
          const w = dv.getBigUint64(wOff, true);
          const role = (w & 1n) === 0n && w !== 0n ? 3 : 4;
          for (let b = wOff; b < wOff + 8; b++) byteRole[b] = role;
        }
      } else if (tag === 248) {
        for (let b = off + 8; b < Math.min(off + 24, obj.end); b++) byteRole[b] = 6;
        const nElems = Number(dv.getBigUint64(off + 8, true));
        const payEnd = Math.min(off + 24 + Math.max(other, 1) * nElems, obj.end);
        for (let b = off + 24; b < payEnd; b++) byteRole[b] = 4;
      } else if (tag === 249) {
        for (let b = off + 8; b < Math.min(off + 32, obj.end); b++) byteRole[b] = 6;
        const sz = Number(dv.getBigUint64(off + 8, true));
        const strEnd = Math.min(off + 32 + sz, obj.end);
        for (let b = off + 32; b < strEnd; b++) byteRole[b] = 5;
      } else if (tag === 250) {
        for (let b = off + 8; b < Math.min(off + 24, obj.end); b++) byteRole[b] = 6;
        for (let b = off + 24; b < obj.end; b++) byteRole[b] = 4;
      } else if (tag === 251 || tag === 252) {
        const w = dv.getBigUint64(off + 8, true);
        const role = (w & 1n) === 0n && w !== 0n ? 3 : 4;
        for (let b = off + 8; b < Math.min(off + 16, obj.end); b++) byteRole[b] = role;
      }
    }
    const baseBig = BigInt(raw.baseHex);
    return {
      partIdx,
      part: raw.part,
      file: raw.file,
      header: raw.header,
      bytes,
      dv,
      baseBig,
      endBig: baseBig + BigInt(bytes.length),
      rootRef: raw.rootRef,
      objects,
      byteMap,
      byteRole,
    };
  });

  function resolvePtr(w) {
    if ((w & 1n) === 1n) return { kind: "scalar", val: w >> 1n };
    if (w === 0n) return { kind: "null" };
    for (let i = parts.length - 1; i >= 0; i--) {
      const p = parts[i];
      if (w >= p.baseBig && w < p.endBig) {
        const off = Number(w - p.baseBig);
        const idx = p.byteMap[off];
        if (idx >= 0 && p.objects[idx].off === off) return { kind: "obj", partIdx: i, idx, off };
        return { kind: "inrange", partIdx: i, off, raw: w };
      }
    }
    return { kind: "ext", raw: w };
  }

  const refsTo = parts.map(p => p.objects.map(() => []));
  for (const p of parts) {
    for (const obj of p.objects) {
      if (obj.tag <= 243) {
        for (let k = 0; k < obj.other; k++) {
          const t = resolvePtr(p.dv.getBigUint64(obj.off + 8 + 8 * k, true));
          if (t.kind === "obj") refsTo[t.partIdx][t.idx].push({ partIdx: p.partIdx, idx: obj.idx, field: `ptr[${k}]` });
        }
      } else if (obj.tag === 246) {
        const len = (obj.len - 24) / 8;
        for (let k = 0; k < len; k++) {
          const t = resolvePtr(p.dv.getBigUint64(obj.off + 24 + 8 * k, true));
          if (t.kind === "obj") refsTo[t.partIdx][t.idx].push({ partIdx: p.partIdx, idx: obj.idx, field: `[${k}]` });
        }
      } else if (obj.tag === 251 || obj.tag === 252) {
        const t = resolvePtr(p.dv.getBigUint64(obj.off + 8, true));
        if (t.kind === "obj") refsTo[t.partIdx][t.idx].push({ partIdx: p.partIdx, idx: obj.idx, field: "value" });
      }
    }
  }

  const ROLE_CLS = ["pad", "fhdr", "ohdr", "ptr", "scalar", "str", "arr"];
  const ROLE_NAME = ["padding", "file header", "object header", "pointer word", "scalar / payload", "UTF-8 string", "metadata"];
  const defaultPart = parts.findIndex(p => p.part === (params.get("part") || "ir"));
  let curPart = defaultPart >= 0 ? defaultPart : parts.length - 1;
  let selMode = "header";
  let selPart = curPart;
  let selObjIdx = -1;
  let sideTab = "decls";
  let sideQuery = "";
  let highlightedVar = null;

  const decls = data.decls || [];
  const hereDeclSet = new Set(decls.map(d => d.name));
  const declByObj = Object.create(null);
  const opRowByObj = Object.create(null);

  const bar2 = document.getElementById("bar2");
  const partBtns = parts.map((p, i) =>
    $("button", {
      class: "btn",
      type: "button",
      text: `.${p.part} (${fmtBytes(p.bytes.length)}, ${fmtNum(p.objects.length)} objs)`,
      onclick: () => switchPart(i),
    })
  );
  const jumpInp = $("input", {
    class: "inp",
    style: "max-width: 190px; flex: 0 1 190px;",
    placeholder: "jump 0xoff or 0xvaddr",
  });
  const jumpBtn = $("button", { class: "btn", type: "button", text: "Go", onclick: handleJump });
  jumpInp.addEventListener("keydown", e => { if (e.key === "Enter") handleJump(); });
  const legend = $(
    "div",
    { class: "legend", style: "margin-left: auto;" },
    data.irInOlean ? $("span", { class: "badge", text: "embedded in .olean" }) : null,
    $("span", { style: "background: var(--b-fhdr)", text: "file hdr" }),
    $("span", { style: "background: var(--b-ohdr)", text: "obj hdr" }),
    $("span", { style: "background: var(--b-ptr)", text: "pointer" }),
    $("span", { style: "background: var(--b-scalar)", text: "scalar" }),
    $("span", { style: "background: var(--b-str)", text: "string" })
  );
  bar2.append(...partBtns, jumpInp, jumpBtn, legend);

  const sideHead = document.getElementById("sideHead");
  const sideBody = document.getElementById("sideBody");
  const codeHead = document.getElementById("codeHead");
  const codeBody = document.getElementById("codeBody");
  const hexHead = document.getElementById("hexHead");
  const hexBody = document.getElementById("hexBody");
  const detBody = document.getElementById("detBody");

  function byteTip(part, b) {
    const va = "0x" + (part.baseBig + BigInt(b)).toString(16);
    const val = part.bytes[b];
    if (b < 96) return `${hexPad(b)} (${va}) · 0x${val.toString(16).padStart(2, "0")} · file header`;
    const oi = part.byteMap[b];
    if (oi < 0) return `${hexPad(b)} (${va}) · 0x${val.toString(16).padStart(2, "0")}`;
    const obj = part.objects[oi];
    return `${hexPad(b)} (${va}) · 0x${val.toString(16).padStart(2, "0")} · ${obj.semKind} @${hexPad(obj.off)}${obj.label ? " · " + obj.label : ""} · ${ROLE_NAME[part.byteRole[b]] || "byte"}`;
  }

  const vHex = new VirtualList(hexBody, 24, rowIdx => {
    const part = parts[curPart];
    const startOff = rowIdx * 16;
    const endOff = Math.min(startOff + 16, part.bytes.length);
    const oiStart = startOff >= 96 ? part.byteMap[startOff] : -1;
    const isObjStart = startOff === 0 || (oiStart >= 0 && part.objects[oiStart].off === startOff);

    const row = $("div", { class: "hex-row" + (isObjStart ? " obj-start" : "") });
    row.append(
      $("span", { class: "hex-off", text: hexPad(startOff, 6) }),
      $("span", { class: "hex-va", text: "0x" + (part.baseBig + BigInt(startOff)).toString(16) })
    );
    const wordsBox = $("div", { class: "hex-words" });
    const selObj = selMode === "obj" && selPart === curPart && selObjIdx >= 0 ? part.objects[selObjIdx] : null;
    for (let w = 0; w < 2; w++) {
      const wBox = $("div", { class: "hex-word" });
      for (let j = 0; j < 8; j++) {
        const b = startOff + w * 8 + j;
        if (b >= endOff) break;
        const roleCls = ROLE_CLS[part.byteRole[b]] || "pad";
        const inSel = (selMode === "header" && b < 96) || (selObj && b >= selObj.off && b < selObj.end);
        const cell = $("span", {
          class: `hb ${roleCls}${inSel ? " sel" : ""}`,
          text: part.bytes[b].toString(16).padStart(2, "0"),
          "data-tip": "",
        });
        cell.addEventListener("mouseenter", () => cell.setAttribute("data-tip", byteTip(part, b)));
        cell.addEventListener("click", () => selectByte(curPart, b));
        wBox.append(cell);
      }
      wordsBox.append(wBox);
    }
    let ascii = "";
    for (let b = startOff; b < endOff; b++) {
      const v = part.bytes[b];
      ascii += v >= 32 && v < 127 ? String.fromCharCode(v) : ".";
    }
    let note = "";
    if (startOff === 0) note = "File Header (96B)";
    else if (isObjStart && oiStart >= 0) {
      const o = part.objects[oiStart];
      note = `${o.semKind}${o.label ? " · " + o.label : ""} (${o.len}B)`;
    } else if (oiStart >= 0) {
      const o = part.objects[oiStart];
      note = `↳ ${o.semKind} @${hexPad(o.off)}`;
    }
    row.append(
      wordsBox,
      $("span", { class: "hex-ascii", text: ascii }),
      $("span", { class: "hex-note" + (isObjStart ? " start" : ""), text: note })
    );
    return row;
  });

  function switchPart(partIdx) {
    curPart = partIdx;
    partBtns.forEach((b, i) => b.classList.toggle("active", i === curPart));
    const p = parts[curPart];
    hexHead.textContent = `.${p.part} · ${fmtNum(p.bytes.length)} bytes · base ${hexPad(p.baseBig, 12)}`;
    vHex.setCount(Math.ceil(p.bytes.length / 16));
    vHex.draw();
  }

  function selectByte(partIdx, byteOff) {
    if (byteOff < 96) {
      selectHeader(partIdx, true);
      return;
    }
    const oi = parts[partIdx].byteMap[byteOff];
    if (oi >= 0) selectObject(partIdx, oi, false);
  }

  function selectHeader(partIdx, scroll) {
    selMode = "header";
    selPart = partIdx;
    selObjIdx = -1;
    if (curPart !== partIdx) switchPart(partIdx);
    else vHex.draw();
    if (scroll) vHex.scrollToRow(0, false);
    syncIrHighlight();
    renderDetails();
    history.replaceState(null, "", "#off=0x0");
  }

  function selectObject(partIdx, objIdx, scroll = true, updateHash = true) {
    selMode = "obj";
    selPart = partIdx;
    selObjIdx = objIdx;
    if (curPart !== partIdx) switchPart(partIdx);
    else vHex.draw();
    const obj = parts[partIdx].objects[objIdx];
    if (scroll && obj) vHex.scrollToRow(Math.floor(obj.off / 16), true);
    syncIrHighlight();
    renderDetails();
    if (updateHash && obj) history.replaceState(null, "", `#obj=${partIdx}:${objIdx}`);
  }

  let activeIrRow = null;
  function syncIrHighlight() {
    if (activeIrRow) activeIrRow.classList.remove("sel");
    activeIrRow = null;
    if (selMode !== "obj") return;
    const key = `${selPart}:${selObjIdx}`;
    const el = opRowByObj[key] || declByObj[key];
    if (el) {
      el.classList.add("sel");
      activeIrRow = el;
    }
  }

  function highlightVar(declEl, varName) {
    highlightedVar = highlightedVar === varName ? null : varName;
    for (const span of declEl.querySelectorAll(".ir-var")) {
      span.classList.toggle("hi", highlightedVar != null && span.getAttribute("data-v") === highlightedVar);
    }
  }

  function renderTokens(declEl, toks) {
    const frag = document.createDocumentFragment();
    for (const tok of toks) {
      if (typeof tok === "string") {
        frag.append(tok);
        continue;
      }
      const [tk, val] = tok;
      if (tk === 0) {
        frag.append($("span", { class: "ir-kw", text: val }));
      } else if (tk === 1) {
        frag.append(
          $("span", {
            class: "ir-var",
            "data-v": val,
            text: val,
            onclick: e => {
              e.stopPropagation();
              highlightVar(declEl, val);
            },
          })
        );
      } else if (tk === 2) {
        frag.append(
          $("span", {
            class: "ir-jp",
            text: val,
            onclick: e => {
              e.stopPropagation();
              const target = declEl.querySelector(`[data-jp="${CSS.escape(val)}"]`);
              if (target) target.scrollIntoView({ block: "center" });
            },
          })
        );
      } else if (tk === 3) {
        const href = resolveIrCalleeHref(val, hereDeclSet, modName);
        if (href) {
          frag.append(
            $("a", {
              class: "ir-fun",
              href,
              "data-tip": `callee: ${val}`,
              text: val,
              onclick: e => {
                e.stopPropagation();
                if (href.startsWith("#decl=")) {
                  e.preventDefault();
                  jumpToDecl(val);
                }
              },
            })
          );
        } else {
          frag.append($("span", { style: "color: var(--accent);", text: val }));
        }
      } else if (tk === 4) {
        const href = resolveConstHref(val, null, "ir", modName);
        if (href) {
          frag.append(
            $("a", {
              class: "ir-const",
              href,
              "data-tip": `constant: ${val}`,
              text: val,
              onclick: e => e.stopPropagation(),
            })
          );
        } else {
          frag.append($("span", { style: "color: var(--k-theorem);", text: val }));
        }
      } else if (tk === 5) {
        frag.append($("span", { class: "ir-meta", text: val }));
      }
    }
    return frag;
  }

  const declElements = Object.create(null);
  function renderCodePane() {
    codeHead.textContent = `Lean IR Declarations (${decls.length})`;
    codeBody.textContent = "";
    if (!decls.length) {
      codeBody.append($("div", { class: "empty", text: "No IR declarations in this module (see Imports/Inits or raw objects)." }));
      return;
    }
    for (const d of decls) {
      const box = $("div", { class: "ir-decl", id: "decl-" + d.name });
      declElements[d.name] = box;

      const hdr = $("div", {
        class: "ir-decl-hdr",
        onclick: () => selectObject(d.obj[0], d.obj[1], true),
      });
      hdr.append($("span", { class: "ir-kw", text: d.kind === "extern" ? "extern" : "def" }));
      const ch = resolveConstHref(d.name, null, "ir", modName);
      hdr.append(
        ch
          ? $("a", { class: "tm", href: ch, text: d.name, onclick: e => e.stopPropagation() })
          : $("span", { text: d.name })
      );
      for (const [vn, borrow, tyS] of d.params) {
        hdr.append(" (");
        if (borrow) hdr.append($("span", { class: "ir-kw", text: "@& " }));
        hdr.append($("span", { class: "ir-var", "data-v": vn, text: vn, onclick: e => { e.stopPropagation(); highlightVar(box, vn); } }));
        hdr.append(" : ", $("span", { class: "ir-meta", text: tyS }), ")");
      }
      hdr.append(" : ", $("span", { class: "ir-meta", text: d.retTy }));
      hdr.append($("span", { class: "sub", text: hexPad(parts[d.obj[0]].objects[d.obj[1]].off) }));
      declByObj[`${d.obj[0]}:${d.obj[1]}`] = hdr;
      box.append(hdr);

      if (d.sorryDep) {
        box.append($("div", { class: "stats", text: `sorryDep: ${d.sorryDep}` }));
      }
      if (d.externs && d.externs.length) {
        for (const [bk, desc] of d.externs) {
          box.append($("div", { class: "ir-row" }, $("span", { class: "ir-off", text: bk }), $("span", { class: "ir-meta", text: desc })));
        }
      }
      for (const [indent, opPart, opIdx, opKind, toks] of d.ops || []) {
        const offText = opPart >= 0 ? hexPad(parts[opPart].objects[opIdx].off) : "—";
        const row = $("div", {
          class: "ir-row",
          onclick: () => {
            if (opPart >= 0) selectObject(opPart, opIdx, true);
          },
        });
        if (opKind === "jdecl" && toks.length >= 3 && Array.isArray(toks[2]) && toks[2][0] === 2) {
          row.setAttribute("data-jp", toks[2][1]);
        }
        row.append(
          $("span", { class: "ir-off", text: offText }),
          $("span", { style: `padding-left: ${indent * 14}px;` }, renderTokens(box, toks))
        );
        if (opPart >= 0) opRowByObj[`${opPart}:${opIdx}`] = row;
        box.append(row);
      }
      codeBody.append(box);
    }
  }

  function jumpToDecl(name) {
    const d = decls.find(x => x.name === name);
    if (!d) return;
    const el = declElements[name];
    if (el) el.scrollIntoView({ block: "start" });
    selectObject(d.obj[0], d.obj[1], true, false);
    history.replaceState(null, "", `#decl=${encodeURIComponent(name)}`);
  }

  function ptrNode(w) {
    const t = resolvePtr(w);
    if (t.kind === "scalar") return $("span", { class: "ref", text: `Scalar(${t.val.toString()})` });
    if (t.kind === "null") return $("span", { class: "ref", text: "Null (0x0)" });
    if (t.kind === "obj") {
      const target = parts[t.partIdx].objects[t.idx];
      const pTag = parts.length > 1 ? `${parts[t.partIdx].part}:` : "";
      const lbl = target.label ? ` · ${target.label}` : "";
      return $("a", {
        class: "ref",
        href: `#obj=${t.partIdx}:${t.idx}`,
        text: `→ ${pTag}${hexPad(target.off)} (${target.semKind}${lbl})`,
        onclick: e => {
          e.preventDefault();
          selectObject(t.partIdx, t.idx, true);
        },
      });
    }
    return $("span", { class: "ref", text: `External(0x${w.toString(16)})` });
  }

  function byteHexRun(u8, start, end) {
    const out = [];
    for (let i = start; i < end; i++) out.push(u8[i].toString(16).padStart(2, "0"));
    return out.join(" ");
  }

  function renderDetails() {
    detBody.textContent = "";
    const p = parts[selPart];
    if (selMode === "header") {
      detBody.append(
        $("h3", { style: "margin: 0 0 8px", text: `File Header (.${p.part})` }),
        $(
          "table",
          { class: "fld-table" },
          $("thead", {}, $("tr", {}, $("th", { text: "Bytes" }), $("th", { text: "Field" }), $("th", { text: "Value" }))),
          $(
            "tbody",
            {},
            $("tr", {}, $("td", { text: "0x00..0x05" }), $("td", { text: "magic" }), $("td", { text: utf8Slice(p.bytes, 0, 5) })),
            $("tr", {}, $("td", { text: "0x05..0x07" }), $("td", { text: "ver / flags" }), $("td", { text: `${p.header.version} / 0x${p.header.flags.toString(16)}` })),
            $("tr", {}, $("td", { text: "0x07..0x28" }), $("td", { text: "leanVersion" }), $("td", { text: p.header.leanVersion })),
            $("tr", {}, $("td", { text: "0x50..0x58" }), $("td", { text: "base" }), $("td", { text: "0x" + p.baseBig.toString(16) })),
            $("tr", {}, $("td", { text: "0x58..0x60" }), $("td", { text: "root" }), $("td", {}, ptrNode(p.dv.getBigUint64(88, true))))
          )
        )
      );
      return;
    }
    const obj = p.objects[selObjIdx];
    if (!obj) return;
    const va = "0x" + (p.baseBig + BigInt(obj.off)).toString(16);
    detBody.append(
      $("div", { style: "display: flex; flex-wrap: wrap; gap: 6px; align-items: center; margin-bottom: 4px;" },
        $("strong", { style: "font: 600 14px var(--mono)", text: obj.semKind }),
        $("span", { class: "badge", text: `.${p.part} #${obj.idx}` }),
        $("span", { class: "badge", text: `${obj.len} bytes` })),
      obj.label ? $("div", { style: "font: 12.5px var(--mono); color: var(--accent); margin-bottom: 4px;", text: obj.label }) : null,
      $("div", { class: "stats", text: `File ${hexPad(obj.off)}..${hexPad(obj.end)} · VAddr ${va}` })
    );

    const hdrTable = $(
      "table",
      { class: "fld-table" },
      $("thead", {}, $("tr", {}, $("th", { text: "Off" }), $("th", { text: "Field" }), $("th", { text: "Hex" }), $("th", { text: "Value" }))),
      $(
        "tbody",
        {},
        $("tr", {}, $("td", { text: "+0..+4" }), $("td", { text: "m_rc" }), $("td", { text: byteHexRun(p.bytes, obj.off, obj.off + 4) }), $("td", { text: String(obj.rc) })),
        $("tr", {}, $("td", { text: "+4..+6" }), $("td", { text: "m_cs_sz" }), $("td", { text: byteHexRun(p.bytes, obj.off + 4, obj.off + 6) }), $("td", { text: String(obj.csSz) })),
        $("tr", {}, $("td", { text: "+6" }), $("td", { text: "m_other" }), $("td", { text: byteHexRun(p.bytes, obj.off + 6, obj.off + 7) }), $("td", { text: String(obj.other) })),
        $("tr", {}, $("td", { text: "+7" }), $("td", { text: "m_tag" }), $("td", { text: byteHexRun(p.bytes, obj.off + 7, obj.off + 8) }), $("td", { text: String(obj.tag) }))
      )
    );
    detBody.append($("div", { class: "lbl", text: "Object Header" }), hdrTable);

    const fBody = $("tbody");
    const addField = (rel, name, hx, node) => {
      fBody.append($("tr", {}, $("td", { text: rel }), $("td", { text: name }), $("td", { text: hx }), $("td", {}, node)));
    };
    if (obj.tag <= 243) {
      for (let k = 0; k < obj.other; k++) {
        const fo = obj.off + 8 + 8 * k;
        addField(`+${8 + 8 * k}..+${16 + 8 * k}`, `ptr[${k}]`, byteHexRun(p.bytes, fo, fo + 8), ptrNode(p.dv.getBigUint64(fo, true)));
      }
      const scStart = 8 + 8 * obj.other;
      const scEnd = Math.max(obj.csSz, scStart);
      if (scEnd > scStart) {
        addField(`+${scStart}..+${scEnd}`, "scalars", byteHexRun(p.bytes, obj.off + scStart, obj.off + scEnd), document.createTextNode(`${scEnd - scStart}B`));
      }
    } else if (obj.tag === 246) {
      const sz = Number(p.dv.getBigUint64(obj.off + 8, true));
      addField("+8..+16", "m_size", byteHexRun(p.bytes, obj.off + 8, obj.off + 16), document.createTextNode(String(sz)));
      for (let k = 0; k < Math.min(sz, 160); k++) {
        const eo = obj.off + 24 + 8 * k;
        addField(`+${24 + 8 * k}`, `elem[${k}]`, byteHexRun(p.bytes, eo, eo + 8), ptrNode(p.dv.getBigUint64(eo, true)));
      }
    } else if (obj.tag === 249) {
      const sz = Number(p.dv.getBigUint64(obj.off + 8, true));
      const txt = utf8Slice(p.bytes, obj.off + 32, Math.min(obj.off + 32 + Math.max(0, sz - 1), obj.end));
      addField("+32..", "utf8", byteHexRun(p.bytes, obj.off + 32, Math.min(obj.end, obj.off + 80)), $("code", { text: JSON.stringify(txt) }));
    }
    detBody.append(
      $("div", { class: "lbl", text: "Payload Layout" }),
      $("table", { class: "fld-table" }, $("thead", {}, $("tr", {}, $("th", { text: "Rel" }), $("th", { text: "Field" }), $("th", { text: "Hex" }), $("th", { text: "Decoded" }))), fBody)
    );

    const refs = refsTo[selPart][selObjIdx];
    detBody.append($("div", { class: "lbl", text: `Referenced By (${refs.length})` }));
    const rBox = $("div", { class: "refs" });
    for (const rf of refs.slice(0, 80)) {
      const srcObj = parts[rf.partIdx].objects[rf.idx];
      rBox.append(
        $("a", {
          class: "ref",
          href: `#obj=${rf.partIdx}:${rf.idx}`,
          text: `${parts.length > 1 ? parts[rf.partIdx].part + ":" : ""}${hexPad(srcObj.off)} (${srcObj.semKind}).${rf.field}`,
          onclick: e => {
            e.preventDefault();
            selectObject(rf.partIdx, rf.idx, true);
          },
        })
      );
    }
    detBody.append(rBox);
  }

  function buildSidebar() {
    sideHead.textContent = "";
    const strip = $("div", { class: "tabstrip" });
    for (const [id, lbl] of [
      ["decls", `Decls (${decls.length})`],
      ["inits", `Inits (${(data.inits || []).length})`],
      ["imports", `Imports (${(data.imports || []).length})`],
      ["objects", "Objects"],
    ]) {
      strip.append(
        $("button", {
          type: "button",
          "aria-selected": String(sideTab === id),
          text: lbl,
          onclick: () => {
            sideTab = id;
            buildSidebar();
          },
        })
      );
    }
    const qInp = $("input", {
      type: "search",
      class: "inp",
      placeholder: "filter...",
      value: sideQuery,
      style: "width: 100%; padding: 3px 8px; font-size: 12px;",
    });
    qInp.addEventListener("input", () => {
      sideQuery = qInp.value.toLowerCase();
      renderSideList();
    });
    sideHead.append(strip, qInp);
    renderSideList();
  }

  function renderSideList() {
    sideBody.textContent = "";
    if (sideTab === "decls") {
      for (const d of decls) {
        if (sideQuery && !d.name.toLowerCase().includes(sideQuery)) continue;
        sideBody.append(
          $("div", {
            class: "list-row" + (selMode === "obj" && selPart === d.obj[0] && selObjIdx === d.obj[1] ? " sel" : ""),
            onclick: () => jumpToDecl(d.name),
          },
          $("span", { class: "badge", text: d.kind === "extern" ? "ext" : "fn" }),
          $("span", { text: d.name, style: "overflow: hidden; text-overflow: ellipsis;" }),
          $("span", { class: "sub", text: hexPad(parts[d.obj[0]].objects[d.obj[1]].off) }))
        );
      }
    } else if (sideTab === "inits") {
      for (const [a, b, pi, oi] of data.inits || []) {
        if (sideQuery && !a.toLowerCase().includes(sideQuery) && !b.toLowerCase().includes(sideQuery)) continue;
        sideBody.append(
          $("div", {
            class: "list-row",
            onclick: () => selectObject(pi, oi, true),
          },
          $("span", { class: "badge", text: "init" }),
          $("span", { text: `${a} → ${b}`, style: "overflow: hidden; text-overflow: ellipsis;" }))
        );
      }
    } else if (sideTab === "imports") {
      for (const [mn, pi, oi] of data.imports || []) {
        if (sideQuery && !mn.toLowerCase().includes(sideQuery)) continue;
        sideBody.append(
          $("div", { class: "list-row", onclick: () => selectObject(pi, oi, true) },
            $("span", { text: mn, style: "overflow: hidden; text-overflow: ellipsis;" }),
            site.modMap[mn]?.irBytes != null
              ? $("a", { class: "jump-pill sub", href: irHref(mn), text: "open", onclick: e => e.stopPropagation() })
              : null)
        );
      }
    } else {
      const objs = parts[curPart].objects.filter(o => !sideQuery || o.semKind.toLowerCase().includes(sideQuery) || o.label.toLowerCase().includes(sideQuery));
      const list = new VirtualList(sideBody, 26, i => {
        const o = objs[i];
        return $(
          "div",
          {
            class: "list-row",
            style: "height: 26px;",
            onclick: () => selectObject(curPart, o.idx, true),
          },
          $("span", { class: "badge", text: o.semKind }),
          $("span", { text: o.label || hexPad(o.off), style: "overflow: hidden; text-overflow: ellipsis;" }),
          $("span", { class: "sub", text: hexPad(o.off) })
        );
      });
      list.setCount(objs.length);
    }
  }

  function handleJump() {
    const raw = jumpInp.value.trim();
    if (!raw) return;
    let val;
    try {
      val = raw.startsWith("0x") || raw.startsWith("0X") ? BigInt(raw) : BigInt("0x" + raw);
    } catch {
      return;
    }
    const p = parts[curPart];
    if (val >= p.baseBig && val < p.endBig) {
      selectByte(curPart, Number(val - p.baseBig));
      vHex.scrollToRow(Math.floor(Number(val - p.baseBig) / 16), true);
      return;
    }
    const t = resolvePtr(val);
    if (t.kind === "obj") {
      selectObject(t.partIdx, t.idx, true);
      return;
    }
    const off = Number(val);
    if (off >= 0 && off < p.bytes.length) {
      selectByte(curPart, off);
      vHex.scrollToRow(Math.floor(off / 16), true);
    }
  }

  function applyHash() {
    const h = decodeURIComponent(location.hash.slice(1));
    if (!h) {
      if (decls.length) jumpToDecl(decls[0].name);
      else if (parts[curPart].rootRef) selectObject(parts[curPart].rootRef[0], parts[curPart].rootRef[1], false, false);
      else selectHeader(curPart, false);
      return;
    }
    if (h.startsWith("decl=")) jumpToDecl(h.slice(5));
    else if (h.startsWith("obj=")) {
      const [ps, os] = h.slice(4).split(":");
      if (parts[Number(ps)]?.objects[Number(os)]) selectObject(Number(ps), Number(os), true, false);
    } else if (h.startsWith("off=")) {
      const off = parseInt(h.slice(4), 16);
      if (!Number.isNaN(off) && off < parts[curPart].bytes.length) {
        selectByte(curPart, off);
        vHex.scrollToRow(Math.floor(off / 16), true);
      }
    }
  }

  switchPart(curPart);
  renderCodePane();
  buildSidebar();
  applyHash();
  window.addEventListener("hashchange", applyHash);
})();
