// The dialogs of Rider's Tools › Entity Framework Core menu: Add Migration,
// Remove Last Migration, Generate SQL Script, Update Database, Drop Database
// and Scaffold DbContext.
//
// The plugin sends `init` (the solution and the starting choices); the page
// filters the lists as projects change, asks the plugin for a `preview` of the
// command line after each edit, and on OK sends `submit` and closes. Help links
// and the folder/file buttons go through the plugin too (`help`, `browse` →
// `browsed`): the page has no network or file access of its own.
(() => {
  "use strict";

  const ide = window.openidea;
  const $ = (id) => document.getElementById(id);
  const send = (message) => ide && ide.postMessage(JSON.stringify(message));
  const close = () => ide && ide.dialog && ide.dialog.close();

  const form = $("form");
  // On macOS the IDE puts its own Close button under every plugin dialog, so
  // the page's Cancel would be a second one.
  const mac = /^Mac/.test(navigator.platform || "") || /Macintosh/.test(navigator.userAgent || "");
  document.documentElement.classList.toggle("host-close", mac);
  const ids = [
    "migrationsProject",
    "startupProject",
    "context",
    "migrationName",
    "outputDir",
    "force",
    "fromMigration",
    "toMigration",
    "outputFile",
    "idempotent",
    "noTransactions",
    "targetMigration",
    "useDefaultConnection",
    "connection",
    "dryRun",
    "scaffoldConnection",
    "provider",
    "entitiesDir",
    "entitiesNamespace",
    "contextName",
    "contextDir",
    "contextNamespace",
    "schemas",
    "tables",
    "dataAnnotations",
    "useDatabaseNames",
    "noOnconfiguring",
    "noPluralize",
    "scaffoldForce",
    "noBuild",
    "buildConfiguration",
    "targetFramework",
    "verbose",
    "additionalArguments",
  ];
  const fields = Object.fromEntries(ids.map((id) => [id, $(id)]));

  /** The `init` message: { operation, root, solution, contextsByProject, configurations, providers, tools, options }. */
  let state = null;
  let valid = false;
  let previewTimer = 0;
  /** Fields the user typed in: their defaults no longer follow the projects. */
  const touched = new Set();

  // --- Helpers ---------------------------------------------------------------

  const option = (value, label, title) => {
    const o = document.createElement("option");
    o.value = value;
    o.textContent = label;
    if (title) o.title = title;
    return o;
  };

  const fill = (select, items, wanted) => {
    select.replaceChildren(...items);
    const values = [...select.querySelectorAll("option")].map((o) => o.value);
    select.value = values.includes(wanted) ? wanted : (values[0] ?? "");
  };

  const slashes = (p) => (p || "").replace(/\\/g, "/");
  const dirOf = (p) => slashes(p).slice(0, Math.max(0, slashes(p).lastIndexOf("/")));
  const project = (path) => state.solution.projects.find((p) => p.path === path);
  const is = (op) => state.operation === op;

  /** Project names, with the folder when two projects share a name. */
  const projectLabel = (p) => {
    const twins = state.solution.projects.filter((q) => q.name === p.name).length > 1;
    return twins ? `${p.name} (${p.relativePath})` : p.name;
  };

  const contextFor = (fullName) => state.solution.contexts.find((c) => c.fullName === fullName);

  /** The migrations of the chosen context in the chosen migrations project, oldest first. */
  const migrations = () => {
    const mp = fields.migrationsProject.value;
    const ctx = contextFor(fields.context.value);
    const single = state.solution.contexts.length <= 1;
    return state.solution.migrations.filter((m) => {
      if (m.project !== mp) return false;
      if (!ctx) return true;
      if (!m.context) return single;
      const raw = m.context.trim().replace(/^global::/, "");
      return raw === ctx.fullName || (!raw.includes(".") && raw === ctx.name);
    });
  };

  // --- Lists that depend on other choices -----------------------------------

  function fillProjects() {
    const projects = state.solution.projects;
    fill(
      fields.migrationsProject,
      projects.map((p) => option(p.path, projectLabel(p), p.relativePath)),
      state.options.migrationsProject,
    );

    const group = (label, list) => {
      const g = document.createElement("optgroup");
      g.label = label;
      g.append(...list.map((p) => option(p.path, projectLabel(p), p.relativePath)));
      return g;
    };
    const executables = projects.filter((p) => p.kind === "executable");
    const others = projects.filter((p) => p.kind !== "executable");
    const groups = [];
    if (executables.length) groups.push(group("Executable projects", executables));
    if (others.length) groups.push(group(executables.length ? "Other projects" : "Projects", others));
    fill(fields.startupProject, groups, state.options.startupProject);
  }

  function fillContexts(wanted) {
    const names = state.contextsByProject[fields.migrationsProject.value] || [];
    // Class names, as Rider shows them; the full name when two share one.
    const short = (n) => (contextFor(n) || { name: n }).name;
    const items = names.map((n) => {
      const c = contextFor(n);
      const twins = names.filter((m) => short(m) === short(n)).length > 1;
      return option(n, twins ? n : short(n), c ? `${n}\n${c.file}` : n);
    });
    if (!items.length) items.push(option("", "(none found: EF Core picks the only one)"));
    fill(fields.context, items, wanted ?? fields.context.value);
  }

  function fillFrameworks(wanted) {
    const p = project(fields.startupProject.value);
    const tfms = p ? p.targetFrameworks : [];
    // EF needs --framework only when the startup project targets several.
    const items = tfms.length > 1 ? [] : [option("", "<Default>", tfms[0])];
    items.push(...tfms.map((t) => option(t, t)));
    fill(fields.targetFramework, items, wanted ?? (tfms.length > 1 ? fields.targetFramework.value : ""));
  }

  /** `Name=ConnectionStrings:<key>` for the startup project's appsettings keys. */
  function fillConnections() {
    const p = project(fields.startupProject.value);
    const names = (p && p.connectionNames) || [];
    $("connectionNames").replaceChildren(...names.map((n) => option(`Name=ConnectionStrings:${n}`, n)));
  }

  /** Where the newest migration of the context lives, relative to its project; else Migrations. */
  function defaultMigrationsFolder() {
    const list = migrations();
    const last = list[list.length - 1];
    const projectDir = dirOf(fields.migrationsProject.value);
    if (last) {
      const dir = dirOf(last.file);
      if (dir === projectDir) return "";
      if (dir.startsWith(projectDir + "/")) return dir.slice(projectDir.length + 1);
    }
    return "Migrations";
  }

  function fillMigrationInfo() {
    const list = migrations();
    const latest = list[list.length - 1];
    if (is("removeMigration")) {
      const box = $("lastMigration");
      if (latest) {
        const name = document.createElement("strong");
        name.textContent = latest.name;
        const id = document.createElement("span");
        id.className = "id";
        id.textContent = latest.id;
        box.replaceChildren(name, id);
      } else {
        const none = document.createElement("span");
        none.className = "none";
        none.textContent = "No migrations found for this DbContext; EF Core will look for itself.";
        box.replaceChildren(none);
      }
    }
    const newestFirst = [...list].reverse().map((m) => option(m.id, m.name, m.id));
    if (is("updateDatabase")) {
      const items = [option("", latest ? `<Latest> (${latest.name})` : "<Latest>"), ...newestFirst, option("0", "0")];
      fill(fields.targetMigration, items, fields.targetMigration.value || state.options.targetMigration || "");
    }
    if (is("generateScript")) {
      const from = [option("0", "0 (empty database)"), ...list.map((m) => option(m.id, m.name, m.id))];
      fill(fields.fromMigration, from, fields.fromMigration.value || state.options.fromMigration || "0");
      const to = [
        option("", latest ? `<Latest> (${latest.name})` : "<Latest>"),
        ...newestFirst.map((o) => o.cloneNode(true)),
        option("0", "0 (empty database)"),
      ];
      fill(fields.toMigration, to, fields.toMigration.value || state.options.toMigration || "");
    }
    if (is("addMigration") && !touched.has("outputDir")) fields.outputDir.value = defaultMigrationsFolder();
  }

  function syncConnection() {
    fields.connection.disabled = fields.useDefaultConnection.checked;
  }

  // --- Reading the form and talking to the plugin ---------------------------

  function options() {
    const v = (id) => fields[id].value;
    const on = (id) => fields[id].checked;
    const scaffold = is("scaffoldDbContext");
    return {
      migrationsProject: v("migrationsProject"),
      startupProject: v("startupProject"),
      context: scaffold ? "" : v("context"),
      buildConfiguration: v("buildConfiguration"),
      targetFramework: v("targetFramework"),
      noBuild: on("noBuild"),
      verbose: on("verbose"),
      additionalArguments: v("additionalArguments"),
      migrationName: v("migrationName"),
      outputDir: v("outputDir"),
      force: scaffold ? on("scaffoldForce") : on("force"),
      fromMigration: v("fromMigration"),
      toMigration: v("toMigration"),
      outputFile: v("outputFile"),
      idempotent: on("idempotent"),
      noTransactions: on("noTransactions"),
      targetMigration: v("targetMigration"),
      customConnection: !on("useDefaultConnection"),
      connection: scaffold ? v("scaffoldConnection") : v("connection"),
      dryRun: on("dryRun"),
      provider: v("provider"),
      contextName: v("contextName"),
      contextDir: v("contextDir"),
      contextNamespace: v("contextNamespace"),
      entitiesDir: v("entitiesDir"),
      entitiesNamespace: v("entitiesNamespace"),
      schemas: v("schemas"),
      tables: v("tables"),
      dataAnnotations: on("dataAnnotations"),
      useDatabaseNames: on("useDatabaseNames"),
      noOnconfiguring: on("noOnconfiguring"),
      noPluralize: on("noPluralize"),
    };
  }

  function schedulePreview() {
    valid = false;
    $("ok").disabled = true;
    clearTimeout(previewTimer);
    previewTimer = setTimeout(() => send({ type: "preview", options: options() }), 120);
  }

  function showPreview(message) {
    const errors = message.errors || [];
    $("commandLine").textContent = message.commandLine || "";
    $("errors").textContent = errors.join(" ");
    valid = errors.length === 0;
    $("ok").disabled = !valid;
    const nameError = errors.some((e) => /migration named|valid C# identifier|name for the migration/i.test(e));
    fields.migrationName.setAttribute(
      "aria-invalid",
      String(is("addMigration") && nameError && fields.migrationName.value !== ""),
    );
  }

  function init(message) {
    state = message;
    const op = state.operation;
    for (const el of document.querySelectorAll("[data-op]")) el.hidden = !el.dataset.op.split(" ").includes(op);
    for (const el of document.querySelectorAll("[data-not-op]")) el.hidden = el.dataset.notOp.split(" ").includes(op);
    $("migrationsProjectLabel").textContent = op === "scaffoldDbContext" ? "Project:" : "Migrations project:";
    if (op === "dropDatabase") $("ok").classList.add("danger");

    const o = state.options;
    const configurations = [...state.configurations];
    fill(
      fields.buildConfiguration,
      configurations.map((c) => option(c, c)),
      o.buildConfiguration || configurations[0] || "",
    );
    $("providers").replaceChildren(...(state.providers || []).map((p) => option(p, p)));
    $("tools").textContent = state.tools || "Unknown";

    fillProjects();
    fillContexts(o.context);
    fillFrameworks(o.targetFramework);
    fillConnections();

    fields.migrationName.value = o.migrationName || "";
    if (o.outputDir) {
      fields.outputDir.value = o.outputDir;
      touched.add("outputDir");
    }
    fillMigrationInfo();
    fields.force.checked = false;
    fields.scaffoldForce.checked = false;
    fields.outputFile.value = o.outputFile || "";
    fields.idempotent.checked = !!o.idempotent;
    fields.noTransactions.checked = !!o.noTransactions;
    fields.useDefaultConnection.checked = true;
    fields.connection.value = "";
    fields.scaffoldConnection.value = "";
    fields.dryRun.checked = false;
    fields.provider.value = o.provider || "";
    for (const id of ["entitiesDir", "entitiesNamespace", "contextDir", "contextNamespace"]) fields[id].value = o[id] || "";
    fields.contextName.value = "";
    fields.schemas.value = "";
    fields.tables.value = "";
    for (const id of ["dataAnnotations", "useDatabaseNames", "noOnconfiguring", "noPluralize"]) fields[id].checked = !!o[id];
    fields.noBuild.checked = !!o.noBuild;
    fields.verbose.checked = !!o.verbose;
    fields.additionalArguments.value = o.additionalArguments || "";
    syncConnection();

    $("loading").hidden = true;
    form.hidden = false;
    const first = {
      addMigration: fields.migrationName,
      updateDatabase: fields.targetMigration,
      generateScript: fields.fromMigration,
      scaffoldDbContext: fields.scaffoldConnection,
    }[op];
    (first || fields.migrationsProject).focus();
    schedulePreview();
  }

  // --- Events -----------------------------------------------------------------

  fields.migrationsProject.addEventListener("change", () => {
    fillContexts();
    fillMigrationInfo();
  });
  fields.context.addEventListener("change", fillMigrationInfo);
  fields.startupProject.addEventListener("change", () => {
    fillFrameworks();
    fillConnections();
  });
  fields.useDefaultConnection.addEventListener("change", () => {
    syncConnection();
    if (!fields.useDefaultConnection.checked) fields.connection.focus();
  });
  fields.outputDir.addEventListener("input", () => touched.add("outputDir"));
  form.addEventListener("input", () => state && schedulePreview());
  form.addEventListener("change", () => state && schedulePreview());

  for (const button of document.querySelectorAll("[data-browse]")) {
    button.addEventListener("click", () => send({ type: "browse", field: button.dataset.browse, options: options() }));
  }
  $("help").addEventListener("click", () => send({ type: "help", topic: "command" }));
  $("projectsHelp").addEventListener("click", (e) => {
    e.preventDefault();
    send({ type: "help", topic: "projects" });
  });
  $("togglePreview").addEventListener("click", () => {
    const section = $("preview");
    section.hidden = !section.hidden;
    $("togglePreview").setAttribute("aria-pressed", String(!section.hidden));
    if (!section.hidden && section.scrollIntoView) section.scrollIntoView({ block: "nearest" });
  });

  form.addEventListener("submit", (e) => {
    e.preventDefault();
    if (!state || !valid) return;
    send({ type: "submit", options: options() });
    // The message is on its way; the plugin runs the command after the dialog is gone.
    setTimeout(close, 0);
  });
  $("cancel").addEventListener("click", close);

  if (ide) {
    ide.onMessage((text) => {
      let message;
      try {
        message = JSON.parse(text);
      } catch {
        return;
      }
      if (message.type === "init") init(message);
      else if (message.type === "preview" && state) showPreview(message);
      else if (message.type === "browsed" && state && fields[message.field]) {
        fields[message.field].value = message.value;
        touched.add(message.field);
        schedulePreview();
      }
    });
    send({ type: "ready" });
  } else {
    $("loading").textContent = "Open this page from OpenIDEA.";
  }
})();
