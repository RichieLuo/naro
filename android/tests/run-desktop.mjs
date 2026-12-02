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
const cwd = path.join(temp, "worktree");
const state = path.join(temp, "state");
const cli = path.join(repo, "tests/mock-cli.mjs");

const listener = net.createServer();
await new Promise(resolve => listener.listen(0, "127.0.0.1", resolve));
const port = listener.address().port;
await new Promise(resolve => listener.close(resolve));

let host;
let forwarded = false;
try {
  for (const part of ["worktree", "state", "codex/sessions", "claude/projects/workspace", "antigravity", "shared workspace"]) {
    await mkdir(path.join(temp, part), { recursive: true });
  }
  await writeFile(path.join(cwd, "mock-rollout.jsonl"), "history\n");
  await writeFile(path.join(cwd, "README.md"), "# Android fixture\n");
  await copyFile(path.join(repo, "web/public/icons/180.png"), path.join(cwd, "preview file.png"));
  host = spawn(binary, ["--web-only"], {
    cwd, stdio: "ignore",
    env: { ...process.env, NAROLINK_PORT: String(port), NAROLINK_STATE_DIR: state, NAROLINK_PUBLIC_URL: "",
      NAROLINK_RELAY_URL: "", NAROLINK_RELAY_TOKEN: "", NAROLINK_DEVICE_NAME: "Android test host",
      NAROLINK_CODEX_CLI: cli, NAROLINK_CLAUDE_CLI: cli, NAROLINK_AGY_CLI: cli,
      NAROLINK_TEST_WORKSPACE: cwd, NAROLINK_TEST_PROXY: "",
      CLAUDE_CONFIG_DIR: path.join(temp, "claude"), CODEX_HOME: path.join(temp, "codex"),
      ANTIGRAVITY_DATA_DIR: path.join(temp, "antigravity") }
  });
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
  execFileSync(process.platform === "win32" ? "gradlew.bat" : "./gradlew", [":app:assembleDebug", ":app:assembleDebugAndroidTest"],
    { cwd: android, stdio: "inherit" });
  adb("install", "-r", "-g", path.join(android, "app/build/outputs/apk/debug/app-debug.apk"));
  adb("install", "-r", path.join(android, "app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk"));
  adb("reverse", `tcp:${port}`, `tcp:${port}`);
  forwarded = true;
  const key = await readFile(path.join(state, "pairing.key"));
  const digest = createHmac("sha256", key).update("pair:" + Math.floor(Date.now() / 300000)).digest();
  const code = String(digest.readBigUInt64BE() % 100000000n).padStart(8, "0");
  // adb shell joins arguments, so paths need quoting even with execFile.
  const quote = value => "'" + value.replaceAll("'", "'\\''") + "'";
  const screenshots = process.env.NARO_ANDROID_SCREENSHOTS;
  const captureArgs = screenshots ? ["-e", "screenshots", "1"] : [];
  const output = adb("shell", "am", "instrument", "-w", "-e", "class", "chat.bato.naro.DesktopFlowTest",
    "-e", "pairing", quote(`http://127.0.0.1:${port}/#pair=${code}`), "-e", "cwd", quote(cwd), ...captureArgs,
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
  if (forwarded) adb("reverse", "--remove", `tcp:${port}`);
  if (host && host.exitCode === null && host.pid) {
    const exited = new Promise(resolve => host.once("exit", resolve));
    host.kill();
    await exited;
  }
  await rm(temp, { recursive: true, force: true });
}
