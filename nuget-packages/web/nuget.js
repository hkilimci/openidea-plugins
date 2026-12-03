// The NuGet tool window, after Rider's: installed packages of the solution or
// one project on the left with search results per source under them; the
// selected package's versions and projects on the right, with Install,
// Update/Downgrade and Remove per project; the package sources on a tab.
//
// Everything runs in the plugin through `dotnet`: the page asks (`search`,
// `details`, `install`, `remove`, `checkUpdates`, `sources`…) and draws what
// comes back. Searches and details carry a sequence number so late answers
// to older questions are dropped.
(() => {
  "use strict";

  const ide = window.openidea;
  const $ = (id) => document.getElementById(id);
  const send = (message) => ide && ide.postMessage(JSON.stringify(message));

  /** The `init` message, kept current by `projects` and `filter`. */
  let state = null;
  /** `{ sources: [{ source, packages, problem }], problems }` of the current query. */
  let results = null;
  /** `[{ project, id, resolved, latest }]` from the last update check. */
  let outdated = [];
  let updatesChecked = false;
  /** `{ id, hint }`: hint is the search result it was picked from, if any. */
  let selected = null;
  /** The `details` of the selected package, once they arrive. */
  let details = null;
  /** The version the user picked for the selected package. */
  let chosenVersion = "";
  let searchSeq = 0;
  let detailsSeq = 0;
  let searchTimer = 0;
  let busy = false;
  let sourcesLoaded = false;

  // --- Helpers ----------------------------------------------------------------

  const el = (tag, props = {}, ...children) => {
    const e = document.createElement(tag);
    for (const [k, v] of Object.entries(props)) {
      if (k === "class") e.className = v;
      else if (k === "text") e.textContent = v;
      else if (k.startsWith("on")) e.addEventListener(k.slice(2), v);
      else if (v !== undefined && v !== null && v !== false) e.setAttribute(k, v === true ? "" : v);
    }
    e.append(...children.filter((c) => c !== null && c !== undefined));
    return e;
  };

  const lower = (s) => (s || "").toLowerCase();

  /** "Sign in…" for a source that refused the CLI: opens the plugin's sign-in dialog. */
  const signInLink = (source, text = "Sign in…") =>
    el("a", { href: "#", class: "sign-in", text, onclick: (e) => (e.preventDefault(), send({ type: "signIn", source })) });

  /** `Company: … 401 (Unauthorized) …` → `Company`, when a source wants credentials. */
  function sourceNeedingCredentials(problem) {
    const m = /^([^:]+):\s*(.*)$/.exec(problem || "");
    return m && /\b(401|403)\b|unauthori[sz]ed|forbidden|credentials/i.test(m[2]) ? m[1].trim() : null;
  }

  /** A file in the project opens on click; one above it (out of the plugin's reach) is named only. */
  const fileLink = (path, text) =>
    state && path && path.startsWith(`${state.root}/`)
      ? el("a", { href: "#", text, title: path, onclick: (e) => (e.preventDefault(), send({ type: "openFile", path })) })
      : el("span", { text, title: path });
  const fileName = (p) => (p || "").split("/").pop();

  /** NuGet version order: numeric parts, then a prerelease before its release. */
  function compareVersions(a, b) {
    const split = (v) => {
      const [main, ...pre] = String(v || "").trim().split("+")[0].split("-");
      const nums = main.split(".").map((n) => parseInt(n, 10) || 0);
      while (nums.length < 4) nums.push(0);
      return [nums, pre.length ? pre.join("-").toLowerCase() : null];
    };
    const [an, ap] = split(a);
    const [bn, bp] = split(b);
    for (let i = 0; i < 4; i++) if (an[i] !== bn[i]) return an[i] < bn[i] ? -1 : 1;
    if (ap === bp) return 0;
    if (ap === null) return 1;
    if (bp === null) return -1;
    const xs = ap.split(".");
    const ys = bp.split(".");
    for (let i = 0; i < Math.min(xs.length, ys.length); i++) {
      const [x, y] = [xs[i], ys[i]];
      const [xn, yn] = [/^\d+$/.test(x), /^\d+$/.test(y)];
      const c = xn && yn ? Math.sign(+x - +y) : xn ? -1 : yn ? 1 : x < y ? -1 : x > y ? 1 : 0;
      if (c) return c;
    }
    return Math.sign(xs.length - ys.length);
  }

  function formatCount(n) {
    if (!n) return "";
    if (n >= 1e9) return `${(n / 1e9).toFixed(1)}B`;
    if (n >= 1e6) return `${(n / 1e6).toFixed(1)}M`;
    if (n >= 1e3) return `${(n / 1e3).toFixed(1)}K`;
    return String(n);
  }

  function setStatus(text, working = false) {
    $("status").textContent = text || "";
    $("status").classList.toggle("busy", working);
  }

  // --- The model the page draws ---------------------------------------------

  const visibleProjects = () =>
    state.filter ? state.projects.filter((p) => p.path === state.filter) : state.projects;

  /** Installed packages of the visible projects: lower id → { id, refs: [{ project, ref }] }. */
  function installed() {
    const map = new Map();
    for (const project of visibleProjects()) {
      for (const ref of project.packages) {
        const key = lower(ref.id);
        if (!map.has(key)) map.set(key, { id: ref.id, refs: [] });
        map.get(key).refs.push({ project, ref });
      }
    }
    return [...map.values()].sort((a, b) => lower(a.id).localeCompare(lower(b.id)));
  }

  /** The newest version the update check found for `id` in the visible projects. */
  function latestFor(id) {
    const paths = new Set(visibleProjects().map((p) => p.path));
    let best = "";
    for (const o of outdated) {
      if (lower(o.id) === lower(id) && paths.has(o.project) && (!best || compareVersions(o.latest, best) > 0)) best = o.latest;
    }
    return best;
  }

  const projectLabel = (p) =>
    state.projects.filter((q) => q.name === p.name).length > 1 ? `${p.name} (${p.relativePath})` : p.name;

  // --- The list ----------------------------------------------------------------

  function item(id, versionText, newer, hint) {
    const row = el(
      "div",
      {
        class: "item",
        role: "option",
        "data-id": id,
        "aria-selected": String(!!selected && lower(selected.id) === lower(id)),
        onclick: () => select(id, hint),
      },
      el("span", { class: "id", text: id, title: id }),
      el("span", { class: "version", text: versionText }),
      newer ? el("span", { class: "version newer", text: `→ ${newer}`, title: "A newer version is available" }) : null,
    );
    return row;
  }

  function renderList() {
    const list = $("list");
    const children = [];
    const packages = installed();
    const updates = packages.filter((p) => latestFor(p.id)).length;
    const scope = state.filter ? projectLabel(state.projects.find((p) => p.path === state.filter) || { name: "" }) : "Solution";
    children.push(
      el(
        "div",
        { class: "group" },
        el("span", { text: `Installed · ${scope} · ${packages.length}` }),
        updates ? el("span", { class: "updates", text: `↑ ${updates} update${updates === 1 ? "" : "s"}` }) : null,
      ),
    );
    const query = lower($("search").value.trim());
    const shownInstalled = query ? packages.filter((p) => lower(p.id).includes(query)) : packages;
    for (const p of shownInstalled) {
      const versions = [...new Set(p.refs.map((r) => r.ref.version || "?"))];
      children.push(item(p.id, versions.length > 1 ? "multiple" : versions[0], latestFor(p.id), null));
    }
    if (!packages.length) children.push(el("div", { class: "list-note", text: "No package references found." }));
    else if (query && !shownInstalled.length) children.push(el("div", { class: "list-note", text: "No installed package matches." }));

    if (query && !state.canSearch) {
      children.push(el("div", { class: "list-note", text: `Searching needs the .NET SDK 8.0.200 or later${state.sdk ? ` (this solution uses ${state.sdk})` : ""}.` }));
    }
    if (results) {
      const installedIds = new Set(packages.map((p) => lower(p.id)));
      for (const source of results.sources) {
        children.push(el("div", { class: "group" }, el("span", { text: source.source })));
        if (source.problem) children.push(el("div", { class: "source-problem" }, `${source.problem} `, signInLink(source.source)));
        for (const f of source.packages) {
          const row = item(f.id, f.latestVersion, null, { ...f, source: source.source });
          if (installedIds.has(lower(f.id))) row.querySelector(".id").append(el("span", { class: "badge", text: "installed" }));
          children.push(row);
        }
        if (!source.problem && !source.packages.length) children.push(el("div", { class: "list-note", text: "Nothing found." }));
      }
      for (const p of results.problems || []) children.push(el("div", { class: "source-problem", text: p }));
    }
    list.replaceChildren(...children);
  }

  // --- The details pane ----------------------------------------------------------

  function select(id, hint) {
    const same = selected && lower(selected.id) === lower(id);
    selected = { id, hint: hint || (same ? selected.hint : null) };
    if (!same) {
      details = null;
      chosenVersion = "";
      detailsSeq++;
      send({ type: "details", id, prerelease: $("prerelease").checked, seq: detailsSeq });
    }
    renderList();
    renderDetails();
  }

  /** The visible projects with their reference to the selected package, if any. */
  function rows() {
    return visibleProjects().map((project) => ({
      project,
      ref: project.packages.find((r) => lower(r.id) === lower(selected.id)) || null,
    }));
  }

  function renderDetails() {
    const has = !!selected;
    $("detailsEmpty").hidden = has;
    $("detailsBody").hidden = !has;
    if (!has) return;
    const hint = selected.hint || {};
    const d = details && lower(details.id) === lower(selected.id) ? details : null;
    const versions = d ? d.versions.map((v) => v.version) : [];
    const newest = versions[0] || hint.latestVersion || latestFor(selected.id) || "";

    $("pkgId").textContent = d ? d.id : selected.id;
    $("pkgLatest").textContent = newest ? `latest ${newest}` : "";
    $("pkgDescription").textContent = (d && d.description) || hint.description || "";

    const meta = [];
    const source = (d && d.versions[0] && d.versions[0].source) || hint.source;
    if (source) meta.push(el("span", { text: source }));
    if (hint.owners) meta.push(el("span", { text: `by ${hint.owners}` }));
    if (hint.totalDownloads) meta.push(el("span", { text: `${formatCount(hint.totalDownloads)} downloads` }));
    const url = (d && d.projectUrl) || hint.projectUrl;
    if (url) meta.push(el("a", { href: "#", text: "Project website ↗", title: url, onclick: (e) => (e.preventDefault(), send({ type: "openUrl", url })) }));
    $("pkgMeta").replaceChildren(...meta);

    // Versions: newest first; keep the user's pick while it is offered.
    const versionSelect = $("version");
    if (versions.length) {
      versionSelect.replaceChildren(...versions.map((v) => el("option", { value: v, text: v })));
      versionSelect.disabled = false;
      if (!versions.includes(chosenVersion)) chosenVersion = versions[0];
      versionSelect.value = chosenVersion;
      $("versionNote").textContent = "";
    } else {
      const fallback = newest ? [newest] : [];
      versionSelect.replaceChildren(...fallback.map((v) => el("option", { value: v, text: v })));
      versionSelect.disabled = !fallback.length;
      chosenVersion = chosenVersion || newest;
      if (fallback.length) versionSelect.value = chosenVersion;
      $("versionNote").textContent = d ? "" : "Loading versions…";
    }

    const projectRows = rows();
    const central = projectRows.find((r) => r.ref && r.ref.origin === "central");
    if (central) {
      $("centralNote").replaceChildren(
        "The version is set centrally in ",
        fileLink(central.ref.declaredIn, fileName(central.ref.declaredIn)),
        ": changing it changes it for every project that uses the package.",
      );
      $("centralNote").hidden = false;
    } else {
      $("centralNote").hidden = true;
    }

    const version = chosenVersion;
    const editable = (r) => r.ref && r.ref.origin !== "inherited";
    const missing = projectRows.filter((r) => !r.ref);
    const differing = projectRows.filter((r) => editable(r) && version && compareVersions(version, r.ref.version) !== 0);
    $("installAll").hidden = !(state.projects.length > 1 && !state.filter && missing.length > 1 && version);
    $("updateAll").hidden = !(differing.length > 1);
    $("installAll").onclick = () => change("install", missing.map((r) => r.project));
    $("updateAll").onclick = () => change("install", differing.map((r) => r.project));
    $("installAll").disabled = $("updateAll").disabled = busy;

    $("projectRows").replaceChildren(
      ...projectRows.map((r) => {
        const actions = [];
        if (!r.ref) {
          actions.push(el("button", { type: "button", class: "primary", text: "Install", disabled: busy || !version, onclick: () => change("install", [r.project]) }));
        } else if (r.ref.origin === "inherited") {
          actions.push(fileLink(r.ref.declaredIn, `from ${fileName(r.ref.declaredIn)}`));
        } else {
          const c = version ? compareVersions(version, r.ref.version) : 0;
          if (c > 0) actions.push(el("button", { type: "button", class: "primary", text: "Update", disabled: busy, onclick: () => change("install", [r.project]) }));
          if (c < 0) actions.push(el("button", { type: "button", text: "Downgrade", disabled: busy, onclick: () => change("install", [r.project]) }));
          actions.push(el("button", { type: "button", class: "danger", text: "Remove", disabled: busy, onclick: () => change("remove", [r.project]) }));
        }
        const unknown = r.ref && !r.ref.version;
        const installedCell = el(
          "td",
          {},
          el("span", {
            class: "installed",
            text: r.ref ? r.ref.version || "?" : "—",
            title: unknown ? "No version in the project file or a Directory.Packages.props above it" : null,
          }),
        );
        if (r.ref && r.ref.origin !== "project") installedCell.append(el("span", { class: "badge", text: r.ref.origin }));
        return el(
          "tr",
          { "data-project": r.project.path },
          el("td", { class: "name", title: r.project.relativePath, text: projectLabel(r.project) }),
          installedCell,
          el("td", { class: "actions" }, ...actions),
        );
      }),
    );
    $("detailsProblems").replaceChildren(
      ...(d ? d.problems || [] : []).map((p) => {
        const source = sourceNeedingCredentials(p);
        return el("div", {}, p, source ? " " : null, source ? signInLink(source, `Sign in to ${source}…`) : null);
      }),
    );
  }

  function change(kind, projects) {
    if (busy || !selected || !projects.length) return;
    const names = projects.map(projectLabel).join(", ");
    busy = true;
    if (kind === "install") {
      send({ type: "install", id: selected.id, version: chosenVersion, projects: projects.map((p) => p.path) });
      setStatus(`Installing ${selected.id} ${chosenVersion} in ${names}…`, true);
    } else {
      send({ type: "remove", id: selected.id, projects: projects.map((p) => p.path) });
      setStatus(`Removing ${selected.id} from ${names}…`, true);
    }
    renderDetails();
  }

  // --- Sources -----------------------------------------------------------------------

  function renderSources(message) {
    sourcesLoaded = true;
    $("sourcesError").textContent = message.error || "";
    $("sourceRows").replaceChildren(
      ...message.sources.map((s) =>
        el(
          "tr",
          {},
          el(
            "td",
            {},
            el("input", {
              type: "checkbox",
              "aria-label": `Enable ${s.name}`,
              checked: s.enabled,
              onchange: (e) => {
                send({ type: "setSource", name: s.name, enabled: e.target.checked });
                setStatus(`${e.target.checked ? "Enabling" : "Disabling"} ${s.name}…`, true);
              },
            }),
          ),
          el("td", { text: s.name }),
          el("td", { text: s.url }),
          el("td", { class: "actions" }, signInLink(s.name)),
        ),
      ),
    );
    setStatus(`${message.sources.length} package source${message.sources.length === 1 ? "" : "s"}`);
  }

  function showTab(name) {
    const packages = name === "packages";
    $("tabPackages").setAttribute("aria-selected", String(packages));
    $("tabSources").setAttribute("aria-selected", String(!packages));
    $("packages").hidden = !packages;
    $("sources").hidden = packages;
    if (!packages && !sourcesLoaded) {
      send({ type: "sources" });
      setStatus("Reading package sources…", true);
    }
  }

  // --- Messages from the plugin ------------------------------------------------------

  function fillProjects() {
    const options = [el("option", { value: "", text: "All projects" })];
    for (const p of state.projects) options.push(el("option", { value: p.path, text: projectLabel(p) }));
    $("project").replaceChildren(...options);
    if (state.filter && !state.projects.some((p) => p.path === state.filter)) state.filter = "";
    $("project").value = state.filter || "";
  }

  function onInit(message) {
    state = { ...message };
    $("prerelease").checked = !!state.prerelease;
    fillProjects();
    $("loading").hidden = true;
    $("app").hidden = false;
    renderList();
    renderDetails();
    const count = state.projects.length;
    setStatus(`${count} project${count === 1 ? "" : "s"}${state.sdk ? ` · .NET SDK ${state.sdk}` : ""}`);
  }

  const handlers = {
    init: onInit,
    projects(m) {
      state.projects = m.projects;
      fillProjects();
      renderList();
      renderDetails();
    },
    filter(m) {
      if (!state) return;
      state.filter = m.project || "";
      fillProjects();
      renderList();
      if (selected) renderDetails();
    },
    searchResults(m) {
      if (m.seq !== searchSeq) return;
      results = { sources: m.sources || [], problems: m.problems || [] };
      const found = results.sources.reduce((n, s) => n + s.packages.length, 0);
      setStatus(`${found} package${found === 1 ? "" : "s"} found`);
      renderList();
    },
    details(m) {
      if (m.seq !== detailsSeq || !selected || lower(m.details.id) !== lower(selected.id)) return;
      details = m.details;
      renderDetails();
    },
    updates(m) {
      outdated = m.outdated || [];
      updatesChecked = true;
      const n = new Set(outdated.map((o) => lower(o.id))).size;
      const problems = m.problems || [];
      setStatus(
        m.cancelled
          ? "Update check cancelled"
          : `${n} package${n === 1 ? " has" : "s have"} updates${problems.length ? ` · ${problems.length} problem${problems.length === 1 ? "" : "s"}: ${problems[0]}` : ""}`,
      );
      $("checkUpdates").disabled = false;
      renderList();
      if (selected) renderDetails();
    },
    sources: renderSources,
    signedIn(m) {
      setStatus(`Signed in to ${m.source}`);
      sourcesLoaded = false;
      if (!$("sources").hidden) send({ type: "sources" });
      if (selected) {
        details = null;
        detailsSeq++;
        send({ type: "details", id: selected.id, prerelease: $("prerelease").checked, seq: detailsSeq });
        renderDetails();
      }
      const query = $("search").value.trim();
      if (query && state.canSearch) {
        searchSeq++;
        send({ type: "search", query, prerelease: $("prerelease").checked, seq: searchSeq });
      }
    },
    done(m) {
      busy = false;
      setStatus(m.ok ? "Done" : "Failed: see the notification and the NuGet log");
      renderDetails();
    },
  };

  // --- Events ---------------------------------------------------------------------------

  $("search").addEventListener("input", () => {
    clearTimeout(searchTimer);
    renderList();
    const query = $("search").value.trim();
    if (!query) {
      results = null;
      searchSeq++;
      renderList();
      return;
    }
    if (!state.canSearch) return;
    searchTimer = setTimeout(() => {
      searchSeq++;
      send({ type: "search", query, prerelease: $("prerelease").checked, seq: searchSeq });
      setStatus(`Searching for “${query}”…`, true);
    }, 350);
  });
  $("project").addEventListener("change", () => {
    state.filter = $("project").value;
    renderList();
    if (selected) renderDetails();
  });
  $("prerelease").addEventListener("change", () => {
    const on = $("prerelease").checked;
    send({ type: "prerelease", on });
    if ($("search").value.trim() && state.canSearch) {
      searchSeq++;
      send({ type: "search", query: $("search").value.trim(), prerelease: on, seq: searchSeq });
    }
    if (selected) {
      details = null;
      detailsSeq++;
      send({ type: "details", id: selected.id, prerelease: on, seq: detailsSeq });
      renderDetails();
    }
  });
  $("version").addEventListener("change", () => {
    chosenVersion = $("version").value;
    renderDetails();
  });
  $("refresh").addEventListener("click", () => {
    send({ type: "refresh" });
    if (!$("sources").hidden) send({ type: "sources" });
    setStatus("Reading the projects…", true);
  });
  $("checkUpdates").addEventListener("click", () => {
    $("checkUpdates").disabled = true;
    send({ type: "checkUpdates", prerelease: $("prerelease").checked });
    setStatus("Checking for updates: restoring the solution and asking the sources…", true);
  });
  $("showLog").addEventListener("click", () => send({ type: "showLog" }));
  $("tabPackages").addEventListener("click", () => showTab("packages"));
  $("tabSources").addEventListener("click", () => showTab("sources"));

  // Up/Down move the selection in the list.
  $("list").addEventListener("keydown", (e) => {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    const items = [...$("list").querySelectorAll(".item")];
    if (!items.length) return;
    const at = items.findIndex((i) => i.getAttribute("aria-selected") === "true");
    const next = items[Math.max(0, Math.min(items.length - 1, at + (e.key === "ArrowDown" ? 1 : -1)))];
    e.preventDefault();
    next.click();
    const moved = $("list").querySelector(`.item[aria-selected="true"]`);
    if (moved && moved.scrollIntoView) moved.scrollIntoView({ block: "nearest" });
  });

  if (ide) {
    ide.onMessage((text) => {
      let message;
      try {
        message = JSON.parse(text);
      } catch {
        return;
      }
      const handler = handlers[message.type];
      if (handler && (state || message.type === "init")) handler(message);
    });
    send({ type: "ready" });
  } else {
    $("loading").textContent = "Open this page from OpenIDEA.";
  }

  // For the page test.
  window.__nuget = { compareVersions, formatCount };
})();
