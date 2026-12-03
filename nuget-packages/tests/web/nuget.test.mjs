// Headless check of web/nuget.js: init → lists, selection → details, actions → messages.
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";

const dir = fileURLToPath(new URL("../..", import.meta.url));
const html = readFileSync(`${dir}/web/nuget.html`, "utf8").replace(/<script src="nuget.js"><\/script>/, "");
const script = readFileSync(`${dir}/web/nuget.js`, "utf8");
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function page() {
  const dom = new JSDOM(html, { runScripts: "outside-only" });
  const w = dom.window;
  const posted = [];
  const listeners = [];
  w.openidea = { postMessage: (t) => posted.push(JSON.parse(t)), onMessage: (fn) => listeners.push(fn) };
  w.eval(script);
  const $ = (id) => w.document.getElementById(id);
  return { w, $, posted, deliver: (m) => listeners.forEach((fn) => fn(JSON.stringify(m))) };
}

const API = "/repo/src/Mbs.Api/Mbs.Api.csproj";
const DATA = "/repo/src/Mbs.Data/Mbs.Data.csproj";
const CENTRAL = "/repo/Directory.Packages.props";
const projects = [
  { path: API, name: "Mbs.Api", relativePath: "src/Mbs.Api/Mbs.Api.csproj", targetFrameworks: ["net9.0"], packages: [{ id: "Serilog", version: "4.0.0", origin: "central", declaredIn: CENTRAL }] },
  {
    path: DATA,
    name: "Mbs.Data",
    relativePath: "src/Mbs.Data/Mbs.Data.csproj",
    targetFrameworks: ["net9.0"],
    packages: [
      { id: "Npgsql", version: "8.0.4", origin: "project", declaredIn: DATA },
      { id: "StyleCop.Analyzers", version: "1.1.118", origin: "inherited", declaredIn: "/repo/Directory.Build.props" },
    ],
  },
];
const init = (extra = {}) => ({ type: "init", root: "/repo", projects, solutionFile: "/repo/Mbs.sln", sdk: "10.0.203", canSearch: true, filter: "", prerelease: false, ...extra });
const items = (p) => [...p.$("list").querySelectorAll(".item")].map((i) => i.querySelector(".id").firstChild.textContent);
const groups = (p) => [...p.$("list").querySelectorAll(".group")].map((g) => g.textContent);
const rowActions = (p, path) => [...p.$("projectRows").querySelector(`[data-project="${path}"]`).querySelectorAll("button, a")].map((b) => b.textContent);

