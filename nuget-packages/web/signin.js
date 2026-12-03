// The Sign In dialog: a username and a password or token for one package
// source, saved by the plugin in the user-wide NuGet.Config through
// `dotnet nuget update source`, so the CLI, builds and this plugin use them.
// The page waits for the plugin's `result`: on success it closes, otherwise
// it shows why and stays open.
(() => {
  "use strict";

  const ide = window.openidea;
  const $ = (id) => document.getElementById(id);
  const send = (message) => ide && ide.postMessage(JSON.stringify(message));
  const close = () => ide && ide.dialog && ide.dialog.close();

  // On macOS the IDE puts its own Close button under every plugin dialog.
  const mac = /^Mac/.test(navigator.platform || "") || /Macintosh/.test(navigator.userAgent || "");
  document.documentElement.classList.toggle("host-close", mac);

  let waiting = false;

  function sync() {
    $("ok").disabled = waiting || !$("username").value.trim() || !$("password").value.trim();
  }

  function init(m) {
    $("source").textContent = m.source;
    $("url").textContent = m.url || "";
    $("github").hidden = !m.github;
    $("passwordLabel").textContent = m.github ? "Token:" : "Password:";
    const storage = $("storage");
    storage.replaceChildren();
    if (m.userConfig) {
      const path = document.createElement("span");
      path.className = "path";
      path.textContent = m.userConfig;
      storage.append(
        "Saved in your user NuGet.Config, ",
        path,
        ", so builds and the terminal use them too. NuGet keeps passwords there in clear text except on Windows.",
      );
    } else {
      storage.textContent = "No user-wide NuGet.Config was found.";
    }
    $("loading").hidden = true;
    $("form").hidden = false;
    $("username").focus();
    sync();
  }

  function result(m) {
    waiting = false;
    if (m.ok) {
      $("password").value = "";
      close();
      return;
    }
    $("error").textContent = m.error || "The credentials were not saved.";
    sync();
  }

  $("form").addEventListener("input", () => {
    $("error").textContent = "";
    sync();
  });
  $("form").addEventListener("submit", (e) => {
    e.preventDefault();
    if ($("ok").disabled) return;
    waiting = true;
    sync();
    send({ type: "submit", username: $("username").value.trim(), password: $("password").value.trim() });
  });
  $("cancel").addEventListener("click", close);
  $("createToken").addEventListener("click", (e) => {
    e.preventDefault();
    send({ type: "createToken" });
  });

  if (ide) {
    ide.onMessage((text) => {
      let m;
      try {
        m = JSON.parse(text);
      } catch {
        return;
      }
      if (m.type === "init") init(m);
      else if (m.type === "result") result(m);
    });
    send({ type: "ready" });
  } else {
    $("loading").textContent = "Open this page from OpenIDEA.";
  }
})();
