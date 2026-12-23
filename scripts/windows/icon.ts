// Makes assets/icon.ico from assets/icon.svg. Run it after the drawing has changed:
//
//   bun scripts/windows/icon.ts

import { Resvg } from "@resvg/resvg-js@2.6.2";
import { join } from "node:path";

const SIZES = [16, 20, 24, 32, 40, 48, 64, 128, 256];

const assets = join(import.meta.dir, "..", "..", "assets");
// The drawing has a margin that a small icon has no room for.
const drawing = (await Bun.file(join(assets, "icon.svg")).text()).replace('viewBox="0 0 1024 1024"', 'viewBox="72 72 880 880"');
const pictures = SIZES.map((width) => new Resvg(drawing, { fitTo: { mode: "width", value: width } }).render().asPng());

const header = Buffer.alloc(6 + 16 * SIZES.length);
header.writeUInt16LE(1, 2);
header.writeUInt16LE(SIZES.length, 4);
let place = header.length;
SIZES.forEach((size, index) => {
  const entry = 6 + 16 * index;
  // 0 stands for 256.
  header.writeUInt8(size % 256, entry);
  header.writeUInt8(size % 256, entry + 1);
  header.writeUInt16LE(1, entry + 4);
  header.writeUInt16LE(32, entry + 6);
  header.writeUInt32LE(pictures[index].length, entry + 8);
  header.writeUInt32LE(place, entry + 12);
  place += pictures[index].length;
});
await Bun.write(join(assets, "icon.ico"), Buffer.concat([header, ...pictures]));
