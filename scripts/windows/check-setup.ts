// Checks a setup program the way a user meets it: it installs, the bar appears, the keys go to its text field and
// back to the user's window, a running copy is replaced, and nothing stays behind.
//
//   bun scripts/windows/check-setup.ts dist/skyplane-desktop-0.7.0-windows-x86_64-setup.exe [folder for pictures]
//
// It types on the real desktop, into a new file in Notepad, and removes the Skyplane that is installed for this user.

import { $ } from "bun";
import { cpSync, existsSync, mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const [setup, pictures] = process.argv.slice(2).map((path) => resolve(path));
if (!setup) throw new Error("Which setup program?");
if (pictures) mkdirSync(pictures, { recursive: true });

const installed = join(process.env.LOCALAPPDATA!, "Programs", "Skyplane");
const shortcut = join(process.env.APPDATA!, "Microsoft", "Windows", "Start Menu", "Programs", "Skyplane.lnk");
// Data of its own, so that the user's settings stay as they are.
const data = mkdtempSync(join(tmpdir(), "skyplane-desktop-check-"));
const environment = { ...process.env, LOCALAPPDATA: data };
const started: Bun.Subprocess[] = [];

function check(holds: boolean, problem: string) {
  if (!holds) throw new Error(problem);
}

const powershell = (script: string) => $`powershell -NoProfile -NonInteractive -Command ${script}`.quiet();

async function press(keys: string) {
  await powershell(`Add-Type -AssemblyName System.Windows.Forms; [System.Windows.Forms.SendKeys]::SendWait('${keys}')`);
  await Bun.sleep(1_000);
}

async function picture(name: string) {
  if (!pictures) return;
  await powershell(`
    Add-Type -AssemblyName System.Windows.Forms, System.Drawing
    $screen = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $picture = New-Object System.Drawing.Bitmap $screen.Width, $screen.Height
    [System.Drawing.Graphics]::FromImage($picture).CopyFromScreen($screen.Location, [System.Drawing.Point]::Empty, $screen.Size)
    $picture.Save('${join(pictures, `${name}.png`)}')`);
}

/**
 * Moves the mouse to the bar, which rests above the middle of the taskbar, and says whether the bar opens. The bar
 * notices only what comes from a mouse or looks like it, not a pointer that was put there.
 */
async function opensUnderPointer() {
  const { stdout } = await powershell(`
    Add-Type -AssemblyName System.Windows.Forms, System.Drawing
    Add-Type -Namespace Native -Name Mouse -MemberDefinition '[DllImport("user32.dll")] public static extern void mouse_event(uint flags, int x, int y, uint data, UIntPtr extra);'
    $screen = [System.Windows.Forms.Screen]::PrimaryScreen
    $x = $screen.Bounds.Width / 2
    $y = $screen.WorkingArea.Bottom - 42
    # Beside the mark, where the open bar has its text and its button.
    function Beside {
      $pixel = New-Object System.Drawing.Bitmap 1, 1
      [System.Drawing.Graphics]::FromImage($pixel).CopyFromScreen($x + 100, $y, 0, 0, $pixel.Size)
      $pixel.GetPixel(0, 0).ToArgb()
    }
    $before = Beside
    $moveTo = 0x8001
    [Native.Mouse]::mouse_event($moveTo, $x * 65536 / $screen.Bounds.Width, $y * 65536 / $screen.Bounds.Height, 0, [UIntPtr]::Zero)
    Start-Sleep 1
    (Beside) -ne $before`);
  return stdout.toString().trim() === "True";
}

async function install() {
  const { exitCode } = await $`${setup} /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CURRENTUSER`.nothrow();
  check(exitCode === 0, `The setup program ended with ${exitCode}.`);
}

/** Starts the bar and gives it time to appear. */
async function start() {
  const running = Bun.spawn([join(installed, "Skyplane.exe")], { env: environment, stdio: ["ignore", "ignore", "ignore"] });
  started.push(running);
  await Bun.sleep(8_000);
  check(running.exitCode === null, `Skyplane ended by itself with ${running.exitCode}.`);
  return running;
}

/** Whether any Skyplane shows its bar, also one that this script has not started. */
async function isRunning() {
  const { stdout } = await $`tasklist /fi ${"imagename eq Skyplane.exe"} /fo csv /nh`.quiet();
  return stdout.toString().includes("Skyplane.exe");
}

/** Fails if the program is still running after a while. */
async function ended(running: Bun.Subprocess, why: string) {
  await Promise.race([running.exited, Bun.sleep(10_000)]);
  check(running.exitCode !== null, `Skyplane still runs after ${why}.`);
}

try {
  await install();
  check(existsSync(shortcut), "There is no shortcut in the Start menu.");
  const command = join(installed, "skyplane-desktop.exe");
  console.log((await $`${command} --version`.env(environment).text()).trim());
  await $`${command} providers`.env(environment);

  // Another version in the place of this one would be checked instead of it.
  mkdirSync(join(data, "Skyplane"));
  await Bun.write(join(data, "Skyplane", "settings.json"), JSON.stringify({ automatic_updates: false }));
  const first = await start();
  await picture("first start");
  check(existsSync(join(data, "Skyplane", "memory.sqlite3")), "It does not keep its data where it should.");
  await install();
  await ended(first, "an update");
  console.log("It installs, starts and is replaced while it runs.");

  const file = join(data, "keys.txt");
  await Bun.write(file, "start ");
  await Bun.write(join(data, "Skyplane", "settings.json"), JSON.stringify({ is_set_up: true, automatic_updates: false }));
  const second = await start();
  const editor = Bun.spawn(["notepad.exe", file]);
  started.push(editor);
  await Bun.sleep(3_000);
  await picture("resting");
  const composerKeys = "^+j";
  await press(composerKeys);
  await press("draft");
  await picture("composer");
  await press(composerKeys);
  await press("after");
  await picture("closed");
  await press("^s");
  const written = await Bun.file(file).text();
  editor.kill();
  check(!written.includes("draft"), "The text field did not get the keys.");
  check(written.includes("after"), `The user's window did not get the keys back. It has: ${written}`);
  console.log("The keys go where they should.");

  await install();
  await ended(second, "another update");
  await Bun.write(join(data, "Skyplane", "settings.json"), JSON.stringify({ is_set_up: true, minimal: true, automatic_updates: false }));
  const third = await start();
  await picture("minimal");
  const opens = await opensUnderPointer();
  await picture("minimal under the pointer");
  check(opens, "The minimal bar does not open under the pointer.");
  console.log("The minimal bar opens under the pointer.");

  // This setup program stands in for that of a newer version, which Skyplane has downloaded.
  third.kill();
  await third.exited;
  const waiting = join(data, "Skyplane", "updates", "99.0.0");
  mkdirSync(waiting, { recursive: true });
  cpSync(setup, join(waiting, "skyplane-desktop-99.0.0-windows-x86_64-setup.exe"));
  await Bun.write(join(data, "Skyplane", "settings.json"), JSON.stringify({ is_set_up: true, automatic_updates: true }));
  const replaced = Bun.spawn([join(installed, "Skyplane.exe")], { env: environment, stdio: ["ignore", "ignore", "ignore"] });
  started.push(replaced);
  await Promise.race([replaced.exited, Bun.sleep(60_000)]);
  check(replaced.exitCode !== null, "Skyplane still runs after its own update.");
  // The setup program started it, so it is not among those that this script knows.
  const limit = Date.now() + 60_000;
  while (!(await isRunning()) && Date.now() < limit) await Bun.sleep(500);
  // It starts right before the setup program ends, and has to stay.
  await Bun.sleep(5_000);
  check(await isRunning(), "The new version does not start after an update.");
  console.log("The new version starts after an update.");

  await $`${join(installed, "unins000.exe")} /VERYSILENT /SUPPRESSMSGBOXES /NORESTART`;
  // The program that removes the others copies itself first and goes last.
  await Bun.sleep(3_000);
  check(!existsSync(installed), "Files are left after the removal.");
  check(!existsSync(shortcut), "The shortcut is left after the removal.");
  console.log("Nothing stays behind.");
} finally {
  // After a failed check they still use the folder.
  for (const program of started) program.kill();
  await $`taskkill /f /im Skyplane.exe`.quiet().nothrow();
  await Promise.all(started.map((program) => program.exited));
  try {
    rmSync(data, { recursive: true, force: true, maxRetries: 5 });
  } catch (error) {
    // Thrown, it would hide why a check failed.
    console.error(error);
  }
}
