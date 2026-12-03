// Headless check of web/signin.js: init → fields, submit → waits for the result.
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";

const dir = fileURLToPath(new URL("../..", import.meta.url));
const html = readFileSync(`${dir}/web/signin.html`, "utf8").replace(/<script src="signin.js"><\/script>/, "");
const script = readFileSync(`${dir}/web/signin.js`, "utf8");

const dom = new JSDOM(html, { runScripts: "outside-only" });
const w = dom.window;
const posted = [];
const listeners = [];
let closed = 0;
w.openidea = { postMessage: (t) => posted.push(JSON.parse(t)), onMessage: (fn) => listeners.push(fn), dialog: { close: () => closed++ } };
w.eval(script);
const $ = (id) => w.document.getElementById(id);
const deliver = (m) => listeners.forEach((fn) => fn(JSON.stringify(m)));
const type = (id, value) => {
  $(id).value = value;
  $(id).dispatchEvent(new w.Event("input", { bubbles: true }));
};

assert.deepEqual(posted, [{ type: "ready" }]);
deliver({ type: "init", source: "Hayen_Github_Packages", url: "https://nuget.pkg.github.com/acme/index.json", userConfig: "/Users/me/.nuget/NuGet/NuGet.Config", github: true });
assert.equal($("form").hidden, false);
assert.equal($("github").hidden, false);
assert.equal($("passwordLabel").textContent, "Token:");
assert.match($("storage").textContent, /\/Users\/me\/\.nuget\/NuGet\/NuGet\.Config/);
assert.equal($("ok").disabled, true, "both fields first");
assert.equal(w.document.activeElement, $("username"));

$("createToken").click();
assert.deepEqual(posted.at(-1), { type: "createToken" });

type("username", " octo ");
type("password", "ghp_x");
assert.equal($("ok").disabled, false);
$("form").dispatchEvent(new w.Event("submit", { bubbles: true, cancelable: true }));
assert.deepEqual(posted.at(-1), { type: "submit", username: "octo", password: "ghp_x" });
assert.equal($("ok").disabled, true, "waits for the plugin");

deliver({ type: "result", ok: false, error: "Unable to save." });
assert.equal($("error").textContent, "Unable to save.");
assert.equal(closed, 0, "stays open to fix it");
$("form").dispatchEvent(new w.Event("submit", { bubbles: true, cancelable: true }));
deliver({ type: "result", ok: true, error: null });
assert.equal(closed, 1);
assert.equal($("password").value, "", "not kept in the page");

console.log("signin.js: all checks passed");
