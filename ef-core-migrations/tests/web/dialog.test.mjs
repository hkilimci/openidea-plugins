// Headless check of web/dialog.js: init → lists, edits → preview requests, OK → submit + close.
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";

const dir = fileURLToPath(new URL("../..", import.meta.url));
const html = readFileSync(`${dir}/web/dialog.html`, "utf8").replace(/<script src="dialog.js"><\/script>/, "");
const script = readFileSync(`${dir}/web/dialog.js`, "utf8");

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function page() {
  const dom = new JSDOM(html, { runScripts: "outside-only" });
  const w = dom.window;
  const posted = [];
  const listeners = [];
  let closed = 0;
  w.openidea = {
    postMessage: (t) => posted.push(JSON.parse(t)),
    onMessage: (fn) => listeners.push(fn),
    dialog: { close: () => closed++ },
  };
  w.eval(script);
  return {
    w,
    doc: w.document,
    posted,
    deliver: (m) => listeners.forEach((fn) => fn(JSON.stringify(m))),
    closed: () => closed,
  };
}

const API = "/repo/src/Mbs.Api/Mbs.Api.csproj";
const JOBS = "/repo/src/Mbs.Jobs/Mbs.Jobs.csproj";
const DATA = "/repo/src/Mbs.Data/Mbs.Data.csproj";
const CORE = "/repo/src/Mbs.Core/Mbs.Core.csproj";
const proj = (path, kind, tfms) => ({
  path,
  name: path.split("/").pop().replace(".csproj", ""),
  relativePath: path.replace("/repo/", ""),
  kind,
  targetFrameworks: tfms,
  ef: { runtime: true, design: false, providers: [] },
  references: [],
  connectionNames: path === API ? ["Default", "Legacy"] : [],
});
const init = (operation, options = {}) => ({
  type: "init",
  operation,
  root: "/repo",
  solution: {
    projects: [proj(API, "executable", ["net8.0", "net9.0"]), proj(CORE, "library", ["net8.0"]), proj(DATA, "library", ["net8.0"]), proj(JOBS, "executable", ["net8.0"])],
    contexts: [
      { name: "AuditDb", fullName: "Mbs.Core.AuditDb", project: CORE, file: "/repo/src/Mbs.Core/AuditDb.cs" },
      { name: "MbsDbContext", fullName: "Mbs.Data.MbsDbContext", project: DATA, file: "/repo/src/Mbs.Data/MbsDbContext.cs" },
    ],
    migrations: [
      { id: "20240101000000_Initial", name: "Initial", context: "MbsDbContext", project: DATA, file: "a" },
      { id: "20240201000000_AddMeters", name: "AddMeters", context: "Mbs.Data.MbsDbContext", project: DATA, file: "b" },
      { id: "20240301000000_Audit", name: "Audit", context: "AuditDb", project: DATA, file: "c" },
    ],
  },
  contextsByProject: { [API]: ["Mbs.Core.AuditDb", "Mbs.Data.MbsDbContext"], [DATA]: ["Mbs.Core.AuditDb", "Mbs.Data.MbsDbContext"], [CORE]: ["Mbs.Core.AuditDb"], [JOBS]: [] },
  configurations: ["Debug", "Release"],
  providers: ["Oracle.EntityFrameworkCore", "Microsoft.EntityFrameworkCore.SqlServer"],
  tools: "Global, 9.0.0",
  options: { migrationsProject: DATA, startupProject: API, context: "Mbs.Data.MbsDbContext", buildConfiguration: "", targetFramework: "net8.0", noBuild: false, additionalArguments: "", migrationName: "", outputDir: "", namespace: "", force: false, targetMigration: "", connection: "", ...options },
});

/** Whether an element is on screen: neither it nor a row around it is hidden. */
const shown = (el) => !el.closest("[hidden]");
const fire = (p, el, type) => el.dispatchEvent(new p.w.Event(type, { bubbles: true }));

