#!/usr/bin/env node
"use strict";

// stdout belongs to the MCP client. Loading the launcher preserves argv and exit status.
console.error("telegram-archive-mcp is deprecated. Use archive-tg-mcp instead.");
require("archive-tg-mcp/run.js");
