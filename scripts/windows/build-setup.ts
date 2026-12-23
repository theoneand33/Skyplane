// Builds Skyplane for Windows and puts it into a setup program, in dist:
//
//   bun scripts/windows/build-setup.ts
//
// Needs Rust with the C++ build tools of Visual Studio, and Inno Setup 6.

import { $ } from "bun";
import { cpSync, existsSync, mkdirSync, readdirSync, rmSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { findInVisualStudio } from "../../linux/scripts/visual-studio";

const root = resolve(import.meta.dir, "..", "..");
const linux = join(root, "linux");
const dist = join(root, "dist");
const version = Bun.TOML.parse(await Bun.file(join(linux, "Cargo.toml")).text()).workspace.package.version as string;
const libraries = process.env.TRANSCRIBE_DIR ?? (await $`bun ${join(linux, "scripts", "fetch-transcribe.ts")}`.text()).trim();

const compilers = [process.env["ProgramFiles(x86)"], process.env.ProgramFiles, join(process.env.LOCALAPPDATA!, "Programs")];
const compiler = compilers.map((folder) => join(folder!, "Inno Setup 6", "ISCC.exe")).find(existsSync);
if (!compiler) throw new Error("Install Inno Setup 6 from https://jrsoftware.org/isinfo.php");

await $`cargo build --release --locked -p cg-app`.cwd(linux).env({ ...process.env, TRANSCRIBE_DIR: libraries, CARGO_INCREMENTAL: "0" });
const program = join(process.env.CARGO_TARGET_DIR ?? join(linux, "target"), "release", "skyplane-desktop.exe");

/**
 * Windows opens a terminal for a program that says it needs one, and the bar needs none. The commands do, so there are
 * two programs that differ only in that.
 */
async function withoutTerminal(program: string): Promise<Uint8Array> {
  const WITH_TERMINAL = 3;
  const WITHOUT = 2;
  const bytes = new Uint8Array(await Bun.file(program).arrayBuffer());
  const view = new DataView(bytes.buffer);
  const header = view.getUint32(0x3c, true);
  const subsystem = header + 0x5c;
  if (view.getUint32(header, true) !== 0x4550 || view.getUint16(subsystem, true) !== WITH_TERMINAL) {
    throw new Error(`${program} is not the program that was expected.`);
  }
  view.setUint16(subsystem, WITHOUT, true);
  return bytes;
}

// What is installed.
const stage = join(dist, "windows");
rmSync(stage, { recursive: true, force: true });
mkdirSync(stage, { recursive: true });
cpSync(program, join(stage, "skyplane-desktop.exe"));
await Bun.write(join(stage, "Skyplane.exe"), await withoutTerminal(program));
for (const file of readdirSync(join(libraries, "bin")).filter((name) => name.endsWith(".dll"))) {
  cpSync(join(libraries, "bin", file), join(stage, file));
}
// Microsoft lets programs bring these along, since a new Windows does not have them.
const runtime = dirname((await findInVisualStudio(String.raw`VC\Redist\MSVC\**\x64\Microsoft.VC14*.CRT\vcruntime140.dll`)).at(-1)!);
for (const file of ["msvcp140.dll", "vcruntime140.dll", "vcruntime140_1.dll"]) cpSync(join(runtime, file), join(stage, file));
cpSync(join(root, "LICENSE"), join(stage, "LICENSE.txt"));
cpSync(join(libraries, "lib", "licenses"), join(stage, "licenses", "transcribe.cpp"), { recursive: true });

const name = `skyplane-desktop-${version}-windows-x86_64-setup`;
const settings = {
  Version: version,
  // Only digits fit here.
  NumericVersion: version.split("-")[0],
  Stage: stage,
  Icon: join(root, "assets", "icon.ico"),
  Output: dist,
  Name: name,
};
const defined = Object.entries(settings).map(([key, value]) => `/D${key}=${value}`);
await $`${compiler} /Qp ${defined} ${join(import.meta.dir, "setup.iss")}`;
const setup = join(dist, `${name}.exe`);
const digest = new Bun.CryptoHasher("sha256").update(await Bun.file(setup).arrayBuffer()).digest("hex");
await Bun.write(`${setup}.sha256`, `${digest}  ${name}.exe\n`);
console.log(setup);
