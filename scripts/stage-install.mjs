/**
 * 生成独立消费目录（干净安装），不依赖原仓 node_modules、dist、.node 或临时 junction。
 *
 * 用法：node scripts/stage-install.mjs --out <目录>
 *
 * - 输出目录必须在仓库之外；已存在时必须为空目录（不递归删除）。
 * - 复制已构建的 `@game-gpt/factorio` dist、运行时 package.json、README；
 *   复制当前平台的原生产品包（.node、package.json、build-info.json、README）。
 * - 生成 node_modules/.bin/factorio 与 Windows cmd/ps1 垫片（公开 CLI 入口）。
 * - 写出 `install-manifest.json`，记录每个文件的字节数与 SHA-256。
 */

import { createHash } from "node:crypto";
import {
    copyFileSync,
    existsSync,
    lstatSync,
    mkdirSync,
    readdirSync,
    readFileSync,
    realpathSync,
    statSync,
    writeFileSync,
} from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

function fail(message) {
    console.error(`stage-install: ${message}`);
    process.exit(1);
}

function parseArgs(argv) {
    let out;
    for (let i = 0; i < argv.length; i++) {
        const arg = argv[i];
        if (arg === "--out" || arg === "-o") {
            out = argv[++i];
            if (!out) fail(`${arg} 缺少目录`);
            continue;
        }
        if (arg.startsWith("--out=")) {
            out = arg.slice("--out=".length);
            continue;
        }
        fail(`未知参数：${arg}`);
    }
    if (!out || !out.trim()) fail("必须指定 --out <目录>");
    return { out: path.resolve(out.trim()) };
}

function platformInfo() {
    const { platform, arch } = process;
    if (platform === "win32" && arch === "x64") {
        return { triple: "win32-x64-msvc", short: "win32-x64" };
    }
    if (platform === "win32" && arch === "arm64") {
        return { triple: "win32-arm64-msvc", short: "win32-arm64" };
    }
    if (platform === "darwin" && arch === "arm64") {
        return { triple: "darwin-arm64", short: "darwin-arm64" };
    }
    if (platform === "darwin" && arch === "x64") {
        return { triple: "darwin-x64", short: "darwin-x64" };
    }
    if (platform === "linux" && arch === "x64") {
        return { triple: "linux-x64-gnu", short: "linux-x64" };
    }
    if (platform === "linux" && arch === "arm64") {
        return { triple: "linux-arm64-gnu", short: "linux-arm64" };
    }
    fail(`不受支持的宿主平台：${platform}-${arch}`);
}

function assertRegularFile(source, label) {
    let stat;
    try {
        stat = lstatSync(source);
    } catch (error) {
        fail(`缺少 ${label}：${source}（${error instanceof Error ? error.message : String(error)}）`);
    }
    if (stat.isSymbolicLink()) fail(`${label} 不能是符号链接/目录联接：${source}`);
    if (!stat.isFile()) fail(`${label} 不是普通文件：${source}`);
}

function copyTree(sourceDir, targetDir, relBase, files) {
    mkdirSync(targetDir, { recursive: true });
    for (const entry of readdirSync(sourceDir, { withFileTypes: true })) {
        const source = path.join(sourceDir, entry.name);
        const target = path.join(targetDir, entry.name);
        const rel = path.join(relBase, entry.name).replace(/\\/g, "/");
        const stat = lstatSync(source);
        if (stat.isSymbolicLink()) fail(`源目录含符号链接/目录联接，拒绝暂存：${source}`);
        if (stat.isDirectory()) {
            copyTree(source, target, rel, files);
            continue;
        }
        if (!stat.isFile()) fail(`源目录含非普通文件：${source}`);
        copyFileSync(source, target);
        files.push(recordFile(target, rel));
    }
}

function sha256File(file) {
    return createHash("sha256").update(readFileSync(file)).digest("hex");
}

function recordFile(file, rel) {
    return {
        path: rel.replace(/\\/g, "/"),
        bytes: statSync(file).size,
        sha256: sha256File(file),
    };
}

