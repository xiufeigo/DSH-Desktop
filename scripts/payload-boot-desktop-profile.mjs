#!/usr/bin/env node
/**
 * Payload-side desktop profile boot entry.
 *
 * Staged by scripts/prepare-payload.mjs to <payload>/app/boot-desktop-profile.mjs and picked up
 * by the packaged shell (rune/apps/dsh-shell) when it prefers the payload tree.
 *
 * Same shape as scripts/boot-desktop-profile.mjs, but the resolution anchor is the payload's own
 * `@deepseek-ai/dsh` package. That is what makes `@deepseek-ai/dsh-app-boot` resolve to the
 * packaging-generated shadow copy (`@deepseek-ai/node_modules/@deepseek-ai/dsh-app-boot`) which
 * carries the installation resolution cache fast path; anchoring at the app root would load the
 * unpatched upstream copy and silently lose the cache.
 */
import { createRequire } from "node:module";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const appDir = fileURLToPath(new URL(".", import.meta.url));
const req = createRequire(join(appDir, "node_modules", "@deepseek-ai", "dsh", "package.json"));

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
for (const stream of [process.stdout, process.stderr]) {
  stream.on("error", (err) => {
    const code = err && err.code;
    const message = err && err.message ? err.message : err;
    try {
      process.stderr.write(`[payload-boot-desktop-profile] stream ${code} ${message}\n`);
    } catch {}
  });
}

process.on("uncaughtException", (err) => {
  if (benignStreamError(err)) {
    console.error("[payload-boot-desktop-profile] non-fatal stream error:", (err && err.code) || "", err && err.message ? err.message : err);
    return;
  }
  console.error("[payload-boot-desktop-profile] uncaughtException:", err);
  process.exit(1);
});

process.on("unhandledRejection", (reason) => {
  if (benignStreamError(reason)) {
    console.error("[payload-boot-desktop-profile] non-fatal rejection:", (reason && reason.code) || "", reason && reason.message ? reason.message : reason);
    return;
  }
  console.error("[payload-boot-desktop-profile] unhandledRejection:", reason);
});

const { profile, patchFiles, args } = parseArgs(process.argv.slice(2));
try {
  const { runProfile } = await import(pathToFileURL(req.resolve("@deepseek-ai/dsh/profile-boot")).href);
  const { loadLayeredEnv, StartupError } = await import(pathToFileURL(req.resolve("@deepseek-ai/dsh-app-boot")).href);
  await runProfile({ environment: loadLayeredEnv("dsh"), profile, patchFiles, args });
} catch (err) {
  if (err instanceof StartupError) {
    console.error("[payload-boot-desktop-profile] StartupError:", err.message);
  } else {
    console.error("[payload-boot-desktop-profile] failed:", err);
  }
  process.exit(1);
}
