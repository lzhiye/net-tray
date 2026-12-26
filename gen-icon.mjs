// 生成 exe 图标 icon.ico（多尺寸，与托盘图标 icon.rs 相同几何结构，固定三色）
// 同时输出 icon-preview.png（256px 预览，最小 PNG 编码器，零依赖）
// 几何：左半=绿，中间透明竖缝（32px 时列 15/16，其余尺寸按比例），右半上=黄、下=红；
// 右半上下之间再加透明横缝（仅右半，与竖缝同宽同起点），与托盘图标 icon.rs 一致
import fs from "node:fs";
import zlib from "node:zlib";

const GREEN = [52, 199, 89];
const YELLOW = [255, 179, 0];
const RED = [255, 69, 58];
const SIZES = [16, 32, 48, 256];

function draw(s) {
  // 返回 RGBA（顶行在前）与 AND 掩码位（1=透明）
  const gapW = Math.max(1, Math.round((2 * s) / 32));
  const gapStart = Math.floor((s - gapW) / 2);
  const half = Math.floor(s / 2);
  const px = Buffer.alloc(s * s * 4);
  const transparent = new Uint8Array(s * s);
  for (let y = 0; y < s; y++) {
    for (let x = 0; x < s; x++) {
      const i = (y * s + x) * 4;
      if (x >= gapStart && x < gapStart + gapW) {
        transparent[y * s + x] = 1;
        continue;
      }
      // 水平透明缝：仅右半（x >= gapStart+gapW），分隔右半上下两半，与竖缝同宽同起点
      if (y >= gapStart && y < gapStart + gapW && x >= gapStart + gapW) {
        transparent[y * s + x] = 1;
        continue;
      }
      const c = x < gapStart ? GREEN : y < half ? YELLOW : RED;
      px[i] = c[0];
      px[i + 1] = c[1];
      px[i + 2] = c[2];
      px[i + 3] = 255;
    }
  }
  return { px, transparent };
}

// ---- PNG 预览（256px）----
const crcTable = (() => {
  const t = new Int32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    t[n] = c;
  }
  return t;
})();
function crc32(buf) {
  let c = -1;
  for (const b of buf) c = crcTable[(c ^ b) & 0xff] ^ (c >>> 8);
  return (c ^ -1) >>> 0;
}
function chunk(type, data) {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length);
  const body = Buffer.concat([Buffer.from(type, "ascii"), data]);
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(body));
  return Buffer.concat([len, body, crc]);
}
function writePng(path, s) {
  const { px } = draw(s);
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(s, 0);
  ihdr.writeUInt32BE(s, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 6; // color type RGBA
  const raw = Buffer.alloc(s * (s * 4 + 1));
  for (let y = 0; y < s; y++) {
    raw[y * (s * 4 + 1)] = 0; // filter none
    px.copy(raw, y * (s * 4 + 1) + 1, y * s * 4, (y + 1) * s * 4);
  }
  const png = Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk("IHDR", ihdr),
    chunk("IDAT", zlib.deflateSync(raw, { level: 9 })),
    chunk("IEND", Buffer.alloc(0)),
  ]);
  fs.writeFileSync(path, png);
  console.log("PNG preview:", path, png.length, "bytes");
}

// ---- ICO 组装（经典 2H 底向上 DIB + AND 掩码）----
function icoImage(s) {
  const { px, transparent } = draw(s);
  const rowBytes = Math.ceil(s / 32) * 4; // DIB AND 行：bit 数补齐到 32 位行
  // XOR：底向上，BGRA
  const xor = Buffer.alloc(s * s * 4);
  for (let y = 0; y < s; y++) {
    const src = (s - 1 - y) * s * 4; // 底向上：输出行 y 对应源顶行 s-1-y
    const dst = y * s * 4;
    for (let x = 0; x < s; x++) {
      xor[dst + x * 4 + 0] = px[src + x * 4 + 2]; // B
      xor[dst + x * 4 + 1] = px[src + x * 4 + 1]; // G
      xor[dst + x * 4 + 2] = px[src + x * 4 + 0]; // R
      xor[dst + x * 4 + 3] = px[src + x * 4 + 3]; // A
    }
  }
  // AND：底向上，1=透明
  const and = Buffer.alloc(rowBytes * s, 0xff);
  for (let y = 0; y < s; y++) {
    const srcRow = s - 1 - y;
    const dstRow = y * rowBytes;
    for (let x = 0; x < s; x++) {
      if (transparent[srcRow * s + x]) {
        and[dstRow + (x >> 3)] |= 0x80 >> (x & 7);
      }
    }
  }
  const hdr = Buffer.alloc(40);
  hdr.writeUInt32LE(40, 0);
  hdr.writeInt32LE(s, 4);
  hdr.writeInt32LE(s * 2, 8); // 经典 2H
  hdr.writeUInt16LE(1, 12);
  hdr.writeUInt16LE(32, 14);
  const img = Buffer.concat([hdr, xor, and]);
  return img;
}

const images = SIZES.map((s) => ({ s, img: icoImage(s) }));
let offset = 6 + 16 * images.length;
const header = Buffer.alloc(6);
header.writeUInt16LE(0, 0);
header.writeUInt16LE(1, 2);
header.writeUInt16LE(images.length, 4);
const entries = [];
for (const { s, img } of images) {
  const e = Buffer.alloc(16);
  e[0] = s >= 256 ? 0 : s;
  e[1] = s >= 256 ? 0 : s;
  e[2] = 0;
  e[3] = 0;
  e.writeUInt16LE(1, 4); // planes
  e.writeUInt16LE(32, 6); // bitCount
  e.writeUInt32LE(img.length, 8);
  e.writeUInt32LE(offset, 12);
  entries.push(e);
  offset += img.length;
}
fs.writeFileSync("icon.ico", Buffer.concat([header, ...entries, ...images.map((i) => i.img)]));
console.log("ICO written: icon.ico", fs.statSync("icon.ico").size, "bytes, sizes:", SIZES.join(","));
writePng("icon-preview.png", 256);