// --- Installed packages and a selection ---------------------------------------------
{
  const p = page();
  assert.deepEqual(p.posted, [{ type: "ready" }]);
  p.deliver(init());
  assert.equal(p.$("app").hidden, false);
  assert.deepEqual(items(p), ["Npgsql", "Serilog", "StyleCop.Analyzers"]);
  assert.deepEqual(groups(p), ["Installed · Solution · 3"]);
  assert.deepEqual([...p.$("project").options].map((o) => o.textContent), ["All projects", "Mbs.Api", "Mbs.Data"]);
  assert.match(p.$("status").textContent, /2 projects · \.NET SDK 10\.0\.203/);

  // Selecting asks for the versions; the pane shows the projects at once.
  p.$("list").querySelector('[data-id="Serilog"]').click();
  assert.deepEqual(p.posted.at(-1), { type: "details", id: "Serilog", prerelease: false, seq: 1 });
  assert.equal(p.$("pkgId").textContent, "Serilog");
  assert.equal(p.$("versionNote").textContent, "Loading versions…");
  assert.equal(p.$("centralNote").hidden, false, "Directory.Packages.props sets it");
  assert.deepEqual(rowActions(p, API), ["Remove"], "no version to compare with yet");
  assert.deepEqual(rowActions(p, DATA), ["Install"]);

  // A late answer to an older question is dropped.
  p.deliver({ type: "details", seq: 0, details: { id: "Serilog", versions: [{ version: "1.0.0", source: "x" }], problems: [] } });
  assert.equal(p.$("versionNote").textContent, "Loading versions…");
  p.deliver({
    type: "details",
    seq: 1,
    details: { id: "Serilog", versions: [{ version: "4.4.1", source: "nuget.org" }, { version: "4.0.0", source: "nuget.org" }, { version: "3.1.0", source: "nuget.org" }], description: "Logging", projectUrl: "https://serilog.net/", problems: [] },
  });
  assert.equal(p.$("version").value, "4.4.1", "the newest version");
  assert.equal(p.$("pkgDescription").textContent, "Logging");
  assert.deepEqual(rowActions(p, API), ["Update", "Remove"]);
  p.$("version").value = "3.1.0";
  p.$("version").dispatchEvent(new p.w.Event("change"));
  assert.deepEqual(rowActions(p, API), ["Downgrade", "Remove"]);
  p.$("version").value = "4.4.1";
  p.$("version").dispatchEvent(new p.w.Event("change"));

  // Update sends the chosen version for that project; buttons wait for `done`.
  p.$("projectRows").querySelector(`[data-project="${API}"] button.primary`).click();
  assert.deepEqual(p.posted.at(-1), { type: "install", id: "Serilog", version: "4.4.1", projects: [API] });
  assert.ok(p.$("projectRows").querySelector("button").disabled);
  assert.match(p.$("status").textContent, /Installing Serilog 4\.4\.1 in Mbs\.Api/);
  p.deliver({ type: "projects", projects: [{ ...projects[0], packages: [{ ...projects[0].packages[0], version: "4.4.1" }] }, projects[1]] });
  p.deliver({ type: "done", ok: true });
  assert.ok(!p.$("projectRows").querySelector("button").disabled);
  assert.deepEqual(rowActions(p, API), ["Remove"], "up to date");

  // Inherited packages are changed where they are declared.
  p.$("list").querySelector('[data-id="StyleCop.Analyzers"]').click();
  assert.deepEqual(rowActions(p, DATA), ["from Directory.Build.props"]);
  p.$("projectRows").querySelector(`[data-project="${DATA}"] a`).click();
  assert.deepEqual(p.posted.at(-1), { type: "openFile", path: "/repo/Directory.Build.props" });

  // The project filter narrows the list and the rows.
  p.deliver({ type: "filter", project: DATA });
  assert.equal(p.$("project").value, DATA);
  assert.deepEqual(items(p), ["Npgsql", "StyleCop.Analyzers"]);
  assert.deepEqual(groups(p), ["Installed · Mbs.Data · 2"]);

  // The update check marks what is outdated.
  p.deliver({ type: "filter", project: "" });
  p.deliver({ type: "updates", outdated: [{ project: DATA, id: "Npgsql", resolved: "8.0.4", latest: "9.0.2" }], problems: [], cancelled: false });
  assert.equal(p.$("list").querySelector('[data-id="Npgsql"] .newer').textContent, "→ 9.0.2");
  assert.match(groups(p)[0], /↑ 1 update$/);
}

// --- Search ----------------------------------------------------------------------------
{
  const p = page();
  p.deliver(init());
  p.$("search").value = "seri";
  p.$("search").dispatchEvent(new p.w.Event("input"));
  assert.deepEqual(items(p), ["Serilog"], "installed packages filter at once");
  await sleep(400);
  assert.deepEqual(p.posted.at(-1), { type: "search", query: "seri", prerelease: false, seq: 1 });
  p.deliver({
    type: "searchResults",
    seq: 1,
    sources: [
      { source: "nuget.org", packages: [{ id: "Serilog", latestVersion: "4.4.1", owners: "serilog", totalDownloads: 3720839547, description: "Logging", projectUrl: "" }, { id: "Serilog.Sinks.File", latestVersion: "7.0.0", owners: "serilog", totalDownloads: 10, description: "", projectUrl: "" }] },
      { source: "Company", packages: [], problem: "Failed to retrieve metadata" },
    ],
    problems: [],
  });
  assert.deepEqual(groups(p).slice(1), ["nuget.org", "Company"]);
  assert.deepEqual(items(p), ["Serilog", "Serilog", "Serilog.Sinks.File"]);
  assert.equal(p.$("list").querySelector(".source-problem").textContent, "Failed to retrieve metadata Sign in…");
  p.$("list").querySelector(".source-problem a").click();
  assert.deepEqual(p.posted.at(-1), { type: "signIn", source: "Company" });
  assert.ok(p.$("list").querySelectorAll('[data-id="Serilog"]')[1].querySelector(".badge"), "marked installed");

  // Picking a search result shows what the search knew until details arrive.
  p.$("list").querySelector('[data-id="Serilog.Sinks.File"]').click();
  assert.equal(p.$("pkgLatest").textContent, "latest 7.0.0");
  assert.equal(p.$("version").value, "7.0.0");
  assert.deepEqual(rowActions(p, API), ["Install"]);
  assert.deepEqual(rowActions(p, DATA), ["Install"]);
  assert.equal(p.$("installAll").hidden, false);
  p.$("installAll").click();
  assert.deepEqual(p.posted.at(-1), { type: "install", id: "Serilog.Sinks.File", version: "7.0.0", projects: [API, DATA] });

  // Prerelease asks again, and is remembered by the plugin.
  p.deliver({ type: "done", ok: true });
  p.$("prerelease").checked = true;
  p.$("prerelease").dispatchEvent(new p.w.Event("change"));
  const kinds = p.posted.slice(-3).map((m) => m.type);
  assert.deepEqual(kinds, ["prerelease", "search", "details"]);
  assert.equal(p.posted.at(-2).prerelease, true);
}

