import { execFileSync, spawn } from "node:child_process";
import { createHmac } from "node:crypto";
import { copyFile, mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { setTimeout as delay } from "node:timers/promises";

const repo = fileURLToPath(new URL("../../", import.meta.url));
const android = path.join(repo, "android");
const serial = process.argv[2];
if (!/^emulator-\d+$/.test(serial ?? "")) throw new Error("Pass a dedicated Android emulator serial.");
const sdk = process.env.ANDROID_HOME || process.env.ANDROID_SDK_ROOT;
const adbPath = sdk ? path.join(sdk, "platform-tools", process.platform === "win32" ? "adb.exe" : "adb") : "adb";
const adb = (...args) => execFileSync(adbPath, ["-s", serial, ...args], { encoding: "utf8" });
const binary = path.resolve(process.argv[3] || path.join(repo, "desktop/target/debug/narolink"));
const temp = await mkdtemp(path.join(os.tmpdir(), "naro-android-"));
const cli = path.join(repo, "tests/mock-cli.mjs");
const hosts = [];
const forwardedPorts = [];

async function startHost(name) {
  const root = path.join(temp, name);
  const cwd = path.join(root, "worktree");
  const state = path.join(root, "state");
  const listener = net.createServer();
  await new Promise(resolve => listener.listen(0, "127.0.0.1", resolve));
  const port = listener.address().port;
  await new Promise(resolve => listener.close(resolve));
  for (const part of ["worktree", "state", "codex/sessions", "claude/projects/workspace", "antigravity", "shared workspace"]) {
    await mkdir(path.join(root, part), { recursive: true });
  }
  await writeFile(path.join(cwd, "mock-rollout.jsonl"), "history\n");
  await writeFile(path.join(cwd, "README.md"), "# Android fixture\n");
  await copyFile(path.join(repo, "web/public/icons/180.png"), path.join(cwd, "preview file.png"));
  const host = spawn(binary, ["--web-only"], {
    cwd, stdio: "ignore",
    env: { ...process.env, NAROLINK_PORT: String(port), NAROLINK_STATE_DIR: state, NAROLINK_PUBLIC_URL: "",
      NAROLINK_RELAY_URL: "", NAROLINK_RELAY_TOKEN: "", NAROLINK_DEVICE_NAME: name,
      NAROLINK_CODEX_CLI: cli, NAROLINK_CLAUDE_CLI: cli, NAROLINK_AGY_CLI: cli,
      NAROLINK_TEST_WORKSPACE: cwd, NAROLINK_TEST_PROXY: "",
      CLAUDE_CONFIG_DIR: path.join(root, "claude"), CODEX_HOME: path.join(root, "codex"),
      ANTIGRAVITY_DATA_DIR: path.join(root, "antigravity") }
  });
  hosts.push(host);
  let startupError;
  host.once("error", error => { startupError = error });
  for (let i = 0; i < 100; i++) {
    if (startupError) throw startupError;
    if (host.exitCode !== null) throw new Error("The test host exited during startup.");
    try {
      if ((await (await fetch(`http://127.0.0.1:${port}/api/access`)).json()).local) break;
    } catch {}
    if (i === 99) throw new Error("The test host did not become ready.");
    await delay(100);
  }
  adb("reverse", `tcp:${port}`, `tcp:${port}`);
  forwardedPorts.push(port);
  const key = await readFile(path.join(state, "pairing.key"));
  const digest = createHmac("sha256", key).update("pair:" + Math.floor(Date.now() / 300000)).digest();
  const code = String(digest.readBigUInt64BE() % 100000000n).padStart(8, "0");
  return {cwd, link: `http://127.0.0.1:${port}/#pair=${code}`};
}

try {
  const first = await startHost("Android A");
  const second = await startHost("Android B");
  execFileSync(process.platform === "win32" ? "gradlew.bat" : "./gradlew", [":app:assembleDebug", ":app:assembleDebugAndroidTest"],
    { cwd: android, stdio: "inherit" });
  adb("install", "-r", "-g", path.join(android, "app/build/outputs/apk/debug/app-debug.apk"));
  adb("install", "-r", path.join(android, "app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk"));
  // adb shell joins arguments, so paths need quoting even with execFile.
  const quote = value => "'" + value.replaceAll("'", "'\\''") + "'";
  const screenshots = process.env.NARO_ANDROID_SCREENSHOTS;
  const captureArgs = screenshots ? ["-e", "screenshots", "1"] : [];
  const output = adb("shell", "am", "instrument", "-w", "-e", "class", "chat.bato.naro.DesktopFlowTest",
    "-e", "pairing", quote(first.link), "-e", "cwd", quote(first.cwd),
    "-e", "secondPairing", quote(second.link), "-e", "secondCwd", quote(second.cwd), ...captureArgs,
    "chat.bato.naro.android.test/androidx.test.runner.AndroidJUnitRunner");
  process.stdout.write(output);
  if (!output.includes("OK (1 test)")) throw new Error("Android desktop flow failed.");
  if (screenshots) {
    await mkdir(screenshots, { recursive: true });
    for (const name of ["android-chat", "android-sidebar", "android-settings-dark", "android-reply"]) {
      adb("pull", `/sdcard/Android/data/chat.bato.naro.android/files/${name}.png`, path.join(screenshots, `${name}.png`));
    }
  }
} finally {
  for (const port of forwardedPorts) adb("reverse", "--remove", `tcp:${port}`);
  for (const host of hosts) {
    if (host.exitCode !== null || !host.pid) continue;
    const exited = new Promise(resolve => host.once("exit", resolve));
    host.kill();
    await exited;
  }
  await rm(temp, { recursive: true, force: true });
}
