/**
 * `@game-gpt/factorio-unknown-wasm32`：Wasm 平台包 TypeScript 加载器。
 *
 * 桌面游玩仍须经 `@game-gpt/factorio` 的 `factorio emulate --path`。
 * 本加载器只负责真实 Wasm 的实例化与公开导出：
 *
 * - 缺少 `fa_bg.wasm`、实例化失败或缺少导出时明确抛错（带错误码）；
 * - 不存在“失败后静默改用 JS”的路径；
 * - 需要纯 JS 参考实现时必须显式传 `{ mode: "js" }`。
 */

import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";

export const rustTarget = "wasm32-unknown-unknown" as const;
export const platformPackage = "@game-gpt/factorio-unknown-wasm32" as const;
export const WASM_FILE = "fa_bg.wasm";

/** `wasm`：真实 Wasm 模块（默认）；`js`：显式选择的 JS 参考实现。 */
export type WasmLoadMode = "wasm" | "js";

export type WasmErrorCode =
    | "WASM_FILE_MISSING"
    | "WASM_INSTANTIATE_FAILED"
    | "WASM_EXPORT_MISSING";

/** Wasm 加载失败；`message` 以稳定错误码开头。 */
export class FactorioWasmError extends Error {
    readonly code: WasmErrorCode;

    constructor(code: WasmErrorCode, detail: string) {
        super(`${code}：${detail}`);
        this.name = "FactorioWasmError";
        this.code = code;
    }
}

export interface WasmInfo {
    name: string;
    version: string;
    npm_package: string;
    versionCode: number;
    /** `wasm` 或 `js`（显式参考实现）。 */
    kind: WasmLoadMode;
}

export interface FactorioWasmBindings {
    info(): WasmInfo;
    vec2Length(x: number, y: number): number;
}

type WasmExports = {
    fa_vec2_length: (x: number, y: number) => number;
    fa_version_code: () => number;
};

export interface WasmLoadOptions {
    /** 默认 `wasm`；`js` 只在显式指定时启用。 */
    mode?: WasmLoadMode;
    /** 可选：覆盖 `fa_bg.wasm` 路径（绝对路径）。 */
    wasmPath?: string;
}

function decodeVersion(code: number): string {
    const major = Math.floor(code / 1_000_000);
    const minor = Math.floor((code % 1_000_000) / 1_000);
    const patch = code % 1_000;
    return `${major}.${minor}.${patch}`;
}

/** 默认 wasm 文件位置：包根目录下的 `fa_bg.wasm`。 */
export function defaultWasmPath(): string {
    return fileURLToPath(new URL(`../${WASM_FILE}`, import.meta.url));
}

function jsReference(): FactorioWasmBindings {
    return {
        info: () => ({
            name: "Factorio",
            version: "0.0.0",
            npm_package: platformPackage,
            versionCode: 0,
            kind: "js",
        }),
        vec2Length: (x, y) => Math.hypot(x, y),
    };
}

/**
 * 加载 Factorio Wasm 绑定。
 *
 * 默认走真实 Wasm；文件缺失、损坏或导出不全都会抛 {@link FactorioWasmError}，
 * 不会回退到 JS。只有显式 `{ mode: "js" }` 才返回 JS 参考实现。
 */
export async function loadFactorioWasm(
    options: WasmLoadOptions = {},
): Promise<FactorioWasmBindings> {
    const mode = options.mode ?? "wasm";
    if (mode === "js") {
        return jsReference();
    }
    if (mode !== "wasm") {
        throw new TypeError(`未知的 Wasm 加载模式：${String(mode)}（只接受 "wasm" 或 "js"）`);
    }

    const path = options.wasmPath ?? defaultWasmPath();
    let bytes: Uint8Array<ArrayBuffer>;
    try {
        bytes = new Uint8Array(await readFile(path));
    } catch (error) {
        throw new FactorioWasmError(
            "WASM_FILE_MISSING",
            `无法读取 ${path}：${error instanceof Error ? error.message : String(error)}`,
        );
    }

    let exports: Partial<WasmExports>;
    try {
        const module = await WebAssembly.compile(bytes);
        const instance = await WebAssembly.instantiate(module, {});
        exports = instance.exports as unknown as Partial<WasmExports>;
    } catch (error) {
        throw new FactorioWasmError(
            "WASM_INSTANTIATE_FAILED",
            `实例化 ${path} 失败：${error instanceof Error ? error.message : String(error)}`,
        );
    }

    if (
        typeof exports.fa_vec2_length !== "function" ||
        typeof exports.fa_version_code !== "function"
    ) {
        const missing = ["fa_version_code", "fa_vec2_length"].filter(
            (name) => typeof (exports as Record<string, unknown>)[name] !== "function",
        );
        throw new FactorioWasmError(
            "WASM_EXPORT_MISSING",
            `Wasm 缺少导出：${missing.join(", ")}（${path}）`,
        );
    }

    const code = exports.fa_version_code();
    const vec2Length = exports.fa_vec2_length;
    return {
        info: () => ({
            name: "Factorio",
            version: decodeVersion(code),
            npm_package: platformPackage,
            versionCode: code,
            kind: "wasm",
        }),
        vec2Length: (x, y) => vec2Length(x, y),
    };
}