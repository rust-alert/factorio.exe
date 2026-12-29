/**
 * 构建 `fa-napi` 并把 `.node` 安装到 `projects/platforms/native/factorio-<short>/`。
 *
 * 用法：node scripts/build/napi.mjs [--release]
 *
 * 制品身份核对：
 *   - 产物路径取自 cargo 本次构建的 `compiler-artifact` 消息（cargo 保证其与当前源码一致，
 *     未改动的增量构建会复用已是最新的产物）；
 *   - Windows PE 头 Machine 字段必须与当前目标架构一致；
 *   - `rustc -vV` 的 host 必须与平台包声明的 Rust triple 一致；
 *   - 平台包 `package.json` 的 name/os/cpu/main 与平台表一致。
 */

import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const release = process.argv.includes("--release");
const profile = release ? "release" : "debug";

function fail(message) {
    console.error(`napi: ${message}`);
    process.exit(1);
}

/** @returns {{ triple: string, short: string, rustHost: string, os: string[], cpu: string[], peMachine: number | null }} */
function platformInfo() {
    const { platform, arch } = process;
    if (platform === "win32" && arch === "x64") {
        return { triple: "win32-x64-msvc", short: "win32-x64", rustHost: "x86_64-pc-windows-msvc", os: ["win32"], cpu: ["x64"], peMachine: 0x8664 };
    }
    if (platform === "win32" && arch === "arm64") {
        return { triple: "win32-arm64-msvc", short: "win32-arm64", rustHost: "aarch64-pc-windows-msvc", os: ["win32"], cpu: ["arm64"], peMachine: 0xaa64 };
    }
    if (platform === "darwin" && arch === "arm64") {
        return { triple: "darwin-arm64", short: "darwin-arm64", rustHost: "aarch64-apple-darwin", os: ["darwin"], cpu: ["arm64"], peMachine: null };
    }
    if (platform === "darwin" && arch === "x64") {
        return { triple: "darwin-x64", short: "darwin-x64", rustHost: "x86_64-apple-darwin", os: ["darwin"], cpu: ["x64"], peMachine: null };
    }
    if (platform === "linux" && arch === "x64") {
        return { triple: "linux-x64-gnu", short: "linux-x64", rustHost: "x86_64-unknown-linux-gnu", os: ["linux"], cpu: ["x64"], peMachine: null };
    }
    if (platform === "linux" && arch === "arm64") {
        return { triple: "linux-arm64-gnu", short: "linux-arm64", rustHost: "aarch64-unknown-linux-gnu", os: ["linux"], cpu: ["arm64"], peMachine: null };
    }
    fail(`不受支持的构建宿主：${platform}-${arch}`);
}

function rustcHost() {
    const out = spawnSync("rustc", ["-vV"], { encoding: "utf8", windowsHide: true });
    if (out.status !== 0) {
        fail(`无法运行 rustc -vV：${out.stderr || out.error}`);
    }
    const match = out.stdout.match(/^host:\s*(\S+)/m);
    if (!match) {
        fail("rustc -vV 输出缺少 host 行");
    }
    return match[1];
}

/** 读取 PE 文件 Machine 字段（COFF header offset 0x3C → PE signature → Machine）。 */
function peMachine(file) {
    const buf = readFileSync(file);
    if (buf.length < 0x40 || buf.toString("ascii", 0, 2) !== "MZ") {
        return null;
    }
    const peOffset = buf.readUInt32LE(0x3c);
    if (peOffset + 6 > buf.length || buf.toString("ascii", peOffset, peOffset + 4) !== "PE\0\0") {
        return null;
    }
    return buf.readUInt16LE(peOffset + 4);
}

const plat = platformInfo();
const host = rustcHost();
if (host !== plat.rustHost) {
    fail(`rustc host=${host} 与平台表 ${plat.rustHost} 不一致`);
}

const startedAt = Date.now();
const cargoArgs = ["build", "--manifest-path", path.join(root, "Cargo.toml"), "-p", "fa-napi", "--features", "node", "--message-format=json-render-diagnostics"];
if (release) cargoArgs.push("--release");
console.log(`cargo ${cargoArgs.join(" ")}`);
const build = spawnSync("cargo", cargoArgs, { cwd: root, encoding: "utf8", stdio: ["ignore", "pipe", "inherit"], shell: false, windowsHide: true });
if (build.error) {
    fail(String(build.error));
}
if (build.status !== 0) {
    process.exit(build.status ?? 1);
}

