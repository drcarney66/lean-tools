// Generic semantic module constant viewer (?m=<Module>).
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
    data = await loadData("mod:" + modName, `data/mod/${encodeURIComponent(modName)}.js`);
  } catch (err) {
    renderTopBar({ viewer: "module", title: modName, modMeta });
    document.getElementById("main").textContent = "";
    document.getElementById("main").append($("div", { class: "empty", text: String(err) }));
    return;
  }

  document.title = data.mod;
  renderTopBar({
    viewer: "module",
    title: data.mod,
    lib: data.lib,
    modMeta,
    source: data.src,
  });

  const refs = data.refs || [];
  const consts = (data.consts || []).map(row => {
    const mapSpans = sp => (sp || []).map(([o, l, ri]) => [o, l, refs[ri]]);
    const mapRefs = arr => (arr || []).map(ri => refs[ri]);
    const flags = row[3] || 0;
    return {
      name: row[0],
      display: row[1],
      kind: KINDS[row[2]] || "def",
      private: (flags & 1) !== 0,
      generated: (flags & 2) !== 0,
      isUnsafe: (flags & 4) !== 0,
      line: row[4] || 0,
      levels: row[5] || [],
      type: row[6] || "",
      typeFields: mapSpans(row[7]),
      typeRaw: row[8] ?? undefined,
      value: row[9] ?? undefined,
      valueFields: mapSpans(row[10]),
      valueRaw: row[11] ?? undefined,
      uses: mapRefs(row[12]),
      axioms: row[13] === null ? undefined : mapRefs(row[13]),
      info: row[14] || [],
      rules: row[15]
        ? row[15].map(r => ({
            ctor: r[0],
            fields: r[1],
            rhs: r[2],
            rhsFields: mapSpans(r[3]),
            rhsRaw: r[4],
          }))
        : undefined,
      doc: row[16] ?? undefined,
    };
  });

  const here = new Set(consts.map(c => c.name));
  const origin = c => (c.generated ? "generated" : "written");
  const resolveHref = name => resolveConstHref(name, here, "module", modName);

  const state = {
    q: "",
    raw: store.get("raw", false),
    clean: store.get("clean", true),
    kind: new Set(store.get("filter.kind", [])),
    origin: new Set(store.get("filter.origin", ["written"])),
  };

  const counts = Object.create(null);
  for (const c of consts) {
    counts[c.kind] = (counts[c.kind] || 0) + 1;
    counts[origin(c)] = (counts[origin(c)] || 0) + 1;
  }
  const nGen = counts.generated || 0;

  const bar = document.getElementById("bar2");
  const search = $("input", { type: "search", placeholder: "filter by name or type", "aria-label": "filter" });
  search.addEventListener("input", () => {
    state.q = search.value.toLowerCase();
    apply();
  });

  const filterChips = (group, values, color) =>
    values
      .filter(v => counts[v])
      .map(v => {
        const b = $(
          "button",
          {
            class: "chip",
            type: "button",
            "data-value": v,
            style: color ? `color: var(--k-${v})` : "",
          },
          v,
          $("span", { class: "n", text: counts[v] })
        );
        const sync = () => b.setAttribute("aria-pressed", state[group].has(v));
        b.addEventListener("click", () => {
          state[group].has(v) ? state[group].delete(v) : state[group].add(v);
          store.set("filter." + group, [...state[group]]);
          sync();
          apply();
        });
        sync();
        return b;
      });

  const kindChips = filterChips("kind", KINDS, true);
  const originChips = filterChips("origin", ["written", "generated"], false);
  const toggle = (label, key, after) => {
    const b = $("button", { class: "chip", type: "button", text: label });
    const sync = () => b.setAttribute("aria-pressed", state[key]);
    b.addEventListener("click", () => {
      state[key] = !state[key];
      store.set(key, state[key]);
      sync();
      after();
    });
    sync();
    return b;
  };
  const rawChip = toggle("raw terms", "raw", rerenderOpen);
  const cleanChip = toggle("clean names", "clean", () => {
    rerenderOpen();
    for (const k of cards) k.preview.textContent = state.clean ? cleanText(k.c.type) : k.c.type;
  });
  const allBtn = open =>
    $("button", {
      class: "btn",
      type: "button",
      text: open ? "expand all" : "collapse all",
      onclick: () => cards.forEach(c => { if (!c.el.hidden) c.el.open = open; }),
    });

  const row = (label, ...items) =>
    $("div", { class: "bar row" }, $("span", { class: "rowlbl", text: label }), ...items);
  bar.append(
    row("filter", search, ...kindChips, $("span", { class: "sep-v" }), ...originChips),
    row("display", rawChip, cleanChip),
    row("cards", allBtn(true), allBtn(false))
  );

  const main = document.getElementById("main");
  main.textContent = "";
  const stats = $("div", { class: "stats" });
  main.append(stats);

  const refChip = n => {
    const href = resolveHref(n);
    if (href) return $("a", { class: "ref", href, text: n });
    return $("span", { class: "ref", title: "outside indexed libraries", text: n });
  };
  const sec = (label, ...kids) => $("div", { class: "sec" }, $("div", { class: "lbl", text: label }), ...kids);

  const term = (c, k, uses = c.uses) => {
    const pretty = () =>
      renderLinkedTerm({
        text: c[k],
        raw: false,
        clean: state.clean,
        uses,
        spans: c[k + "Fields"],
        resolveHref,
      });
    if (!state.raw) return pretty();
    if (c[k + "Raw"] !== undefined) {
      return renderLinkedTerm({
        text: c[k + "Raw"],
        raw: true,
        clean: state.clean,
        uses,
        resolveHref,
      });
    }
    return $(
      "div",
      {},
      $("div", { class: "stats", text: "raw form too long to keep on this page; pretty form shown" }),
      pretty()
    );
  };

  function factValueNode(k, v) {
    if (k === "inductive" || k === "constructors" || k === "mutual with") {
      const wrap = $("span", { class: "refs" });
      for (const part of v.split(",").map(s => s.trim()).filter(Boolean)) {
        wrap.append(refChip(part));
      }
      return wrap;
    }
    return document.createTextNode(v);
  }

  function body(c) {
    const b = $("div", { class: "body" });
    if (c.doc) b.append(sec("doc", $("div", { class: "doc", text: c.doc })));
    b.append(sec("type", term(c, "type")));
    if (c.value !== undefined) b.append(sec(c.kind === "theorem" ? "proof" : "value", term(c, "value")));
    if (c.rules) {
      b.append(
        sec(
          "reduction rules",
          ...c.rules.map(r =>
            $(
              "div",
              { class: "rule" },
              $("div", { class: "rc" }, refChip(r.ctor), ` (${r.fields} field${r.fields === 1 ? "" : "s"})`),
              term(r, "rhs", c.uses)
            )
          )
        )
      );
    }
    const facts = [...c.info];
    if (c.levels.length) facts.unshift(["universe levels", c.levels.join(", ")]);
    if (c.name !== c.display) facts.unshift(["internal name", c.name]);
    if (facts.length) {
      b.append(
        sec(
          "facts",
          $(
            "table",
            { class: "facts" },
            ...facts.map(([k, v]) => $("tr", {}, $("td", { text: k }), $("td", {}, factValueNode(k, v))))
          )
        )
      );
    }
    if (c.axioms) {
      b.append(
        sec(
          "axioms",
          c.axioms.length
            ? $(
                "div",
                { class: "refs" },
                ...c.axioms.map(a => {
                  const href = resolveHref(a);
                  const cls = "ref" + (BAD_AXIOMS.has(a) ? " ax-bad" : "");
                  return href ? $("a", { class: cls, href, text: a }) : $("span", { class: cls, text: a });
                })
              )
            : $("div", { class: "ax-none", text: "none" })
        )
      );
    }
    if (c.uses.length) b.append(sec("uses", $("div", { class: "refs" }, ...c.uses.map(refChip))));
    return b;
  }

  const cards = consts.map(c => {
    const flags = [
      c.private && "private",
      c.generated && "generated",
      c.isUnsafe && "unsafe",
      c.info.some(([k]) => k === "instance") && "instance",
      c.info.some(([k]) => k === "structure") && "structure",
      c.info.some(([k]) => k === "class") && "class",
    ].filter(Boolean);

    const actions = $("span", { class: "ln" });
    if (modMeta?.oleanBytes != null) {
      actions.append(
        $("a", {
          class: "jump-pill",
          href: oleanHref(modName, { constName: c.name }),
          title: "inspect in .olean bytes",
          text: "@olean",
          onclick: e => e.stopPropagation(),
        })
      );
    }
    if (modMeta?.irBytes != null && (c.kind === "def" || c.kind === "opaque")) {
      actions.append(
        $("a", {
          class: "jump-pill",
          href: irHref(modName, { decl: c.name }),
          title: "inspect in .ir bytes",
          text: "@ir",
          onclick: e => e.stopPropagation(),
        })
      );
    }
    if (modMeta?.ndjson) {
      actions.append(
        $("a", {
          class: "jump-pill",
          href: ndjsonHref(modMeta.ndjson, { decl: c.name }),
          title: "inspect in .ndjson",
          text: "@ndjson",
          onclick: e => e.stopPropagation(),
        })
      );
    }
    if (c.line && data.src) {
      actions.append(
        $("a", {
          href: `vscode://file${data.src}:${c.line}`,
          title: "open in VS Code",
          text: "L" + c.line,
          onclick: e => e.stopPropagation(),
        })
      );
    }

    const el = $(
      "details",
      { class: "c", id: c.name },
      $(
        "summary",
        {},
        $("span", { class: "kind", style: `--kc: var(--k-${c.kind})`, text: c.kind }),
        $("span", { class: "name" }, c.display, ...flags.map(f => $("span", { class: "flag", text: f }))),
        actions,
        $("span", { class: "preview", text: state.clean ? cleanText(c.type) : c.type })
      )
    );
    const card = {
      c,
      el,
      rendered: false,
      preview: el.querySelector(".preview"),
      hay: (c.display + " " + c.name + " " + c.type + " " + cleanText(c.type)).toLowerCase(),
    };
    el.addEventListener("toggle", () => {
      if (el.open && !card.rendered) {
        el.append(body(c));
        card.rendered = true;
      }
    });
    el.querySelector("summary").addEventListener("click", () => {
      const hash = "#" + encodeURIComponent(c.name);
      if (!el.open) history.replaceState(null, "", hash);
      else if (location.hash === hash) history.replaceState(null, "", location.pathname + location.search);
    });
    main.append(el);
    return card;
  });

  const none = $("div", { class: "empty", text: "nothing matches", hidden: "" });
  main.append(none);

  function rerenderOpen() {
    for (const card of cards) {
      if (card.rendered) {
        card.el.querySelector(".body").remove();
        card.rendered = false;
        if (card.el.open) {
          card.el.append(body(card.c));
          card.rendered = true;
        }
      }
    }
  }

  function apply() {
    let shown = 0;
    for (const { c, el, hay } of cards) {
      const pass = (group, v) => state[group].size === 0 || state[group].has(v);
      const ok = pass("kind", c.kind) && pass("origin", origin(c)) && (!state.q || hay.includes(state.q));
      el.hidden = !ok;
      if (ok) shown++;
    }
    none.hidden = shown > 0;
    const subset =
      data.total > consts.length
        ? ` (the ${consts.length} of this module's ${data.total} in core subset)`
        : "";
    stats.textContent = `${shown} of ${consts.length} constants shown${subset} · ${consts.length - nGen} written, ${nGen} generated`;
  }

  function reveal() {
    const id = decodeURIComponent(location.hash.slice(1));
    const card = cards.find(k => k.c.name === id);
    if (!card) return;
    if (card.el.hidden) {
      for (const [group, v, chips] of [
        ["kind", card.c.kind, kindChips],
        ["origin", origin(card.c), originChips],
      ]) {
        if (state[group].size && !state[group].has(v)) {
          const b = chips.find(x => x.getAttribute("data-value") === v);
          if (b) b.click();
        }
      }
      if (state.q) {
        search.value = "";
        state.q = "";
        apply();
      }
    }
    card.el.open = true;
    card.el.scrollIntoView({ block: "start" });
    window.scrollBy(0, -document.querySelector("header").offsetHeight - 6);
  }

  apply();
  window.addEventListener("hashchange", reveal);
  if (location.hash) reveal();
})();
