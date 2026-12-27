/**
 * `@game-gpt/factorio-unknown-wasm32`?Wasm ??? TypeScript ???
 * ????????? `@game-gpt/factorio` ? `factorio emulate --path` ???
 */

export const rustTarget = "wasm32-unknown-unknown" as const;
export const platformPackage = "@game-gpt/factorio-unknown-wasm32" as const;

export interface WasmInfo {
    name: string;
    version: string;
    npm_package: string;
    versionCode: number;
}

export interface FactorioWasmBindings {
    info(): WasmInfo;
    vec2Length(x: number, y: number): number;
}

type WasmExports = {
    fa_vec2_length: (x: number, y: number) => number;
    fa_version_code: () => number;
};

function decodeVersion(code: number): string {
    const major = Math.floor(code / 1_000_000);
    const minor = Math.floor((code % 1_000_000) / 1_000);
    const patch = code % 1_000;
    return `${major}.${minor}.${patch}`;
}

export async function loadFactorioWasm(): Promise<FactorioWasmBindings> {
    const url = new URL("../fa_bg.wasm", import.meta.url);
    let exports: Partial<WasmExports> | undefined;
    try {
        if (typeof fetch === "function") {
            const resp = await fetch(url);
            if (resp.ok) {
                const buf = await resp.arrayBuffer();
                const { instance } = await WebAssembly.instantiate(buf, {});
                exports = instance.exports as unknown as WasmExports;
            }
        }
    } catch {
        /* ??? JS */
    }

    if (exports?.fa_vec2_length && exports.fa_version_code) {
        const code = exports.fa_version_code();
        return {
            info: () => ({
                name: "Factorio",
                version: decodeVersion(code),
                npm_package: platformPackage,
                versionCode: code,
            }),
            vec2Length: (x, y) => exports!.fa_vec2_length!(x, y),
        };
    }

    return {
        info: () => ({
            name: "Factorio",
            version: "0.0.0",
            npm_package: platformPackage,
            versionCode: 0,
        }),
        vec2Length: (x, y) => Math.hypot(x, y),
    };
}
