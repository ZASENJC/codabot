#![allow(non_snake_case)]
use std::{env, fs, path::PathBuf, process::Command};

// 把已有工程契约与只读目录编进宿主，设备运行时无需启动 Bun 来解析清单或加载模板。
fn main() {
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../..");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let manifest = "packages/contracts/src/projectManifest.ts";
    let sources = [
        (
            "apps/desktop/server/src/utils/ai/modelData.ts",
            "modelGroups",
            "models.json",
        ),
        (
            "apps/desktop/server/src/agent/runtime/prompt.ts",
            "defaultSystemPrompt",
            "workPrompt.json",
        ),
    ];
    for (file, export, name) in sources {
        println!("cargo:rerun-if-changed={}", root.join(file).display());
        let result = Command::new("bun").current_dir(&root).args(["-e", "const m = await import(process.argv[1]); process.stdout.write(JSON.stringify(m[process.argv[2]]))", &format!("./{file}"), export]).output().expect("需要 Bun 构建宿主静态资源");
        assert!(
            result.status.success(),
            "读取宿主资源失败：{}",
            String::from_utf8_lossy(&result.stderr)
        );
        fs::write(out.join(name), result.stdout).expect("写入宿主资源失败");
    }
    println!(
        "cargo:rerun-if-changed={}",
        root.join("packages/bot/src").display()
    );
    let cards = Command::new("bun").current_dir(&root).args(["-e", "import {defaultCodaName,defaultCodaIntroFor,defaultCodaPersona,botPresets,botAvatarIds,allBotAvatarIds,exclusiveBotToolPlugins,botIntroFormat} from './packages/bot/src/index.ts'; process.stdout.write(JSON.stringify({defaultName:defaultCodaName,intro:defaultCodaIntroFor(true),introWithoutWork:defaultCodaIntroFor(false),persona:defaultCodaPersona,presets:botPresets,avatarIds:botAvatarIds,allAvatarIds:allBotAvatarIds,exclusiveToolPlugins:exclusiveBotToolPlugins,introFormat:botIntroFormat}))"]).output().expect("需要 Bun 构建随包资料");
    assert!(cards.status.success(), "读取随包人设失败");
    fs::write(out.join("botCards.json"), cards.stdout).expect("写入随包人设失败");
    println!(
        "cargo:rerun-if-changed={}",
        root.join("packages/tools/canvas/src/runtime.ts").display()
    );
    let canvas = Command::new("bun")
        .current_dir(root.join("packages/tools/canvas"))
        .args([
            "-e",
            "import { z } from 'zod'; import { canvasOperations } from './src/runtime.ts'; process.stdout.write(JSON.stringify(canvasOperations.map(item => ({ name: item.name, label: item.label, description: item.description, parameters: z.toJSONSchema(item.parameters, { io: 'input', target: 'draft-07' }) }))))",
        ])
        .output()
        .expect("需要 Bun 构建工作台操作声明");
    assert!(
        canvas.status.success(),
        "读取工作台操作声明失败：{}",
        String::from_utf8_lossy(&canvas.stderr)
    );
    fs::write(out.join("canvasOperations.json"), canvas.stdout).expect("写入工作台操作声明失败");
    for watch in [
        "packages/tools/mediaGeneration/src/runtime.ts",
        "packages/media/src/validation.ts",
        "packages/music/src",
    ] {
        println!("cargo:rerun-if-changed={}", root.join(watch).display());
    }
    let media = Command::new("bun")
        .current_dir(root.join("packages/tools/mediaGeneration"))
        .args([
            "-e",
            "import { z } from 'zod'; import * as r from './src/runtime.ts'; const s = x => z.toJSONSchema(x, { io: 'input', target: 'draft-07' }); process.stdout.write(JSON.stringify({ image: s(r.imageGenerationSchema), video: s(r.videoGenerationSchema), audio: s(r.audioGenerationSchema), listModels: s(r.listMediaModelsSchema), musicGenerate: s(r.musicGenerateSchema), musicTask: s(r.musicTaskSchema), musicConnection: s(r.musicConnectionSchema), musicSourceCreate: s(r.musicSourceCreateSchema), musicBilibiliResolve: s(r.musicBilibiliResolveSchema), musicBilibiliExtract: s(r.musicBilibiliExtractSchema) }))",
        ])
        .output()
        .expect("需要 Bun 构建媒体工具声明");
    assert!(
        media.status.success(),
        "读取媒体工具声明失败：{}",
        String::from_utf8_lossy(&media.stderr)
    );
    fs::write(out.join("mediaSchemas.json"), media.stdout).expect("写入媒体工具声明失败");
    for watch in [
        "apps/desktop/server/src/utils/mcp/operationSpecs.ts",
        "packages/contracts/src",
        "packages/toolScaffold/src",
    ] {
        println!("cargo:rerun-if-changed={}", root.join(watch).display());
    }
    let ops = Command::new("bun")
        .current_dir(root.join("apps/desktop/server"))
        .args([
            "-e",
            "import { z } from 'zod'; import { appOperations } from './src/utils/mcp/operationSpecs.ts'; process.stdout.write(JSON.stringify(appOperations.map(item => ({ name: item.name, description: item.description, method: item.method, path: item.path, readOnly: item.readOnly, refresh: item.refresh ?? null, parameters: z.toJSONSchema(item.parameters, { io: 'input', target: 'draft-07' }) }))))",
        ])
        .output()
        .expect("需要 Bun 构建应用操作声明");
    assert!(
        ops.status.success(),
        "读取应用操作声明失败：{}",
        String::from_utf8_lossy(&ops.stderr)
    );
    fs::write(out.join("appOperations.json"), ops.stdout).expect("写入应用操作声明失败");
    for (path, output) in [
        (manifest, "manifest.js"),
        ("packages/contracts/src/nodeMenu.ts", "nodeMenu.js"),
    ] {
        println!("cargo:rerun-if-changed={}", root.join(path).display());
        let status = Command::new("bun")
            .current_dir(&root)
            .args([
                "build",
                path,
                "--target=browser",
                "--format=esm",
                "--outfile",
            ])
            .arg(out.join(output))
            .status()
            .expect("需要 Bun 构建工程清单契约");
        assert!(status.success(), "构建工程清单契约失败");
    }
    let probePath = "apps/desktop/web/src/lib/browserCapabilities.ts";
    println!("cargo:rerun-if-changed={}", root.join(probePath).display());
    let probe = Command::new("bun")
        .current_dir(&root)
        .args([
            "-e",
            "import { getMissingBrowserFeatures } from './apps/desktop/web/src/lib/browserCapabilities.ts'; process.stdout.write(getMissingBrowserFeatures.toString())",
        ])
        .output()
        .expect("需要 Bun 构建浏览器能力预检脚本");
    assert!(
        probe.status.success(),
        "读取浏览器能力预检脚本失败：{}",
        String::from_utf8_lossy(&probe.stderr)
    );
    fs::write(out.join("browserProbe.js"), probe.stdout).expect("写入浏览器能力预检脚本失败");
}