// --- Add Migration ------------------------------------------------------------
{
  const p = page();
  assert.deepEqual(p.posted, [{ type: "ready" }], "the page asks for its data");
  assert.equal(p.doc.getElementById("form").hidden, true);
  p.deliver(init("addMigration"));
  const $ = (id) => p.doc.getElementById(id);
  assert.equal($("form").hidden, false);
  assert.equal($("loading").hidden, true);
  assert.deepEqual(
    [...p.doc.querySelectorAll(".section")].map((h) => h.textContent),
    ["Common", "Additional Options", "Build Options", "Execution"],
    "Rider's groups",
  );
  assert.equal($("migrationsProject").value, DATA);
  assert.equal($("startupProject").value, API);
  assert.deepEqual([...$("startupProject").querySelectorAll("optgroup")].map((g) => g.label), ["Executable projects", "Other projects"]);
  assert.equal($("context").value, "Mbs.Data.MbsDbContext");
  assert.equal($("context").selectedOptions[0].textContent, "MbsDbContext", "class names, as Rider shows them");
  assert.deepEqual([...$("targetFramework").options].map((o) => o.value), ["net8.0", "net9.0"], "two frameworks: no Default entry");
  assert.equal($("buildConfiguration").value, "Debug");
  assert.equal($("tools").textContent, "Global, 9.0.0");
  assert.equal($("outputDir").value, "Migrations", "Rider's default folder");
  assert.ok(shown($("migrationName")));
  assert.ok(!shown($("targetMigration")), "update-only fields are hidden");
  assert.ok(!shown($("lastMigration")));
  assert.ok(!shown($("provider")));
  assert.ok(!shown($("preview")), "the command shows on Preview");
  assert.equal(p.doc.activeElement, $("migrationName"), "the name field has focus");
  assert.equal($("ok").disabled, true, "OK waits for the preview");

  await sleep(150);
  const first = p.posted.at(-1);
  assert.equal(first.type, "preview");
  assert.equal(first.options.migrationsProject, DATA);
  assert.equal(first.options.outputDir, "Migrations");

  // Typing a name asks for another preview; errors keep OK disabled.
  $("migrationName").value = "Initial";
  fire(p, $("migrationName"), "input");
  await sleep(150);
  assert.equal(p.posted.at(-1).options.migrationName, "Initial");
  p.deliver({ type: "preview", commandLine: null, errors: ["A migration named 'Initial' already exists."] });
  assert.equal($("ok").disabled, true);
  assert.equal($("errors").textContent, "A migration named 'Initial' already exists.");
  assert.equal($("migrationName").getAttribute("aria-invalid"), "true");

  $("migrationName").value = "AddTransformers";
  fire(p, $("migrationName"), "input");
  await sleep(150);
  p.deliver({ type: "preview", commandLine: "dotnet ef migrations add AddTransformers …", errors: [] });
  assert.equal($("ok").disabled, false);
  assert.equal($("commandLine").textContent, "dotnet ef migrations add AddTransformers …");
  $("togglePreview").click();
  assert.ok(shown($("preview")));
  assert.equal($("togglePreview").getAttribute("aria-pressed"), "true");

  // Changing the migrations project narrows the contexts.
  $("migrationsProject").value = CORE;
  fire(p, $("migrationsProject"), "change");
  assert.deepEqual([...$("context").options].map((o) => o.value), ["Mbs.Core.AuditDb"]);
  $("migrationsProject").value = JOBS;
  fire(p, $("migrationsProject"), "change");
  assert.deepEqual([...$("context").options].map((o) => o.value), [""], "no contexts: EF picks");
  $("migrationsProject").value = DATA;
  fire(p, $("migrationsProject"), "change");
  $("context").value = "Mbs.Data.MbsDbContext";
  fire(p, $("context"), "change");
  await sleep(150);
  p.deliver({ type: "preview", commandLine: "dotnet ef …", errors: [] });

  // Startup project with one framework offers <Default>.
  $("startupProject").value = JOBS;
  fire(p, $("startupProject"), "change");
  assert.deepEqual([...$("targetFramework").options].map((o) => o.textContent), ["<Default>", "net8.0"]);

  // The folder button asks the plugin; its answer fills the field.
  p.doc.querySelector('[data-browse="outputDir"]').click();
  assert.deepEqual([p.posted.at(-1).type, p.posted.at(-1).field], ["browse", "outputDir"]);
  p.deliver({ type: "browsed", field: "outputDir", value: "Data/Migrations" });
  assert.equal($("outputDir").value, "Data/Migrations");
  $("verbose").checked = true;
  fire(p, $("verbose"), "change");
  await sleep(150);
  p.deliver({ type: "preview", commandLine: "dotnet ef …", errors: [] });

  // OK sends everything and closes.
  $("form").dispatchEvent(new p.w.Event("submit", { bubbles: true, cancelable: true }));
  const submit = p.posted.at(-1);
  assert.equal(submit.type, "submit");
  assert.equal(submit.options.migrationName, "AddTransformers");
  assert.equal(submit.options.startupProject, JOBS);
  assert.equal(submit.options.targetFramework, "");
  assert.equal(submit.options.outputDir, "Data/Migrations");
  assert.equal(submit.options.verbose, true);
  assert.equal(submit.options.noBuild, false);
  await sleep(10);
  assert.equal(p.closed(), 1);
}

// --- Help links ------------------------------------------------------------------
{
  const p = page();
  p.deliver(init("addMigration"));
  const $ = (id) => p.doc.getElementById(id);
  $("help").click();
  $("projectsHelp").click();
  assert.deepEqual(
    p.posted.filter((m) => m.type === "help"),
    [{ type: "help", topic: "command" }, { type: "help", topic: "projects" }],
  );
}