// --- Sources -----------------------------------------------------------------------------
{
  const p = page();
  p.deliver(init());
  p.$("tabSources").click();
  assert.equal(p.$("sources").hidden, false);
  assert.deepEqual(p.posted.at(-1), { type: "sources" });
  p.deliver({ type: "sources", sources: [{ name: "nuget.org", url: "https://api.nuget.org/v3/index.json", enabled: true }, { name: "Company", url: "https://nuget.pkg.github.com/acme/index.json", enabled: false }], error: null });
  const boxes = [...p.$("sourceRows").querySelectorAll("input")];
  assert.deepEqual(boxes.map((b) => b.checked), [true, false]);
  boxes[0].checked = false;
  boxes[0].dispatchEvent(new p.w.Event("change"));
  assert.deepEqual(p.posted.at(-1), { type: "setSource", name: "nuget.org", enabled: false });
  p.$("sourceRows").querySelectorAll("a.sign-in")[1].click();
  assert.deepEqual(p.posted.at(-1), { type: "signIn", source: "Company" });
  // After a sign-in the open tab asks again.
  p.deliver({ type: "signedIn", source: "Company" });
  assert.deepEqual(p.posted.at(-1), { type: "sources" });
}

// --- A source that wants credentials ------------------------------------------------
{
  const p = page();
  p.deliver(init());
  p.$("list").querySelector('[data-id="Serilog"]').click();
  p.deliver({
    type: "details",
    seq: 1,
    details: { id: "Serilog", versions: [{ version: "4.4.1", source: "nuget.org" }], problems: ["Hayen_Github_Packages: Response status code does not indicate success: 401 (Unauthorized)."] },
  });
  const link = p.$("detailsProblems").querySelector("a.sign-in");
  assert.equal(link.textContent, "Sign in to Hayen_Github_Packages…");
  link.click();
  assert.deepEqual(p.posted.at(-1), { type: "signIn", source: "Hayen_Github_Packages" });
  p.deliver({ type: "signedIn", source: "Hayen_Github_Packages" });
  assert.deepEqual(p.posted.at(-1), { type: "details", id: "Serilog", prerelease: false, seq: 2 }, "the versions are asked again");
  assert.equal(p.$("status").textContent, "Signed in to Hayen_Github_Packages");
}

// --- Version order ---------------------------------------------------------------------------
{
  const p = page();
  const { compareVersions: cmp, formatCount } = p.w.__nuget;
  assert.equal(cmp("4.4.1", "4.10.0"), -1);
  assert.equal(cmp("4.0.0", "4.0.0-rc.1"), 1);
  assert.equal(cmp("4.0.0-rc.2", "4.0.0-rc.10"), -1);
  assert.equal(cmp("4.0", "4.0.0.0"), 0);
  assert.equal(formatCount(3720839547), "3.7B");
}

console.log("nuget.js: all checks passed");
