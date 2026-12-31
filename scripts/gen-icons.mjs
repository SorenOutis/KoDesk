import fs from 'node:fs';
import path from 'node:path';
import zlib from 'node:zlib';

const outDir = 'D:\\KoDesk\\src-tauri\\icons';
fs.mkdirSync(outDir, { recursive: true });

function crc32(buf) {
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i++) {
    c ^= buf[i];
    for (let k = 0; k < 8; k++) {
      c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    }
  }
  return (c ^ 0xffffffff) >>> 0;
}

function pngChunk(type, data) {
  const t = Buffer.from(type, 'ascii');
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length, 0);
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(Buffer.concat([t, data])), 0);
  return Buffer.concat([len, t, data, crc]);
}

function renderIconPng(size) {
  const raw = Buffer.alloc(size * (1 + size * 4));
  const r = size * 0.22;
  const cx = size / 2;
  const cy = size / 2;

  for (let y = 0; y < size; y++) {
    const rowStart = y * (1 + size * 4);
    raw[rowStart] = 0; // filter None
    for (let x = 0; x < size; x++) {
      const px = x + 0.5;
      const py = y + 0.5;

      // Rounded square SDF
      const qx = Math.abs(px - cx) - (size * 0.44 - r);
      const qy = Math.abs(py - cy) - (size * 0.44 - r);
      const dist = Math.hypot(Math.max(qx, 0), Math.max(qy, 0)) + Math.min(Math.max(qx, qy), 0) - r;

      let cr = 0, cg = 0, cb = 0, ca = 0;
      if (dist <= 0.5) {
        // Minimalist obsidian background (#18181b) with subtle border
        cr = 24; cg = 24; cb = 27; ca = dist <= -0.5 ? 255 : Math.round((0.5 - dist) * 255);

        // Inner crisp PiP motif: outer frame (top-left) + floating mini-player (bottom-right)
        const inOuter = px >= size * 0.23 && px <= size * 0.72 && py >= size * 0.23 && py <= size * 0.68;
        const inOuterHole = px >= size * 0.29 && px <= size * 0.66 && py >= size * 0.29 && py <= size * 0.62;
        if (inOuter && !inOuterHole) {
          cr = 228; cg = 228; cb = 231; // zinc-200
        }

        // Solid floating PiP tile (accent slate-blue #3b82f6)
        const inPip = px >= size * 0.47 && px <= size * 0.79 && py >= size * 0.49 && py <= size * 0.77;
        const inPipBorder = px >= size * 0.44 && px <= size * 0.82 && py >= size * 0.46 && py <= size * 0.80;
        if (inPipBorder && !inPip) {
          cr = 24; cg = 24; cb = 27;
        }
        if (inPip) {
          cr = 59; cg = 130; cb = 246;
        }
      }

      const idx = rowStart + 1 + x * 4;
      raw[idx] = cr;
      raw[idx + 1] = cg;
      raw[idx + 2] = cb;
      raw[idx + 3] = ca;
    }
  }

  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(size, 0);
  ihdr.writeUInt32BE(size, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 6; // RGBA
  ihdr[10] = 0; ihdr[11] = 0; ihdr[12] = 0;

  const sig = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
  const idat = zlib.deflateSync(raw);
  return Buffer.concat([
    sig,
    pngChunk('IHDR', ihdr),
    pngChunk('IDAT', idat),
    pngChunk('IEND', Buffer.alloc(0)),
  ]);
}

function makeIcoFromPng(pngBuf, size) {
  const header = Buffer.alloc(6);
  header.writeUInt16LE(0, 0); // reserved
  header.writeUInt16LE(1, 2); // ICO
  header.writeUInt16LE(1, 4); // 1 image

  const entry = Buffer.alloc(16);
  entry[0] = size === 256 ? 0 : size;
  entry[1] = size === 256 ? 0 : size;
  entry[2] = 0;
  entry[3] = 0;
  entry.writeUInt16LE(1, 4); // color planes
  entry.writeUInt16LE(32, 6); // bpp
  entry.writeUInt32LE(pngBuf.length, 8);
  entry.writeUInt32LE(22, 12); // offset

  return Buffer.concat([header, entry, pngBuf]);
}

const png32 = renderIconPng(32);
const png128 = renderIconPng(128);
const png256 = renderIconPng(256);

fs.writeFileSync(path.join(outDir, '32x32.png'), png32);
fs.writeFileSync(path.join(outDir, '128x128.png'), png128);
fs.writeFileSync(path.join(outDir, 'icon.ico'), makeIcoFromPng(png256, 256));
console.log('Generated KoDesk icons in', outDir);