// --- Update Database ------------------------------------------------------------
{
  const p = page();
  p.deliver(init("updateDatabase", { buildConfiguration: "Release" }));
  const $ = (id) => p.doc.getElementById(id);
  assert.ok(!shown($("migrationName")));
  assert.equal($("buildConfiguration").value, "Release");
  assert.deepEqual(
    [...$("targetMigration").options].map((o) => [o.value, o.textContent]),
    [
      ["", "<Latest> (AddMeters)"],
      ["20240201000000_AddMeters", "AddMeters"],
      ["20240101000000_Initial", "Initial"],
      ["0", "0"],
    ],
    "MbsDbContext's migrations, newest first",
  );
  $("context").value = "Mbs.Core.AuditDb";
  fire(p, $("context"), "change");
  assert.deepEqual([...$("targetMigration").options].map((o) => o.value), ["", "20240301000000_Audit", "0"]);

  // The default connection is used until unchecked.
  assert.equal($("useDefaultConnection").checked, true);
  assert.equal($("connection").disabled, true);
  assert.deepEqual(
    [...$("connectionNames").options].map((o) => o.value),
    ["Name=ConnectionStrings:Default", "Name=ConnectionStrings:Legacy"],
    "the startup project's appsettings names",
  );
  $("useDefaultConnection").checked = false;
  fire(p, $("useDefaultConnection"), "change");
  assert.equal($("connection").disabled, false);
  $("connection").value = "Name=ConnectionStrings:Legacy";
  fire(p, $("connection"), "input");
  await sleep(150);
  const sent = p.posted.at(-1).options;
  assert.equal(sent.customConnection, true);
  assert.equal(sent.connection, "Name=ConnectionStrings:Legacy");
}

// --- Remove Last Migration --------------------------------------------------------
{
  const p = page();
  p.deliver(init("removeMigration"));
  const $ = (id) => p.doc.getElementById(id);
  assert.ok(shown($("lastMigration")));
  assert.equal($("lastMigration").textContent, "AddMeters20240201000000_AddMeters");
  assert.ok(shown($("force")));
  $("migrationsProject").value = CORE;
  fire(p, $("migrationsProject"), "change");
  assert.match($("lastMigration").textContent, /No migrations found/);
  // Cancel closes without submitting.
  $("cancel").click();
  assert.equal(p.closed(), 1);
  assert.ok(!p.posted.some((m) => m.type === "submit"));
}

// --- Generate SQL Script ------------------------------------------------------------
{
  const p = page();
  p.deliver(init("generateScript", { idempotent: true }));
  const $ = (id) => p.doc.getElementById(id);
  assert.deepEqual([...$("fromMigration").options].map((o) => o.value), ["0", "20240101000000_Initial", "20240201000000_AddMeters"]);
  assert.deepEqual([...$("toMigration").options].map((o) => o.value), ["", "20240201000000_AddMeters", "20240101000000_Initial", "0"]);
  assert.equal($("fromMigration").value, "0");
  assert.equal($("toMigration").value, "");
  assert.equal($("idempotent").checked, true, "remembered");
  assert.ok(shown($("outputFile")) && shown($("noTransactions")));
  assert.ok(!shown($("outputDir")));
  $("toMigration").value = "20240101000000_Initial";
  fire(p, $("toMigration"), "change");
  await sleep(150);
  const sent = p.posted.at(-1).options;
  assert.deepEqual([sent.fromMigration, sent.toMigration, sent.idempotent], ["0", "20240101000000_Initial", true]);
}

// --- Drop Database -----------------------------------------------------------------
{
  const p = page();
  p.deliver(init("dropDatabase"));
  const $ = (id) => p.doc.getElementById(id);
  assert.ok(shown($("dryRun")));
  assert.ok($("ok").classList.contains("danger"));
  assert.ok(shown($("context")));
}

// --- Scaffold DbContext -----------------------------------------------------------
{
  const p = page();
  p.deliver(init("scaffoldDbContext", { provider: "Oracle.EntityFrameworkCore", entitiesDir: "Entities" }));
  const $ = (id) => p.doc.getElementById(id);
  assert.equal($("migrationsProjectLabel").textContent, "Project:");
  assert.ok(!shown($("context")), "it makes a context instead");
  assert.ok(!shown($("useDefaultConnection")));
  assert.equal(p.doc.activeElement, $("scaffoldConnection"));
  assert.deepEqual([...$("providers").options].map((o) => o.value), ["Oracle.EntityFrameworkCore", "Microsoft.EntityFrameworkCore.SqlServer"]);
  assert.equal($("provider").value, "Oracle.EntityFrameworkCore");
  assert.equal($("entitiesDir").value, "Entities");
  $("scaffoldConnection").value = "Name=ConnectionStrings:Legacy";
  $("contextName").value = "LegacyDb";
  $("tables").value = "meters, tariffs";
  $("scaffoldForce").checked = true;
  $("noPluralize").checked = true;
  fire(p, $("tables"), "input");
  await sleep(150);
  const sent = p.posted.at(-1).options;
  assert.equal(sent.connection, "Name=ConnectionStrings:Legacy");
  assert.equal(sent.context, "", "no --context of an existing class");
  assert.equal(sent.contextName, "LegacyDb");
  assert.equal(sent.tables, "meters, tariffs");
  assert.equal(sent.force, true);
  assert.equal(sent.noPluralize, true);
}

console.log("dialog.js: all checks passed");
