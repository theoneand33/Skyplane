// Prepares the ready-made transcribe.cpp library for building without CMake, and prints the folder
// to put in TRANSCRIBE_DIR:
//
//   export TRANSCRIBE_DIR=$(bun linux/scripts/fetch-transcribe.ts)
//
// The library's own project makes the release. Its version must match the transcribe-cpp crate.
// On Windows this needs the C++ build tools, as Rust itself does.

import { $ } from "bun";
import { existsSync, mkdirSync, readdirSync, renameSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { findInVisualStudio } from "./visual-studio";

const VERSION = "0.6.0";
const NAMES: Record<string, { name: string; sha256: string }> = {
  "darwin-arm64": {
    name: "macos-arm64-metal",
    sha256: "fd0449374270bf29e38669dbb503d9ab646b0ee6f04a6fff208f2e76c41bde2a",
  },
  "linux-x64": {
    name: "linux-x86_64-cpu-vulkan",
    sha256: "6c5825c73f98f7413c66450fabb31e9c3213434f9491356aa78e09ea8964da6d",
  },
  "win32-x64": {
    name: "windows-x86_64-cpu-vulkan",
    sha256: "d30604227513b5b6545544940806379b5d4e2349efd47265d4db6611cdab453f",
  },
};

const isWindows = process.platform === "win32";
const machine = `${process.platform}-${process.arch}`;
const build = NAMES[machine];
if (!build) throw new Error(`No ready-made library is pinned for ${machine}. Install CMake and build from source.`);

const cache = join(process.env.XDG_CACHE_HOME || join(homedir(), ".cache"), "skyplane-desktop", "native");
const prefix = join(cache, `transcribe-${VERSION}`);
// Git for Windows has a tar that takes the C: of a path for another computer.
const tar = isWindows ? join(process.env.SystemRoot!, "System32", "tar.exe") : "tar";

/** Makes what a program for Windows is linked with. The release has only the library itself. */
async function writeImportLibrary(library: string, folder: string) {
  const linker = (await findInVisualStudio(String.raw`VC\Tools\MSVC\**\bin\Hostx64\x64\link.exe`)).at(-1);
  const listed = await $`${linker} /dump /nologo /exports ${library}`.text();
  // Such as: 12    B 000A1B20 transcribe_model_load
  const names = [...listed.matchAll(/^ +\d+ +[0-9A-F]+ +[0-9A-F]{8} (\S+)/gm)].map(([, name]) => name);
  if (names.length === 0) throw new Error(`${library} offers nothing.`);
  const definitions = join(folder, "transcribe.def");
  await Bun.write(definitions, `LIBRARY transcribe.dll\nEXPORTS\n${names.map((name) => `  ${name}\n`).join("")}`);
  await $`${linker} /lib /nologo /machine:x64 /def:${definitions} /out:${join(folder, "transcribe.lib")}`.quiet();
}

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
  const lib = join(unfinished, "lib");
  mkdirSync(lib, { recursive: true });
  await $`${tar} xzf ${archive} --strip-components=1 -C ${lib}`;
  // Where `cmake --install` puts the libraries of Windows.
  const modules = isWindows ? "bin" : "lib";
  if (isWindows) {
    mkdirSync(join(unfinished, modules));
    for (const file of readdirSync(lib).filter((name) => name.endsWith(".dll"))) {
      renameSync(join(lib, file), join(unfinished, modules, file));
    }
    await writeImportLibrary(join(unfinished, modules, "transcribe.dll"), lib);
  }
  // What `cmake --install` writes for a shared library, and what the crate's build script reads.
  const link = { shared: true, lib_dir: "lib", include_dir: "include", libraries: ["transcribe"], module_dir: modules };
  await Bun.write(join(lib, "transcribe-link.json"), JSON.stringify(link));
  renameSync(unfinished, prefix);
}
console.log(prefix);
