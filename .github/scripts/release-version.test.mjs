import assert from "node:assert/strict";
import {spawnSync} from "node:child_process";
import {mkdtemp, mkdir, readFile, rm, symlink, writeFile} from "node:fs/promises";
import {tmpdir} from "node:os";
import {join} from "node:path";
import test from "node:test";
import {parseTag, releaseChannel, stampLockfile, stampManifest} from "./release-version.mjs";

test("accepts canonical stable and prerelease tags", () => {
  assert.deepEqual(parseTag("v0.0.3"), {version: "0.0.3", prerelease: false});
  assert.deepEqual(parseTag("v1.2.3-rc.1"), {version: "1.2.3-rc.1", prerelease: true});
  assert.equal(parseTag("v1.2.3-beta-2.0").prerelease, true);
  for (const tag of ["1.2.3", "v01.2.3", "v1.2", "v1.2.3+build.1", "v1.2.3-01", "v1.2.3-rc.01", "v1.2.3-", "v1.2.3\n", "v1.2.3; echo bad"]) {
    assert.throws(() => parseTag(tag), /version tag/);
  }
  assert.throws(() => parseTag(`v1.2.3-${"a".repeat(120)}`), /too long/);
});

test("stamps only the package version, preserving dependency versions and CRLF", () => {
  const manifest = '[package]\nname = "narolink"\nversion = "0.0.2" # product\n\n[dependencies]\nversion = "1"\n';
  for (const newline of ["\n", "\r\n"]) {
    const input = manifest.replaceAll("\n", newline);
    const output = stampManifest(input, "1.2.3-rc.1");
    assert.equal(output, input.replace('version = "0.0.2"', 'version = "1.2.3-rc.1"'));
  }
  assert.throws(() => stampManifest('[package]\nname = "narolink"\n[dependencies]\nversion = "1"\n', "1.2.3"), /package version/);
});

test("stamps only the root Cargo.lock entry", () => {
  const lock = 'version = 4\n\n[[package]]\nname = "other"\nversion = "0.0.2"\n\n[[package]]\nname = "narolink"\nversion = "0.0.2"\ndependencies = []\n';
  for (const newline of ["\n", "\r\n"]) {
    const input = lock.replaceAll("\n", newline);
    assert.equal(stampLockfile(input, "1.2.3"), input.replace(`name = "narolink"${newline}version = "0.0.2"`, `name = "narolink"${newline}version = "1.2.3"`));
  }
  assert.throws(() => stampLockfile('version = 4\n', "1.2.3"), /exactly one/);
  assert.throws(() => stampLockfile(lock + lock, "1.2.3"), /exactly one/);
});

test("the repository manifests are supported without altering dependencies", async () => {
  for (const [path, stamp] of [["../../desktop/Cargo.toml", stampManifest], ["../../desktop/Cargo.lock", stampLockfile]]) {
    const source = await readFile(new URL(path, import.meta.url), "utf8");
    const result = stamp(source, "9.8.7-rc.1");
    assert.equal(result.split('version = "9.8.7-rc.1"').length, 2);
    const original = source.match(path.endsWith("toml") ? /^version = "([^"]+)"/m : /name = "narolink"\r?\nversion = "([^"]+)"/)[1];
    assert.equal(stamp(result, original), source);
  }
});

test("only newer stable versions advance latest, including version backfills", () => {
  const releases = [
    {tag_name: "v1.9.0", draft: false, prerelease: false},
    {tag_name: "v2.0.0-rc.1", draft: false, prerelease: true},
    {tag_name: "v9.0.0", draft: true, prerelease: false},
    {tag_name: "legacy-tag", draft: false, prerelease: false},
  ];
  assert.deepEqual(releaseChannel("v1.10.0", releases), {latest: true, draft_exists: false});
  assert.equal(releaseChannel("v1.8.1", releases).latest, false);
  assert.equal(releaseChannel("v2.0.0-rc.2", releases).latest, false);
  assert.equal(releaseChannel("v0.0.0", []).latest, true);
});

test("published releases are immutable but drafts can be retried", () => {
  assert.throws(() => releaseChannel("v1.2.3", [{tag_name: "v1.2.3", draft: false}]), /already published/);
  assert.deepEqual(releaseChannel("v1.2.3", [{tag_name: "v1.2.3", draft: true}]), {latest: true, draft_exists: true});
});

test("the CLI stamps versions and emits outputs even through a symlinked checkout", async () => {
  const temporary = await mkdtemp(join(tmpdir(), "naro-release-test-"));
  try {
    const checkout = join(temporary, "checkout");
    const scripts = join(checkout, ".github/scripts");
    await mkdir(scripts, {recursive: true});
    await mkdir(join(checkout, "desktop"));
    await writeFile(join(scripts, "release-version.mjs"), await readFile(new URL("./release-version.mjs", import.meta.url)));
    for (const name of ["Cargo.toml", "Cargo.lock"]) {
      await writeFile(join(checkout, "desktop", name), await readFile(new URL(`../../desktop/${name}`, import.meta.url)));
    }
    const linked = join(temporary, "linked-checkout");
    await symlink(checkout, linked, process.platform === "win32" ? "junction" : "dir");
    const script = join(linked, ".github/scripts/release-version.mjs");
    const outputs = join(temporary, "outputs");
    const env = {...process.env, GITHUB_REPOSITORY: "RichieLuo/narolink", GITHUB_OUTPUT: outputs};
    const run = (...args) => {
      const result = spawnSync(process.execPath, [script, ...args], {env, encoding: "utf8"});
      assert.equal(result.status, 0, result.stderr);
      return result.stdout;
    };
    assert.match(run("prepare", "v0.0.3-rc.1"), /version=0\.0\.3-rc\.1/);
    assert.match(await readFile(outputs, "utf8"), /image=ghcr\.io\/richieluo\/narolink-relay/);
    assert.match(await readFile(join(checkout, "desktop/Cargo.toml"), "utf8"), /version = "0\.0\.3-rc\.1"/);
    assert.match(await readFile(join(checkout, "desktop/Cargo.lock"), "utf8"), /name = "narolink"\r?\nversion = "0\.0\.3-rc\.1"/);
    const releases = join(temporary, "releases.json");
    await writeFile(releases, JSON.stringify([[{tag_name: "v0.0.2", draft: false, prerelease: false}]]));
    assert.match(run("channel", "v0.0.3", releases), /latest=true/);
    assert.match(run("channel", "v0.0.3-rc.1", releases), /latest=false/);
  } finally {
    await rm(temporary, {recursive: true, force: true});
  }
});
