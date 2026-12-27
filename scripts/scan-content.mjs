/**
 * 仓库内容扫描：拒绝提交正版素材与安装派生产物。
 *
 * 允许 clean-room 代码与公开 API 对照表。禁止把用户 Factorio 安装中的
 * PNG / 音频 / locale / 存档打进仓库。
 */

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

const SKIP_DIRS = new Set([
    ".git",
    "target",
    "node_modules",
    "dist",
    ".idea",
]);

const FORBIDDEN_DIRS = new Set([
    "content-cache",
    "data-cache",
    "derived-content",
]);

const FORBIDDEN_EXT = new Set([
    ".png",
    ".jpg",
    ".jpeg",
    ".gif",
    ".bmp",
    ".tga",
    ".wav",
    ".ogg",
    ".mp3",
    ".flac",
    ".dat",
    ".zip",
]);

/** 允许仓库内自有的非商业占位（若有）；默认无。 */
const ALLOW_FILES = new Set();

function walk(dir, hits) {
    let entries;
    try {
        entries = fs.readdirSync(dir, { withFileTypes: true });
    } catch {
        return;
    }
    for (const ent of entries) {
        const name = ent.name;
        if (SKIP_DIRS.has(name)) continue;
        const full = path.join(dir, name);
        if (ent.isDirectory()) {
            if (FORBIDDEN_DIRS.has(name)) {
                hits.push(`禁止目录：${path.relative(root, full)}`);
                continue;
            }
            walk(full, hits);
            continue;
        }
        if (ALLOW_FILES.has(path.relative(root, full).replace(/\\/g, "/"))) {
            continue;
        }
        const ext = path.extname(name).toLowerCase();
        if (FORBIDDEN_EXT.has(ext)) {
            hits.push(`禁止文件：${path.relative(root, full)}`);
        }
    }
}

const hits = [];
walk(root, hits);
if (hits.length) {
    console.error("scan-content：发现疑似正版/派生产物：\n" + hits.join("\n"));
    process.exit(1);
}
console.log("scan-content：通过");
