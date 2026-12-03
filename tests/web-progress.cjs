// Optional DOM test: install jsdom@26.1.0 in a temporary prefix and run
// NODE_PATH=<prefix>/node_modules node --test tests/web-progress.cjs
const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const { join } = require("node:path");
const test = require("node:test");
const vm = require("node:vm");
const { JSDOM } = require("jsdom");

const asset = (name) => readFileSync(join(__dirname, "../src/web", name), "utf8");

test("source progress, prompts and logs survive job polling and transitions", (t) => {
  const dom = new JSDOM(asset("index.html"), { url: "http://localhost", runScripts: "outside-only" });
  t.after(() => dom.window.close());
  dom.window.matchMedia = () => ({ matches: false });
  const ctx = dom.getInternalVMContext();
  for (const file of ["views.js", "app.js"]) vm.runInContext(asset(file), ctx, { filename: file });
  const $ = (id) => dom.window.document.getElementById(id);
  const render = (changes) => {
    Object.assign(ctx.report, changes);
    vm.runInContext("job = report; renderJob()", ctx);
  };
  ctx.report = { id: 1, operation: "get", status: "running", log: "build stdout\nbuild stderr" };
  render({ source_progress: { label: "Preparing TAP", active: true } });
  assert.equal($("source-label").textContent, "Preparing TAP");
  assert.equal($("source-bar").hidden, false);
  assert.equal($("cancel").hidden, false);
  assert.equal($("source-log").open, false);
  assert.equal($("log").closest("details"), $("source-log"));
  assert.equal($("log").textContent, ctx.report.log);

  $("source-log").open = true;
  const text = "Install /output/tap under /target path? [y/N]";
  render({ prompt: { number: 1, text } });
  assert.equal($("source-log").open, true);
  assert.equal($("source-bar").hidden, true);
  assert.equal($("prompt").hidden, false);
  assert.equal($("question").textContent, text);
  assert.equal($("question").closest("details"), $("live-job"));

  const done = { label: "TAP installed: /output/tap", active: false };
  render({ prompt: null, source_progress: done });
  assert.equal($("source-bar").hidden, true);
  render({ status: "done" });
  assert.equal($("live-job").open, true);
  assert.equal($("source-label").textContent, done.label);
  assert.equal($("source-label").closest("details"), $("live-job"));
  assert.equal($("save").hidden, false);

  render({ id: 2, status: "failed", source_progress: { label: "Installing TAP", active: true } });
  assert.equal($("source-bar").hidden, true);
  assert.match($("source-label").textContent, /failed/i);
  assert.equal($("source-log").hidden, false);
  assert.equal($("source-log").open, false);
  assert.equal($("log").textContent, ctx.report.log);
  render({ status: "cancelled" });
  assert.equal($("source-bar").hidden, true);
  assert.equal($("source-phase").hidden, true);

  render({ id: 5, operation: "build", status: "running", source_progress: { label: "Preparing TAP", active: true } });
  assert.equal($("source-bar").getAttribute("role"), "progressbar");
  assert.equal($("source-bar").hidden, false);
  render({ status: "done" });
  assert.equal($("source-phase").dataset.state, "done");
  assert.equal($("source-label").textContent, "Build complete");
  assert.equal($("source-bar").hidden, true);

  // A release get is not a compact job. JSON result jobs still use their own renderer.
  render({ id: 3, operation: "get", status: "running", source_progress: undefined });
  assert.equal($("source-log").hidden, true);
  assert.equal($("log").closest("details"), $("live-job"));
  assert.equal($("log").hidden, false);
  render({ id: 4, operation: "doctor", status: "done", log: '{"checks":[]}' });
  assert.equal($("log").hidden, true);
  assert.ok($("result").querySelector("table"));
});
