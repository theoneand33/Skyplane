import { $ } from "bun";
import { join } from "node:path";

/** The files of the C++ build tools that fit `pattern`, those of the newest version last. */
export async function findInVisualStudio(pattern: string): Promise<string[]> {
  const finder = join(process.env["ProgramFiles(x86)"]!, "Microsoft Visual Studio", "Installer", "vswhere.exe");
  const found = (await $`${finder} -latest -products ${"*"} -find ${pattern}`.text()).split(/\r?\n/).filter(Boolean);
  if (found.length === 0) throw new Error(`Install the C++ build tools of Visual Studio. They have ${pattern}.`);
  return found;
}
