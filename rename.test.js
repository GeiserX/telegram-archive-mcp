"use strict";

const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { spawnSync } = require("node:child_process");
const pkg = require("./package.json");
const server = require("./server.json");
const legacy = require("./deprecated/telegram-archive-mcp/package.json");

test("the registry, npm and image label identify the same server", () => {
  assert.equal(pkg.name, "archive-tg-mcp");
  assert.equal(server.name, "io.github.GeiserX/archive-tg-mcp");
  assert.equal(pkg.mcpName, server.name);
  const npm = server.packages.find(p => p.registryType === "npm");
  assert.equal(npm.identifier, pkg.name);
  assert.equal(npm.version, pkg.version);
  const dockerfile = fs.readFileSync(path.join(__dirname, "Dockerfile"), "utf8");
  assert.ok(dockerfile.includes(`LABEL io.modelcontextprotocol.server.name="${server.name}"`));
});

test("both npm commands and the old package forward arguments over stdio", t => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "archive-tg-"));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  const installed = path.join(root, "node_modules", pkg.name);
  fs.mkdirSync(path.join(installed, "bin"), { recursive: true });
  for (const file of ["package.json", "run.js", "postinstall.js"]) {
    fs.copyFileSync(path.join(__dirname, file), path.join(installed, file));
  }
  // Stand in for the downloaded release binary. Never fetch an asset in this test.
  fs.writeFileSync(path.join(installed, "bin", "telegram-archive-mcp"),
    '#!/bin/sh\necho "$TRANSPORT $1"\nexit 7\n', { mode: 0o755 });

  function probe(command) {
    const result = spawnSync(command, ["--version"], { encoding: "utf8" });
    assert.ifError(result.error);
    assert.equal(result.status, 7, result.stderr);
    assert.equal(result.stdout, "stdio --version\n");
    return result.stderr;
  }
  assert.equal(legacy.name, "telegram-archive-mcp");
  assert.ok(legacy.dependencies[pkg.name]);
  for (const command of [pkg.name, legacy.name]) {
    assert.equal(pkg.bin[command], "run.js");
    const link = path.join(root, command);
    fs.symlinkSync(path.join(installed, pkg.bin[command]), link);
    assert.equal(probe(link), "");
  }
  const shim = path.join(root, "shim.js");
  fs.copyFileSync(path.join(__dirname, "deprecated", legacy.name, legacy.bin[legacy.name]), shim);
  assert.match(probe(shim), /deprecated.*archive-tg-mcp/);
});
