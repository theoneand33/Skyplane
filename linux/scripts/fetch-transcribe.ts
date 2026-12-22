// Prepares the ready-made transcribe.cpp library for building without CMake, and prints the folder
// to put in TRANSCRIBE_DIR:
//
//   export TRANSCRIBE_DIR=$(bun linux/scripts/fetch-transcribe.ts)
//
// The library's own project makes the release. Its version must match the transcribe-cpp crate.

import { $ } from "bun";
import { existsSync, mkdirSync, renameSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";

const VERSION = "0.6.0";
const NAMES: Record<string, { name: string; sha256: string }> = {
  x64: {
    name: "linux-x86_64-cpu-vulkan",
    sha256: "6c5825c73f98f7413c66450fabb31e9c3213434f9491356aa78e09ea8964da6d",
  },
};

const build = NAMES[process.arch];
if (!build) throw new Error(`No ready-made library is pinned for ${process.arch}. Install CMake and build from source.`);

const cache = join(process.env.XDG_CACHE_HOME || join(homedir(), ".cache"), "cloudglide", "native");
const prefix = join(cache, `transcribe-${VERSION}`);

if (!existsSync(prefix)) {
  mkdirSync(cache, { recursive: true });
  const file = `transcribe-native-${VERSION}-${build.name}.tar.gz`;
  const archive = join(cache, file);
  if (!existsSync(archive)) {
    const url = `https://github.com/handy-computer/transcribe.cpp/releases/download/v${VERSION}/${file}`;
    const response = await fetch(url);
    if (!response.ok) throw new Error(`${url} answered ${response.status}`);
    await Bun.write(archive, response);
  }
  const digest = new Bun.CryptoHasher("sha256").update(await Bun.file(archive).arrayBuffer()).digest("hex");
  if (digest !== build.sha256) throw new Error(`${archive} has the wrong checksum. Delete it and try again.`);

  // The folder appears under its final name only when it is complete.
  const unfinished = `${prefix}.${process.pid}`;
  mkdirSync(join(unfinished, "lib"), { recursive: true });
  await $`tar xzf ${archive} --strip-components=1 -C ${join(unfinished, "lib")}`;
  // What `cmake --install` writes for a shared library, and what the crate's build script reads.
  const link = { shared: true, lib_dir: "lib", include_dir: "include", libraries: ["transcribe"], module_dir: "lib" };
  await Bun.write(join(unfinished, "lib", "transcribe-link.json"), JSON.stringify(link));
  renameSync(unfinished, prefix);
}
console.log(prefix);
