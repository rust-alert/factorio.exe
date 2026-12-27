import { createRequire } from "node:module";

import {
    detectNativePlatformPackage,
    listPlatformPackages,
    resolveNativePath,
    WASM_PLATFORM_PACKAGE,
    type FactorioPlatformPackage,
} from "./platform";

export {
    detectNativePlatformPackage,
    listPlatformPackages,
    nativePackageName,
    platformShort,
    platformTriple,
    resolveNativePath,
    WASM_PLATFORM_PACKAGE,
    type PlatformInfo,
    type FactorioNativeShort,
    type FactorioPlatformPackage,
} from "./platform";

const nodeRequire = createRequire(__filename);

/** 与 `fa-napi`（`JsFactorioHost`）对齐。 */
export interface FactorioHostBindings {
    info(): { name: string; version: string; npmPackage: string };
    vec2Length(x: number, y: number): number;
    prototypeCount(): number;
    validatePath(path: string): void;
    /** 阻塞至窗口关闭。`path` 必须是 Factorio 安装根。 */
    emulate(path: string): void;
    /** 复制 PNG。`out` 必须在仓库和安装目录之外。 */
    unpack(path: string, out: string, only: string[]): string;
    /** 校验并写出 PNG。编码走 spark-image。 */
    extract(path: string, out: string, only: string[]): string;
}

interface FactorioAddon {
    JsFactorioHost: new () => {
        info(): { name: string; version: string; npm_package: string };
        vec2Length(x: number, y: number): number;
        prototypeCount(): number;
        validatePath(path: string): void;
        emulate(path: string): void;
        unpack(path: string, out: string, only: string[]): string;
        extract(path: string, out: string, only: string[]): string;
    };
}

export interface LoadOptions {
    platformPackage?: FactorioPlatformPackage;
}

let _cached: FactorioHostBindings | undefined;

/**
 * 加载当前平台原生绑定。
 * 窗口启动只能走 `host.emulate(originalInstallPath)`。
 * `unpack` / `extract` 不打开窗口。
 */
export function loadFactorio(_options: LoadOptions = {}): FactorioHostBindings {
    if (_cached) return _cached;
    if (_options.platformPackage === WASM_PLATFORM_PACKAGE) {
        throw new Error(
            "`loadFactorio` 只加载原生 `.node`。Wasm 请使用 `@game-gpt/factorio-unknown-wasm32`。",
        );
    }
    const addonPath = resolveNativePath();
    const addon = nodeRequire(addonPath) as FactorioAddon;
    if (typeof addon.JsFactorioHost !== "function") {
        throw new Error(
            `原生插件缺少 JsFactorioHost：${addonPath}。请运行 node scripts/build/napi.mjs`,
        );
    }
    const host = new addon.JsFactorioHost();
    _cached = {
        info: () => {
            const i = host.info();
            return {
                name: i.name,
                version: i.version,
                npmPackage: i.npm_package,
            };
        },
        vec2Length: (x, y) => host.vec2Length(x, y),
        prototypeCount: () => host.prototypeCount(),
        validatePath: (path) => host.validatePath(path),
        emulate: (path) => host.emulate(path),
        unpack: (path, out, only) => host.unpack(path, out, only),
        extract: (path, out, only) => host.extract(path, out, only),
    };
    return _cached;
}

export function currentNativePackage() {
    return detectNativePlatformPackage();
}
