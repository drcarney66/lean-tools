// Hub index rendering operating project, CLI-imported external libraries, core library, and .ndjson exports.
"use strict";

initSite().then(({ manifest, modMap }) => {
  document.title = "lean-tools · modules & artifacts";
  renderTopBar({ viewer: "index", title: "modules & artifacts" });
  const main = document.getElementById("main");
  main.textContent = "";

  const modules = manifest.modules || [];
  const ndjsons = manifest.ndjsons || [];

  const filter = $("input", {
    type: "search",
    placeholder: "filter modules or exports",
    "aria-label": "filter modules",
    class: "inp",
    style: "max-width: 380px; margin-bottom: 12px;",
  });
  main.append(filter);

  const rowRefs = [];

  const mkViewLinks = m => {
    const box = $("div", { class: "view-links" });
    if (m.hasMod) box.append($("a", { class: "jump-pill", href: moduleHref(m.module), text: "Constants" }));
    if (m.oleanBytes != null) {
      const partTag = m.oleanParts > 1 ? ` (${m.oleanParts}p)` : "";
      box.append($("a", {
        class: "jump-pill",
        href: oleanHref(m.module),
        text: `.olean ${fmtBytes(m.oleanBytes)}${partTag}`,
      }));
    }
    if (m.irBytes != null) {
      box.append($("a", {
        class: "jump-pill",
        href: irHref(m.module),
        text: `${m.irInOlean ? ".ir (in .olean)" : ".ir"} ${fmtBytes(m.irBytes)}`,
      }));
    }
    if (m.ndjson) {
      box.append($("a", { class: "jump-pill", href: ndjsonHref(m.ndjson), text: ".ndjson" }));
    }
    return box;
  };

  const renderImportLinks = imps => {
    const wrap = $("div", { class: "refs" });
    for (const imp of imps || []) {
      const target = modMap[imp];
      if (target && target.hasMod) wrap.append($("a", { class: "ref", href: moduleHref(imp), text: imp }));
      else if (target && target.oleanBytes != null) wrap.append($("a", { class: "ref", href: oleanHref(imp), text: imp }));
      else wrap.append($("span", { class: "ref", text: imp }));
    }
    return wrap;
  };

  // Group non-core modules by library label (`project`, external `--import-lib` names, `file`, `target`)
  const groups = new Map();
  const coreMods = [];
  for (const m of modules) {
    if (m.lib === "core") coreMods.push(m);
    else {
      if (!groups.has(m.lib)) groups.set(m.lib, []);
      groups.get(m.lib).push(m);
    }
  }

  const head = (...hs) => $("thead", {}, $("tr", {}, ...hs.map(h => $("th", { text: h }))));

  for (const [lib, list] of groups.entries()) {
    const label = lib === "project" ? "Operating project" : `Imported library: ${lib}`;
    const tbody = $("tbody");
    for (const m of list) {
      const closure = (m.closure || [])
        .map(([r, nm, nc]) => `${r}: ${fmtNum(nm)} mods, ${fmtNum(nc)} consts`)
        .join("\n");
      const primaryHref = m.hasMod
        ? moduleHref(m.module)
        : m.oleanBytes != null
          ? oleanHref(m.module)
          : irHref(m.module);
      const tr = $("tr", {},
        $("td", {}, $("a", { href: primaryHref, text: m.module })),
        $("td", {}, mkViewLinks(m)),
        $("td", { class: "num", text: m.total ? fmtNum(m.total) : "—" }),
        $("td", {}, renderImportLinks(m.imports)),
        $("td", {}, $("code", { style: "white-space: pre", text: closure || "—" })));
      tbody.append(tr);
      rowRefs.push({ key: (m.module + " " + lib).toLowerCase(), tr });
    }
    main.append(
      $("h2", { class: "sec-h" }, label, $("span", { class: "badge", text: `${list.length} modules` })),
      $("table", { class: "mods" },
        head("module", "viewers", "constants", "direct imports", "import closure"),
        tbody)
    );
  }

  if (ndjsons.length) {
    const tbody = $("tbody");
    for (const n of ndjsons) {
      const tr = $("tr", {},
        $("td", {}, $("a", { href: ndjsonHref(n.name), text: n.name })),
        $("td", { class: "num", text: fmtBytes(n.totalBytes) }),
        $("td", { class: "num", text: fmtNum(n.totalLines) }),
        $("td", { class: "num", text: fmtNum(n.numDecls) }),
        $("td", { class: "num", text: fmtNum(n.numExprs) }),
        $("td", {}, $("code", { text: `Lean ${n.leanVersion || "?"} (fmt ${n.formatVersion || "?"})` })),
        $("td", {}, $("code", { text: n.source })));
      tbody.append(tr);
      rowRefs.push({ key: ("ndjson " + n.name + " " + n.source).toLowerCase(), tr });
    }
    main.append(
      $("h2", { class: "sec-h" }, "Exported .ndjson files", $("span", { class: "badge", text: `${ndjsons.length}` })),
      $("table", { class: "mods" },
        head("export", "bytes", "lines", "decls", "exprs", "format", "source path"),
        tbody)
    );
  }

  if (coreMods.length) {
    const shown = coreMods.reduce((s, m) => s + (m.shown || 0), 0);
    const roots = (manifest.coreRoots || []).map(r => r + ".*").join(", ");
    const whole = (manifest.coreMods || []).join(", ");
    const tbody = $("tbody");
    for (const m of coreMods) {
      const tr = $("tr", {},
        $("td", {}, $("a", { href: moduleHref(m.module), text: m.module })),
        $("td", {}, mkViewLinks(m)),
        $("td", { class: "num", text: m.shown === m.total ? fmtNum(m.total) : `${fmtNum(m.shown)} of ${fmtNum(m.total)}` }));
      tbody.append(tr);
      rowRefs.push({ key: ("core " + m.module).toLowerCase(), tr });
    }
    main.append(
      $("h2", { class: "sec-h" }, "Core library", $("span", { class: "badge", text: `${coreMods.length} modules` })),
      $("p", {
        class: "note",
        text: `Semantic closure of ${roots || "selected roots"} and ${whole || "core modules"}: ${fmtNum(shown)} constants across ${coreMods.length} modules of Init.`,
      }),
      $("table", { class: "mods" }, head("module", "viewers", "constants shown"), tbody)
    );
  }

  if (!modules.length && !ndjsons.length) {
    main.append($("div", { class: "empty", text: "No modules or exports indexed yet." }));
  }

  filter.addEventListener("input", () => {
    const q = filter.value.toLowerCase().trim();
    for (const r of rowRefs) r.tr.hidden = !!q && !r.key.includes(q);
  });
});
