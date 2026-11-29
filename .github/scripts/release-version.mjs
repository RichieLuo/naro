import {appendFile, readFile, realpath, writeFile} from "node:fs/promises";
import {resolve} from "node:path";
import {fileURLToPath} from "node:url";

const root = fileURLToPath(new URL("../../", import.meta.url));
const stable = "(0|[1-9]\\d*)\\.(0|[1-9]\\d*)\\.(0|[1-9]\\d*)";
const tagPattern = new RegExp(`^v${stable}(?:-([0-9A-Za-z-]+(?:\\.[0-9A-Za-z-]+)*))?$`);

export function parseTag(tag) {
  const match = tagPattern.exec(tag);
  if (!match || match[4]?.split(".").some(part => /^\d+$/.test(part) && /^0\d/.test(part))) {
    throw new Error("Use a version tag such as v1.2.3 or v1.2.3-rc.1 (no build metadata).");
  }
  if (tag.length > 120) throw new Error("The version tag is too long for a Docker image tag.");
  return {version: tag.slice(1), prerelease: Boolean(match[4])};
}

export function stampManifest(source, version) {
  const section = /^\[package\]\r?\n[\s\S]*?(?=^\[|(?![\s\S]))/m;
  let replaced = false;
  const result = source.replace(section, block => block.replace(
    /^(version[ \t]*=[ \t]*")[^"]+("[^\r\n]*)$/m,
    (_, prefix, suffix) => {
      replaced = true;
      return `${prefix}${version}${suffix}`;
    },
  ));
  if (!replaced) throw new Error("Cannot find the desktop package version in Cargo.toml.");
  return result;
}

export function stampLockfile(source, version) {
  const entry = /(\[\[package\]\]\r?\nname = "narolink"\r?\nversion = ")[^"]+(")/g;
  let count = 0;
  const result = source.replace(entry, (_, prefix, suffix) => {
    count++;
    return `${prefix}${version}${suffix}`;
  });
  if (count !== 1) throw new Error("Expected exactly one narolink package in Cargo.lock.");
  return result;
}

export function releaseChannel(tag, releases) {
  const {version, prerelease} = parseTag(tag);
  const existing = releases.find(release => release.tag_name === tag);
  if (existing && !existing.draft) {
    throw new Error(`${tag} is already published. Publish a new tag instead of replacing release assets.`);
  }
  const newerStable = releases.some(release => {
    if (release.draft || release.prerelease) return false;
    let other;
    try {
      other = parseTag(release.tag_name);
    } catch {
      return false;
    }
    return !other.prerelease && compareStable(other.version, version.split("-")[0]) >= 0;
  });
  return {latest: !prerelease && !newerStable, draft_exists: Boolean(existing)};
}

function compareStable(a, b) {
  const left = a.split(".").map(BigInt);
  const right = b.split(".").map(BigInt);
  for (let index = 0; index < 3; index++) {
    if (left[index] !== right[index]) return left[index] > right[index] ? 1 : -1;
  }
  return 0;
}

async function output(values) {
  const lines = Object.entries(values).map(([key, value]) => `${key}=${value}`).join("\n");
  if (process.env.GITHUB_OUTPUT) await appendFile(process.env.GITHUB_OUTPUT, `${lines}\n`);
  console.log(lines);
}

async function main() {
  const [command, tag, releasesFile] = process.argv.slice(2);
  const parsed = parseTag(tag);
  if (command === "prepare") {
    const manifest = resolve(root, "desktop/Cargo.toml");
    const lockfile = resolve(root, "desktop/Cargo.lock");
    const updatedManifest = stampManifest(await readFile(manifest, "utf8"), parsed.version);
    const updatedLockfile = stampLockfile(await readFile(lockfile, "utf8"), parsed.version);
    // Change only the runner's checkout; release tags remain the source of truth.
    await writeFile(manifest, updatedManifest);
    await writeFile(lockfile, updatedLockfile);
    const repository = process.env.GITHUB_REPOSITORY;
    if (!repository || !/^[\w.-]+\/[\w.-]+$/.test(repository)) {
      throw new Error("GITHUB_REPOSITORY must contain owner/repository.");
    }
    await output({...parsed, image: `ghcr.io/${repository.toLowerCase()}-relay`});
  } else if (command === "channel" && releasesFile) {
    // gh api --paginate --slurp returns one array per API page.
    const pages = JSON.parse(await readFile(releasesFile, "utf8"));
    await output(releaseChannel(tag, pages.flat()));
  } else {
    throw new Error("Usage: release-version.mjs prepare <tag> | channel <tag> <releases.json>");
  }
}

if (process.argv[1] && await realpath(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch(error => {
    console.error(error.message);
    process.exitCode = 1;
  });
}
