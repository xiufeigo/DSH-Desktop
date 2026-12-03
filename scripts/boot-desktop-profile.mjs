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

process.on("uncaughtException", (err) => {
  if (err && (err.code === "EADDRINUSE" || String(err).includes("EADDRINUSE"))) {
    console.error("[boot-desktop-profile] non-fatal port conflict (Electron desktop likely active):", err.message || err);
    return;
  }
  console.error("[boot-desktop-profile] uncaughtException:", err);
  process.exit(1);
});

process.on("unhandledRejection", (reason) => {
  if (reason && (reason.code === "EADDRINUSE" || String(reason).includes("EADDRINUSE"))) {
    console.error("[boot-desktop-profile] non-fatal rejection (EADDRINUSE):", reason.message || reason);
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
