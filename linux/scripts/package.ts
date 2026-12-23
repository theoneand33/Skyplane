// Makes the .tar.gz, .deb, .rpm and .AppImage from a release build, in linux/dist:
//
//   export TRANSCRIBE_DIR="$(bun scripts/fetch-transcribe.ts)"
//   CARGO_INCREMENTAL=0 cargo build --release && bun scripts/package.ts
//
// Needs patchelf and objdump. The packages work on systems with the C library of this one or newer.

import { $ } from "bun";
import { chmodSync, cpSync, mkdirSync, mkdtempSync, readdirSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const APP_ID = "io.github.theoneand33.Skyplane";
const TOOLS = {
  nfpm: {
    url: "https://github.com/goreleaser/nfpm/releases/download/v2.49.2/nfpm_2.49.2_Linux_x86_64.tar.gz",
    sha256: "494554fc9105c0bcea5c5e8e6cb9b4ac155ff5b22f27501c9e9e8d8803ca1c15",
  },
  appimagetool: {
    url: "https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage",
    sha256: "ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0",
  },
  runtime: {
    url: "https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64",
    sha256: "2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d",
  },
};

const libraries = process.env.TRANSCRIBE_DIR;
if (process.arch !== "x64") throw new Error("Only x86_64 packages are made: the ready-made speech library is for that.");
if (!libraries) throw new Error("Set TRANSCRIBE_DIR, as for the build.");

const linux = join(import.meta.dir, "..");
const target = process.env.CARGO_TARGET_DIR ?? join(linux, "target");
const version = Bun.TOML.parse(await Bun.file(join(linux, "Cargo.toml")).text()).workspace.package.version as string;
const dist = join(linux, "dist");
const work = mkdtempSync(join(tmpdir(), "skyplane-desktop-package-"));

async function download(tool: keyof typeof TOOLS): Promise<string> {
  const { url, sha256 } = TOOLS[tool];
  const response = await fetch(url);
  if (!response.ok) throw new Error(`${url} answered ${response.status}`);
  const bytes = await response.arrayBuffer();
  if (new Bun.CryptoHasher("sha256").update(bytes).digest("hex") !== sha256) throw new Error(`${url} has the wrong checksum.`);
  const file = join(work, `${tool}.download`);
  await Bun.write(file, bytes);
  chmodSync(file, 0o755);
  return file;
}

/** The newest version of the C library that any of the files needs. */
async function neededGlibc(files: string[]): Promise<string> {
  const symbols = await $`objdump -T ${files}`.text();
  const versions = [...symbols.matchAll(/\bGLIBC_(\d+)\.(\d+)/g)].map(([, major, minor]) => [Number(major), Number(minor)]);
  const [newest] = versions.sort((a, b) => b[0] - a[0] || b[1] - a[1]);
  if (!newest) throw new Error("The program does not say which C library it needs.");
  return newest.join(".");
}

// What every package contains, below /usr.
const stage = join(work, "stage");
const usr = join(stage, "usr");
const program = join(usr, "bin", "skyplane-desktop");
const modules = join(usr, "lib", "skyplane-desktop");
const documents = join(usr, "share", "doc", "skyplane-desktop");
for (const folder of [join(usr, "bin"), modules, documents]) mkdirSync(folder, { recursive: true });
cpSync(join(target, "release", "skyplane-desktop"), program);
// The build also knows the place of the library on the computer it ran on.
await $`patchelf --set-rpath ${"$ORIGIN/../lib/skyplane-desktop"} ${program}`;
for (const file of readdirSync(join(libraries, "lib")).filter((name) => name.endsWith(".so"))) {
  cpSync(join(libraries, "lib", file), join(modules, file));
}
cpSync(join(libraries, "lib", "licenses"), join(documents, "transcribe.cpp"), { recursive: true });
cpSync(join(linux, "..", "LICENSE"), join(documents, "copyright"));
const entry = join(usr, "share", "applications", `${APP_ID}.desktop`);
const icon = join(usr, "share", "icons", "hicolor", "scalable", "apps", `${APP_ID}.svg`);
cpSync(join(linux, "packaging", `${APP_ID}.desktop`), entry);
cpSync(join(linux, "..", "assets", "icon.svg"), icon);

rmSync(dist, { recursive: true, force: true });
mkdirSync(dist);

// .tar.gz: the same folders without /usr. It runs from anywhere.
const name = `skyplane-desktop-${version}`;
await $`tar czf ${join(dist, `${name}-linux-x86_64.tar.gz`)} --owner=0 --group=0 --transform ${`s,^usr,${name},`} -C ${stage} usr`;

// .deb and .rpm
const [nfpm, appimagetool, runtime] = await Promise.all([download("nfpm"), download("appimagetool"), download("runtime")]);
await $`tar xzf ${nfpm} -C ${work} nfpm`;
const glibc = await neededGlibc([program, ...readdirSync(modules).map((file) => join(modules, file))]);
const settings = { ...process.env, VERSION: version, STAGE: stage, GLIBC: glibc };
for (const kind of ["deb", "rpm"]) {
  await $`${join(work, "nfpm")} package --config ${join(linux, "packaging", "nfpm.yaml")} --packager ${kind} --target ${dist}`.env(settings);
}

// .AppImage
const image = join(work, "AppDir");
cpSync(stage, image, { recursive: true });
symlinkSync("usr/bin/skyplane-desktop", join(image, "AppRun"));
cpSync(entry, join(image, `${APP_ID}.desktop`));
cpSync(icon, join(image, `${APP_ID}.svg`));
const file = join(dist, `${name}-x86_64.AppImage`);
// Unpacked, it needs no FUSE.
await $`${appimagetool} --appimage-extract-and-run --no-appstream --runtime-file ${runtime} ${image} ${file}`.env({ ...process.env, ARCH: "x86_64" });

rmSync(work, { recursive: true });
await $`cd ${dist} && sha256sum * > SHA256SUMS`;
console.log(await $`ls -l ${dist}`.text());
