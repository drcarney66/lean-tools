// Byte-by-byte .olean / .olean.server / .olean.private inspector (?m=<Module>).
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
    data = await loadData("olean:" + modName, `data/olean/${encodeURIComponent(modName)}.js`);
  } catch (err) {
    renderTopBar({ viewer: "olean", title: modName, modMeta });
    document.getElementById("detBody").textContent = String(err);
    return;
  }

  document.title = `${modName} · .olean bytes`;
  renderTopBar({
    viewer: "olean",
    title: data.mod,
    lib: data.lib,
    modMeta,
    source: data.parts[0]?.file,
  });

  const semKinds = data.semKinds || [];
  const strings = data.strings || [];

  // Decode each part's bytes and object table once
  const parts = data.parts.map((raw, partIdx) => {
    const bytes = decodeB64Bytes(raw.bytesB64);
    const dv = new DataView(bytes.buffer);
    const objU32 = decodeB64U32(raw.objTableB64);
    const count = objU32.length / 4;
    const objects = new Array(count);
    const byteMap = new Int32Array(bytes.length).fill(-1);
    const byteRole = new Uint8Array(bytes.length); // 0=pad, 1=fhdr, 2=ohdr, 3=ptr, 4=scalar, 5=str, 6=arr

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
      rootHex: raw.rootHex,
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
        if (idx >= 0 && p.objects[idx].off === off) {
          return { kind: "obj", partIdx: i, idx, off };
        }
        return { kind: "inrange", partIdx: i, off, raw: w };
      }
    }
    return { kind: "ext", raw: w };
  }

  // Build reverse reference index across all parts
  const refsTo = parts.map(p => p.objects.map(() => []));
  for (const p of parts) {
    for (const obj of p.objects) {
      if (obj.tag <= 243) {
        for (let k = 0; k < obj.other; k++) {
          const t = resolvePtr(p.dv.getBigUint64(obj.off + 8 + 8 * k, true));
          if (t.kind === "obj") {
            refsTo[t.partIdx][t.idx].push({ partIdx: p.partIdx, idx: obj.idx, field: `ptr[${k}]` });
          }
        }
      } else if (obj.tag === 246) {
        const len = (obj.len - 24) / 8;
        for (let k = 0; k < len; k++) {
          const t = resolvePtr(p.dv.getBigUint64(obj.off + 24 + 8 * k, true));
          if (t.kind === "obj") {
            refsTo[t.partIdx][t.idx].push({ partIdx: p.partIdx, idx: obj.idx, field: `[${k}]` });
          }
        }
      } else if (obj.tag === 251 || obj.tag === 252) {
        const t = resolvePtr(p.dv.getBigUint64(obj.off + 8, true));
        if (t.kind === "obj") {
          refsTo[t.partIdx][t.idx].push({ partIdx: p.partIdx, idx: obj.idx, field: "value" });
        }
      }
    }
  }

  const ROLE_CLS = ["pad", "fhdr", "ohdr", "ptr", "scalar", "str", "arr"];
  const ROLE_NAME = ["padding", "file header", "object header", "pointer word", "scalar / payload", "UTF-8 string", "metadata"];

  let curPart = Math.max(0, parts.findIndex(p => p.part === (params.get("part") || "olean")));
  let selMode = "header"; // "header" | "obj"
  let selPart = curPart;
  let selObjIdx = -1;
  let sideTab = "constants";
  let sideQuery = "";
  let sideKindFilter = "";

  const constMap = Object.create(null);
  for (const [cname, pIdx, oIdx, kind] of data.constants || []) {
    constMap[cname] = { partIdx: pIdx, idx: oIdx, kind };
  }

  // Bar 2: part selector, offset jump, legend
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
    "aria-label": "jump to offset or address",
  });
  const jumpBtn = $("button", { class: "btn", type: "button", text: "Go", onclick: handleJump });
  jumpInp.addEventListener("keydown", e => { if (e.key === "Enter") handleJump(); });

  const legend = $(
    "div",
    { class: "legend", style: "margin-left: auto;" },
    $("span", { style: "background: var(--b-fhdr)", text: "file hdr" }),
    $("span", { style: "background: var(--b-ohdr)", text: "obj hdr" }),
    $("span", { style: "background: var(--b-ptr)", text: "pointer" }),
    $("span", { style: "background: var(--b-scalar)", text: "scalar" }),
    $("span", { style: "background: var(--b-str)", text: "string" }),
    $("span", { style: "background: var(--b-arr)", text: "meta" })
  );
  bar2.append(...partBtns, jumpInp, jumpBtn, legend);

  const hexHead = document.getElementById("hexHead");
  const hexBody = document.getElementById("hexBody");
  const sideHead = document.getElementById("sideHead");
  const sideBody = document.getElementById("sideBody");
  const detBody = document.getElementById("detBody");

  function byteTip(part, b) {
    const role = ROLE_NAME[part.byteRole[b]] || "byte";
    const va = "0x" + (part.baseBig + BigInt(b)).toString(16);
    const val = part.bytes[b];
    const ch = val >= 32 && val < 127 ? ` '${String.fromCharCode(val)}'` : "";
    if (b < 96) {
      let fld = "header";
      if (b < 5) fld = "magic";
      else if (b === 5) fld = "version";
      else if (b === 6) fld = "flags";
      else if (b < 40) fld = "lean_version";
      else if (b < 80) fld = "git_hash";
      else if (b < 88) fld = "base_addr";
      else fld = "root_ptr";
      return `${hexPad(b)} (${va}) · 0x${val.toString(16).padStart(2, "0")}${ch} · ${fld}`;
    }
    const oi = part.byteMap[b];
    if (oi < 0) return `${hexPad(b)} (${va}) · 0x${val.toString(16).padStart(2, "0")}${ch}`;
    const obj = part.objects[oi];
    const rel = b - obj.off;
    let fld = role;
    if (rel < 4) fld = "m_rc";
    else if (rel < 6) fld = "m_cs_sz";
    else if (rel === 6) fld = "m_other";
    else if (rel === 7) fld = "m_tag";
    else if (obj.tag <= 243) {
      const fEnd = 8 + 8 * obj.other;
      if (rel < fEnd) fld = `ptr[${Math.floor((rel - 8) / 8)}]`;
      else if (rel < Math.max(obj.csSz, fEnd)) fld = `scalar +${rel - fEnd}`;
      else fld = "alignment padding";
    } else if (obj.tag === 246) {
      if (rel < 16) fld = "m_size";
      else if (rel < 24) fld = "m_capacity";
      else fld = `elem[${Math.floor((rel - 24) / 8)}]`;
    } else if (obj.tag === 249) {
      if (rel < 16) fld = "m_size";
      else if (rel < 24) fld = "m_capacity";
      else if (rel < 32) fld = "m_length";
      else fld = `utf8[${rel - 32}]`;
    }
    const lbl = obj.label ? ` · ${obj.label}` : "";
    return `${hexPad(b)} (${va}) · 0x${val.toString(16).padStart(2, "0")}${ch} · ${obj.semKind} @${hexPad(obj.off)}${lbl} · ${fld}`;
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
        const inSel =
          (selMode === "header" && b < 96) ||
          (selObj && b >= selObj.off && b < selObj.end);
        const cell = $("span", {
          class: `hb ${roleCls}${inSel ? " sel" : ""}`,
          text: part.bytes[b].toString(16).padStart(2, "0"),
          "data-b": b,
          "data-tip": "",
        });
        cell.addEventListener("mouseenter", () => {
          cell.setAttribute("data-tip", byteTip(part, b));
        });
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
    if (startOff === 0) note = "File Header (96 bytes)";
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
    hexHead.textContent = `.${p.part} · ${fmtNum(p.bytes.length)} bytes · ${fmtNum(p.objects.length)} objects · base ${hexPad(p.baseBig, 12)}`;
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
    renderDetails();
    if (updateHash && obj) {
      history.replaceState(null, "", `#obj=${partIdx}:${objIdx}`);
    }
  }

  function ptrNode(w) {
    const t = resolvePtr(w);
    const hex = "0x" + w.toString(16);
    if (t.kind === "scalar") {
      return $("span", { class: "ref", text: `Scalar(${t.val.toString()})` });
    }
    if (t.kind === "null") {
      return $("span", { class: "ref", text: "Null (0x0)" });
    }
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
    return $("span", { class: "ref", text: `External(${hex})` });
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
            $("tr", {}, $("td", { text: "0x05" }), $("td", { text: "version" }), $("td", { text: String(p.header.version) })),
            $("tr", {}, $("td", { text: "0x06" }), $("td", { text: "flags" }), $("td", { text: `0x${p.header.flags.toString(16).padStart(2, "0")}` })),
            $("tr", {}, $("td", { text: "0x07..0x28" }), $("td", { text: "leanVersion" }), $("td", { text: p.header.leanVersion || "(empty)" })),
            $("tr", {}, $("td", { text: "0x28..0x50" }), $("td", { text: "gitHash" }), $("td", { text: p.header.gitHash || "(empty)" })),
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

    const headBox = $(
      "div",
      { style: "margin-bottom: 10px;" },
      $(
        "div",
        { style: "display: flex; flex-wrap: wrap; gap: 6px; align-items: center; margin-bottom: 4px;" },
        $("strong", { style: "font: 600 14px var(--mono)", text: obj.semKind }),
        $("span", { class: "badge", text: `.${p.part} #${obj.idx}` }),
        $("span", { class: "badge", text: `${obj.len} bytes` })
      ),
      obj.label ? $("div", { style: "font: 12.5px var(--mono); color: var(--accent); margin-bottom: 4px;", text: obj.label }) : null,
      $("div", { class: "stats", text: `File ${hexPad(obj.off)}..${hexPad(obj.end)} · VAddr ${va}` })
    );

    if (obj.semKind.startsWith("ConstantInfo.") && obj.label) {
      const ch = resolveConstHref(obj.label, null, "olean", modName);
      if (ch) {
        headBox.append($("a", { class: "jump-pill", href: ch, text: "Open in Constants Viewer" }));
      }
    }
    if (obj.semKind === "Import" && obj.label) {
      if (site.modMap[obj.label]?.oleanBytes != null) {
        headBox.append($("a", { class: "jump-pill", href: oleanHref(obj.label), text: `Open ${obj.label}.olean` }));
      }
    }
    detBody.append(headBox);

    // 8-byte object header breakdown
    const hdrTable = $(
      "table",
      { class: "fld-table" },
      $("thead", {}, $("tr", {}, $("th", { text: "Off" }), $("th", { text: "Header Field" }), $("th", { text: "Hex" }), $("th", { text: "Value" }))),
      $(
        "tbody",
        {},
        $("tr", {}, $("td", { text: "+0..+4" }), $("td", { text: "m_rc" }), $("td", { text: byteHexRun(p.bytes, obj.off, obj.off + 4) }), $("td", { text: String(obj.rc) })),
        $("tr", {}, $("td", { text: "+4..+6" }), $("td", { text: "m_cs_sz" }), $("td", { text: byteHexRun(p.bytes, obj.off + 4, obj.off + 6) }), $("td", { text: String(obj.csSz) })),
        $("tr", {}, $("td", { text: "+6" }), $("td", { text: "m_other" }), $("td", { text: byteHexRun(p.bytes, obj.off + 6, obj.off + 7) }), $("td", { text: String(obj.other) })),
        $("tr", {}, $("td", { text: "+7" }), $("td", { text: "m_tag" }), $("td", { text: byteHexRun(p.bytes, obj.off + 7, obj.off + 8) }), $("td", { text: `${obj.tag} (${obj.tag <= 243 ? "ctor" : semKinds.find((_, idx) => idx >= 5 && idx <= 10) || "heap"})` }))
      )
    );
    detBody.append($("div", { class: "lbl", text: "Object Header (8 bytes)" }), hdrTable);

    // Payload fields byte-by-byte
    const fBody = $("tbody");
    const addField = (relRange, name, rawHex, valNode) => {
      fBody.append(
        $("tr", {}, $("td", { text: relRange }), $("td", { text: name }), $("td", { text: rawHex }), $("td", {}, valNode))
      );
    };

    if (obj.tag <= 243) {
      for (let k = 0; k < obj.other; k++) {
        const fo = obj.off + 8 + 8 * k;
        const w = p.dv.getBigUint64(fo, true);
        addField(`+${8 + 8 * k}..+${16 + 8 * k}`, `ptr[${k}]`, byteHexRun(p.bytes, fo, fo + 8), ptrNode(w));
      }
      const scStart = 8 + 8 * obj.other;
      const scEnd = Math.max(obj.csSz, scStart);
      if (scEnd > scStart) {
        addField(
          `+${scStart}..+${scEnd}`,
          "scalars",
          byteHexRun(p.bytes, obj.off + scStart, obj.off + scEnd),
          document.createTextNode(
            scEnd - scStart === 8
              ? `u64=0x${p.dv.getBigUint64(obj.off + scStart, true).toString(16)}`
              : `${scEnd - scStart} scalar bytes`
          )
        );
      }
      if (obj.len > scEnd) {
        addField(`+${scEnd}..+${obj.len}`, "padding", byteHexRun(p.bytes, obj.off + scEnd, obj.end), document.createTextNode("0-pad"));
      }
    } else if (obj.tag === 246) {
      const sz = Number(p.dv.getBigUint64(obj.off + 8, true));
      const cap = Number(p.dv.getBigUint64(obj.off + 16, true));
      addField("+8..+16", "m_size", byteHexRun(p.bytes, obj.off + 8, obj.off + 16), document.createTextNode(String(sz)));
      addField("+16..+24", "m_capacity", byteHexRun(p.bytes, obj.off + 16, obj.off + 24), document.createTextNode(String(cap)));
      const show = Math.min(sz, 200);
      for (let k = 0; k < show; k++) {
        const eo = obj.off + 24 + 8 * k;
        addField(`+${24 + 8 * k}..+${32 + 8 * k}`, `elem[${k}]`, byteHexRun(p.bytes, eo, eo + 8), ptrNode(p.dv.getBigUint64(eo, true)));
      }
      if (sz > show) {
        addField(`+${24 + 8 * show}..+${obj.len}`, `... (${sz - show} more)`, "", document.createTextNode("truncated in table"));
      }
    } else if (obj.tag === 248) {
      const sz = Number(p.dv.getBigUint64(obj.off + 8, true));
      const cap = Number(p.dv.getBigUint64(obj.off + 16, true));
      addField("+8..+16", "m_size", byteHexRun(p.bytes, obj.off + 8, obj.off + 16), document.createTextNode(String(sz)));
      addField("+16..+24", "m_capacity", byteHexRun(p.bytes, obj.off + 16, obj.off + 24), document.createTextNode(String(cap)));
      const payEnd = Math.min(obj.off + 24 + Math.max(obj.other, 1) * sz, obj.end);
      addField("+24..+" + (payEnd - obj.off), "data", byteHexRun(p.bytes, obj.off + 24, Math.min(payEnd, obj.off + 88)), document.createTextNode(`${payEnd - (obj.off + 24)} bytes`));
    } else if (obj.tag === 249) {
      const sz = Number(p.dv.getBigUint64(obj.off + 8, true));
      const cap = Number(p.dv.getBigUint64(obj.off + 16, true));
      const ch = Number(p.dv.getBigUint64(obj.off + 24, true));
      addField("+8..+16", "m_size (utf8+NUL)", byteHexRun(p.bytes, obj.off + 8, obj.off + 16), document.createTextNode(String(sz)));
      addField("+16..+24", "m_capacity", byteHexRun(p.bytes, obj.off + 16, obj.off + 24), document.createTextNode(String(cap)));
      addField("+24..+32", "m_length (chars)", byteHexRun(p.bytes, obj.off + 24, obj.off + 32), document.createTextNode(String(ch)));
      const txt = utf8Slice(p.bytes, obj.off + 32, Math.min(obj.off + 32 + Math.max(0, sz - 1), obj.end));
      addField("+32..+" + obj.len, "utf8 + NUL", byteHexRun(p.bytes, obj.off + 32, Math.min(obj.end, obj.off + 96)), $("code", { text: JSON.stringify(txt) }));
    } else if (obj.tag === 250) {
      const alloc = p.dv.getInt32(obj.off + 8, true);
      const limbs = p.dv.getInt32(obj.off + 12, true);
      const dp = p.dv.getBigUint64(obj.off + 16, true);
      addField("+8..+12", "mp_alloc", byteHexRun(p.bytes, obj.off + 8, obj.off + 12), document.createTextNode(String(alloc)));
      addField("+12..+16", "mp_size", byteHexRun(p.bytes, obj.off + 12, obj.off + 16), document.createTextNode(String(limbs)));
      addField("+16..+24", "mp_d", byteHexRun(p.bytes, obj.off + 16, obj.off + 24), document.createTextNode("0x" + dp.toString(16)));
      for (let k = 0; k < Math.abs(limbs); k++) {
        const lo = obj.off + 24 + 8 * k;
        addField(`+${24 + 8 * k}..+${32 + 8 * k}`, `limb[${k}]`, byteHexRun(p.bytes, lo, lo + 8), document.createTextNode("0x" + p.dv.getBigUint64(lo, true).toString(16)));
      }
    } else if (obj.tag === 251 || obj.tag === 252) {
      addField("+8..+16", "m_value", byteHexRun(p.bytes, obj.off + 8, obj.off + 16), ptrNode(p.dv.getBigUint64(obj.off + 8, true)));
      addField("+16..+24", "reserved", byteHexRun(p.bytes, obj.off + 16, obj.off + 24), document.createTextNode("—"));
    }

    detBody.append(
      $("div", { class: "lbl", text: "Payload Layout" }),
      $("table", { class: "fld-table" }, $("thead", {}, $("tr", {}, $("th", { text: "Rel" }), $("th", { text: "Field" }), $("th", { text: "Hex" }), $("th", { text: "Decoded" }))), fBody)
    );

    const refs = refsTo[selPart][selObjIdx];
    detBody.append($("div", { class: "lbl", text: `Referenced By (${refs.length})` }));
    if (!refs.length) {
      detBody.append($("div", { class: "stats", text: p.rootRef && p.rootRef[0] === selPart && p.rootRef[1] === selObjIdx ? "File root object" : "No incoming pointers" }));
    } else {
      const box = $("div", { class: "refs" });
      for (const rf of refs.slice(0, 120)) {
        const srcObj = parts[rf.partIdx].objects[rf.idx];
        const pTag = parts.length > 1 ? `${parts[rf.partIdx].part}:` : "";
        box.append(
          $("a", {
            class: "ref",
            href: `#obj=${rf.partIdx}:${rf.idx}`,
            text: `${pTag}${hexPad(srcObj.off)} (${srcObj.semKind}).${rf.field}`,
            onclick: e => {
              e.preventDefault();
              selectObject(rf.partIdx, rf.idx, true);
            },
          })
        );
      }
      if (refs.length > 120) box.append($("span", { class: "ref", text: `+${refs.length - 120} more` }));
      detBody.append(box);
    }
  }

  // Left sidebar
  function buildSidebar() {
    sideHead.textContent = "";
    const tabs = [
      ["constants", `Consts (${(data.constants || []).length})`],
      ["imports", `Imports (${(data.imports || []).length})`],
      ["exts", `Exts (${(data.extTables || []).length})`],
      ["objects", "Objects"],
    ];
    const strip = $("div", { class: "tabstrip" });
    for (const [id, lbl] of tabs) {
      const b = $("button", {
        type: "button",
        "aria-selected": String(sideTab === id),
        text: lbl,
        onclick: () => {
          sideTab = id;
          buildSidebar();
        },
      });
      strip.append(b);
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
    if (sideTab === "objects") {
      const usedKinds = [...new Set(parts[curPart].objects.map(o => o.semKind))].sort();
      const sel = $(
        "select",
        {
          class: "inp",
          style: "width: 100%; padding: 3px 6px; font-size: 12px;",
          onchange: e => {
            sideKindFilter = e.target.value;
            renderSideList();
          },
        },
        $("option", { value: "", text: "All semantic kinds" }),
        ...usedKinds.map(k => $("option", { value: k, text: k, selected: k === sideKindFilter ? "" : null }))
      );
      sideHead.append(sel);
    }
    renderSideList();
  }

  function renderSideList() {
    sideBody.textContent = "";
    const hdrRow = $("div", {
      class: "list-row" + (selMode === "header" ? " sel" : ""),
      onclick: () => selectHeader(curPart, true),
    }, $("span", { class: "badge", text: "HDR" }), $("span", { text: `File Header (.${parts[curPart].part})` }), $("span", { class: "sub", text: "96B" }));
    sideBody.append(hdrRow);

    if (sideTab === "constants") {
      for (const [cname, pIdx, oIdx, kind] of data.constants || []) {
        if (sideQuery && !cname.toLowerCase().includes(sideQuery)) continue;
        sideBody.append(
          $("div", {
            class: "list-row" + (selMode === "obj" && selPart === pIdx && selObjIdx === oIdx ? " sel" : ""),
            onclick: () => selectObject(pIdx, oIdx, true),
          },
          $("span", { class: "badge", text: kind.slice(0, 4) }),
          $("span", { text: cname, style: "overflow: hidden; text-overflow: ellipsis;" }),
          $("span", { class: "sub", text: hexPad(parts[pIdx].objects[oIdx].off) }))
        );
      }
    } else if (sideTab === "imports") {
      for (const [mname, ia, ie, im, pIdx, oIdx] of data.imports || []) {
        if (sideQuery && !mname.toLowerCase().includes(sideQuery)) continue;
        const flags = [ia && "all", !ie && "priv", im && "meta"].filter(Boolean).join(",");
        const r = $(
          "div",
          {
            class: "list-row" + (selMode === "obj" && selPart === pIdx && selObjIdx === oIdx ? " sel" : ""),
            onclick: () => selectObject(pIdx, oIdx, true),
          },
          $("span", { text: mname, style: "overflow: hidden; text-overflow: ellipsis;" }),
          flags ? $("span", { class: "badge", text: flags }) : null,
          site.modMap[mname]?.oleanBytes != null
            ? $("a", {
                class: "jump-pill sub",
                href: oleanHref(mname),
                text: "open",
                onclick: e => e.stopPropagation(),
              })
            : $("span", { class: "sub", text: hexPad(parts[pIdx].objects[oIdx].off) })
        );
        sideBody.append(r);
      }
    } else if (sideTab === "exts") {
      for (const [key, cnt, pIdx, oIdx] of data.extTables || []) {
        if (sideQuery && !key.toLowerCase().includes(sideQuery)) continue;
        sideBody.append(
          $("div", {
            class: "list-row" + (selMode === "obj" && selPart === pIdx && selObjIdx === oIdx ? " sel" : ""),
            onclick: () => selectObject(pIdx, oIdx, true),
          },
          $("span", { text: key, style: "overflow: hidden; text-overflow: ellipsis;" }),
          $("span", { class: "sub", text: `${cnt}` }))
        );
      }
    } else {
      const objs = parts[curPart].objects;
      const filtered = [];
      for (const o of objs) {
        if (sideKindFilter && o.semKind !== sideKindFilter) continue;
        if (sideQuery && !(o.semKind.toLowerCase().includes(sideQuery) || o.label.toLowerCase().includes(sideQuery) || hexPad(o.off).includes(sideQuery))) {
          continue;
        }
        filtered.push(o);
      }
      const list = new VirtualList(sideBody, 26, i => {
        const o = filtered[i];
        return $(
          "div",
          {
            class: "list-row" + (selMode === "obj" && selPart === curPart && selObjIdx === o.idx ? " sel" : ""),
            style: "height: 26px;",
            onclick: () => selectObject(curPart, o.idx, true),
          },
          $("span", { class: "badge", text: o.semKind }),
          $("span", { text: o.label || hexPad(o.off), style: "overflow: hidden; text-overflow: ellipsis;" }),
          $("span", { class: "sub", text: hexPad(o.off) })
        );
      });
      list.setCount(filtered.length);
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
      if (parts[curPart].rootRef) {
        const [rp, ri] = parts[curPart].rootRef;
        selectObject(rp, ri, false, false);
      } else {
        selectHeader(curPart, false);
      }
      return;
    }
    if (h.startsWith("const=")) {
      const c = constMap[h.slice(6)];
      if (c) selectObject(c.partIdx, c.idx, true, false);
    } else if (h.startsWith("obj=")) {
      const [ps, os] = h.slice(4).split(":");
      const pi = Number(ps);
      const oi = Number(os);
      if (parts[pi]?.objects[oi]) selectObject(pi, oi, true, false);
    } else if (h.startsWith("off=")) {
      const off = parseInt(h.slice(4), 16);
      if (!Number.isNaN(off) && off < parts[curPart].bytes.length) {
        selectByte(curPart, off);
        vHex.scrollToRow(Math.floor(off / 16), true);
      }
    }
  }

  switchPart(curPart);
  buildSidebar();
  applyHash();
  window.addEventListener("hashchange", applyHash);
})();