const cargoArtifacts = [];
for (const line of (build.stdout ?? "").split(/\r?\n/)) {
    if (!line.startsWith("{")) continue;
    let msg;
    try {
        msg = JSON.parse(line);
    } catch {
        continue;
    }
    if (msg.reason !== "compiler-artifact" || (msg.target?.name !== "fa_napi" && msg.target?.name !== "fa-napi")) continue;
    for (const file of msg.filenames ?? []) cargoArtifacts.push(file);
}
if (cargoArtifacts.length === 0) {
    fail("cargo 构建输出里没有 fa-napi 的 compiler-artifact 产物");
}

const cargoTarget = process.env.CARGO_TARGET_DIR;
const targetDir = cargoTarget ? path.resolve(root, cargoTarget, profile) : path.join(root, "target", profile);
const stem = "fa_napi";
const candidates = [];
if (process.platform === "win32") {
    candidates.push(`${stem}.dll`, `${stem}.node`);
} else if (process.platform === "darwin") {
    candidates.push(`lib${stem}.dylib`, `${stem}.dylib`, `${stem}.node`);
} else {
    candidates.push(`lib${stem}.so`, `${stem}.so`, `${stem}.node`);
}

let artifact = null;
for (const name of candidates) {
    const p = path.join(targetDir, name);
    if (cargoArtifacts.includes(p) && existsSync(p)) {
        artifact = p;
        break;
    }
}
if (!artifact) {
    fail(`cargo 报告的 fa-napi 产物 ${JSON.stringify(cargoArtifacts)} 中找不到 ${targetDir} 下的原生库`);
}
const mtime = statSync(artifact).mtimeMs;
if (mtime > startedAt + 1000) {
    fail(`产物 mtime 晚于构建结束，时钟异常（${artifact}，mtime=${new Date(mtime).toISOString()}）`);
}

if (plat.peMachine !== null) {
    const machine = peMachine(artifact);
    if (machine !== plat.peMachine) {
        fail(`PE 架构不符：期望 0x${plat.peMachine.toString(16)}，实际 ${machine === null ? "无法读取" : `0x${machine.toString(16)}`}（${artifact}）`);
    }
}

const outDir = path.join(root, "projects", "platforms", "native", `factorio-${plat.short}`);
mkdirSync(outDir, { recursive: true });
const binaryName = `fa.${plat.triple}.node`;
const pkgJsonPath = path.join(outDir, "package.json");
writeFileSync(
    pkgJsonPath,
    `${JSON.stringify(
        {
            name: `@game-gpt/factorio-${plat.short}`,
            version: "0.0.0",
            private: true,
            description: `Factorio native N-API addon (${plat.short})`,
            license: "Apache-2.0",
            os: plat.os,
            cpu: plat.cpu,
            main: binaryName,
            files: [binaryName, "build-info.json", "README.md"],
            preferUnplugged: true,
        },
        null,
        4,
    )}\n`,
);
const written = JSON.parse(readFileSync(pkgJsonPath, "utf8"));
if (written.name !== `@game-gpt/factorio-${plat.short}` || written.main !== binaryName) {
    fail("平台包 package.json 身份与平台表不一致");
}

const readme = `# \`@game-gpt/factorio-${plat.short}\`\n\n原生 N-API 平台包。\`main\` 为 \`${binaryName}\`（由 \`node scripts/build/napi.mjs\` 写入）。\n元包 \`@game-gpt/factorio\` 经 optionalDependencies 加载。\n`;
writeFileSync(path.join(outDir, "README.md"), readme);

const dest = path.join(outDir, binaryName);
copyFileSync(artifact, dest);
const binaryBytes = readFileSync(dest);
const identity = {
    package: written.name,
    version: written.version,
    triple: plat.triple,
    rustHost: host,
    profile,
    binary: binaryName,
    artifact: path.relative(root, dest).replace(/\\/g, "/"),
    bytes: statSync(dest).size,
    sha256: createHash("sha256").update(binaryBytes).digest("hex"),
};
writeFileSync(path.join(outDir, "build-info.json"), `${JSON.stringify(identity, null, 4)}\n`);
console.log(`napi: ${artifact} → ${dest}`);
console.log(`napi-identity: ${JSON.stringify(identity)}`);