function main() {
    const { out } = parseArgs(process.argv.slice(2));
    const repoRoot = realpathSync.native(root);
    const outResolved = existsSync(out) ? realpathSync.native(out) : path.resolve(out);
    const lowerRepo = repoRoot.toLowerCase();
    const lowerOut = outResolved.toLowerCase();
    if (lowerOut === lowerRepo || lowerOut.startsWith(`${lowerRepo}${path.sep}`)) {
        fail(`--out 必须在仓库之外：${outResolved}`);
    }
    if (existsSync(out)) {
        if (!statSync(out).isDirectory()) fail(`--out 已存在且不是目录：${out}`);
        if (readdirSync(out).length > 0) fail(`--out 必须为空目录（不删除已有内容）：${out}`);
    } else {
        mkdirSync(out, { recursive: true });
    }

    const hostDir = path.join(root, "projects", "hosts", "factorio");
    const hostDist = path.join(hostDir, "dist");
    const hostEntry = path.join(hostDist, "cli.js");
    assertRegularFile(hostEntry, "产品 CLI dist/cli.js（请先编译 TypeScript）");

    const plat = platformInfo();
    const platformDir = path.join(
        root,
        "projects",
        "platforms",
        "native",
        `factorio-${plat.short}`,
    );
    const binary = `fa.${plat.triple}.node`;
    const binarySource = path.join(platformDir, binary);
    assertRegularFile(binarySource, `原生制品 ${binary}（请先构建 N-API）`);
    const packageJsonSource = path.join(platformDir, "package.json");
    assertRegularFile(packageJsonSource, "平台包 package.json");
    const buildInfoSource = path.join(platformDir, "build-info.json");
    if (existsSync(buildInfoSource)) assertRegularFile(buildInfoSource, "平台包 build-info.json");

    const hostPkg = JSON.parse(readFileSync(path.join(hostDir, "package.json"), "utf8"));
    const platformPkg = JSON.parse(readFileSync(packageJsonSource, "utf8"));
    if (platformPkg.name !== `@game-gpt/factorio-${plat.short}`) fail("平台包名称与当前宿主不匹配");
    if (platformPkg.main !== binary) fail(`平台包 main 不是 ${binary}`);

    const files = [];
    const scopeDir = path.join(out, "node_modules", "@game-gpt");
    const hostTarget = path.join(scopeDir, "factorio");
    const platformTarget = path.join(scopeDir, `factorio-${plat.short}`);

    // 元包：保留运行时清单，去掉 devDependencies/scripts，并把 workspace:* 固化为发布版本。
    const runtimePkg = {
        name: hostPkg.name,
        version: hostPkg.version,
        description: hostPkg.description,
        type: hostPkg.type,
        bin: hostPkg.bin,
        main: hostPkg.main,
        types: hostPkg.types,
        exports: hostPkg.exports,
        files: hostPkg.files,
        optionalDependencies: Object.fromEntries(
            Object.keys(hostPkg.optionalDependencies ?? {}).map((name) => [name, hostPkg.version]),
        ),
        engines: hostPkg.engines,
        license: hostPkg.license,
        keywords: hostPkg.keywords,
    };
    mkdirSync(hostTarget, { recursive: true });
    writeFileSync(path.join(hostTarget, "package.json"), `${JSON.stringify(runtimePkg, null, 4)}\n`);
    copyTree(hostDist, path.join(hostTarget, "dist"), "node_modules/@game-gpt/factorio/dist", files);
    copyFileSync(path.join(hostDir, "README.md"), path.join(hostTarget, "README.md"));
    files.push(
        recordFile(
            path.join(hostTarget, "package.json"),
            "node_modules/@game-gpt/factorio/package.json",
        ),
        recordFile(
            path.join(hostTarget, "README.md"),
            "node_modules/@game-gpt/factorio/README.md",
        ),
    );

    mkdirSync(platformTarget, { recursive: true });
    copyFileSync(packageJsonSource, path.join(platformTarget, "package.json"));
    copyFileSync(binarySource, path.join(platformTarget, binary));
    copyFileSync(
        path.join(platformDir, "README.md"),
        path.join(platformTarget, "README.md"),
    );
    files.push(
        recordFile(
            path.join(platformTarget, "package.json"),
            `node_modules/@game-gpt/factorio-${plat.short}/package.json`,
        ),
        recordFile(
            path.join(platformTarget, binary),
            `node_modules/@game-gpt/factorio-${plat.short}/${binary}`,
        ),
        recordFile(
            path.join(platformTarget, "README.md"),
            `node_modules/@game-gpt/factorio-${plat.short}/README.md`,
        ),
    );
    if (existsSync(buildInfoSource)) {
        copyFileSync(buildInfoSource, path.join(platformTarget, "build-info.json"));
        files.push(
            recordFile(
                path.join(platformTarget, "build-info.json"),
                `node_modules/@game-gpt/factorio-${plat.short}/build-info.json`,
            ),
        );
    }

    const binDir = path.join(out, "node_modules", ".bin");
    mkdirSync(binDir, { recursive: true });
    const cliRel = "../@game-gpt/factorio/dist/cli.js";
    writeFileSync(
        path.join(binDir, "factorio.cmd"),
        `@echo off\r\nnode "%~dp0${cliRel.replace(/\//g, "\\")}" %*\r\n`,
    );
    writeFileSync(
        path.join(binDir, "factorio.ps1"),
        `#!/usr/bin/env pwsh\n& node "$PSScriptRoot/${cliRel}" @args\nexit $LASTEXITCODE\n`,
    );
    writeFileSync(
        path.join(binDir, "factorio"),
        `#!/bin/sh\nexec node "$(dirname "$0")/${cliRel}" "$@"\n`,
    );
    for (const name of ["factorio.cmd", "factorio.ps1", "factorio"]) {
        files.push(recordFile(path.join(binDir, name), `node_modules/.bin/${name}`));
    }

    const manifest = {
        schema: "factorio.product.install/v1",
        package: runtimePkg.name,
        version: runtimePkg.version,
        platformPackage: platformPkg.name,
        platformTriple: plat.triple,
        binary,
        node: {
            version: process.version,
            napi: process.versions.napi ?? "unknown",
            platform: process.platform,
            arch: process.arch,
        },
        files,
    };
    writeFileSync(path.join(out, "install-manifest.json"), `${JSON.stringify(manifest, null, 2)}\n`);
    console.log(`stage-install: ${outResolved}`);
    console.log(`stage-install: ${runtimePkg.name}@${runtimePkg.version} + ${platformPkg.name} (${files.length} files)`);
}

main();
