#!/usr/bin/env node
import { pathToFileURL } from "node:url";
import { dirname, join } from "node:path";
import { createRequire } from "node:module";

const __dirname = dirname(new URL(import.meta.url).pathname.replace(/^\/([A-Za-z]:)/, "$1"));
const rootDir = dirname(__dirname);
const req = createRequire(join(rootDir, "package.json"));

const { runProfile } = await import(pathToFileURL(req.resolve("@deepseek-ai/dsh/profile-boot")).href);
const { loadLayeredEnv, StartupError } = await import(
  pathToFileURL(req.resolve("@deepseek-ai/dsh-app-boot")).href
);

function parseArgs(argv) {
  let profile = "desktop";
  const patchFiles = [];
  const args = [];
  let inAppArgs = false;
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (!inAppArgs && a === "--profile" && i + 1 < argv.length) {
      profile = argv[++i];
    } else if (!inAppArgs && a === "--patch" && i + 1 < argv.length) {
      patchFiles.push(argv[++i]);
    } else {
      inAppArgs = true;
      args.push(a);
    }
  }
  return { profile, patchFiles, args };
}

function benignStreamError(err) {
  const code = err && err.code;
  return code === "EADDRINUSE" || code === "EPIPE" || code === "ERR_STREAM_DESTROYED" || String(err).includes("EADDRINUSE");
}

// stdout 的读取端关掉时，node 会把下一次 console.log 抛成 EPIPE。
// 那是日志管道断了，不是 host 死了。不挂监听的话它会变成 uncaughtException 把进程带走。
let loggedStreamError = false;
for (const stream of [process.stdout, process.stderr]) {
  stream.on("error", (err) => {
    if (!loggedStreamError) {
      loggedStreamError = true;
      const code = (err && err.code) || "";
      const message = (err && err.message) || err;
      try {
        process.stderr.write(`[boot-desktop-profile] stream ${code} ${message}\n`);
      } catch {}
    }
  });
}

process.on("uncaughtException", (err) => {
  if (benignStreamError(err)) {
    console.error("[boot-desktop-profile] non-fatal stream error:", (err && err.code) || "", err && err.message ? err.message : err);
    return;
  }
  console.error("[boot-desktop-profile] uncaughtException:", err);
  process.exit(1);
});

process.on("unhandledRejection", (reason) => {
  if (benignStreamError(reason)) {
    console.error("[boot-desktop-profile] non-fatal rejection:", reason && reason.message ? reason.message : reason);
    return;
  }
  console.error("[boot-desktop-profile] unhandledRejection:", reason);
});

const { profile, patchFiles, args } = parseArgs(process.argv.slice(2));
try {
  await runProfile({
    environment: loadLayeredEnv("dsh"),
    profile,
    patchFiles,
    args,
  });
} catch (err) {
  if (err instanceof StartupError) {
    console.error("[boot-desktop-profile] StartupError:", err.message);
  } else {
    console.error("[boot-desktop-profile] failed:", err);
  }
  process.exit(1);
}
