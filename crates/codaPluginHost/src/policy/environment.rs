use crate::{PluginError, Result};
use flate2::{Decompress, FlushDecompress, Status};
use rquickjs::{Ctx, Exception, Function, TypedArray};

const maxCardBytes: usize = 20 * 1024 * 1024;
const maxInflatedBytes: usize = 2 * 1024 * 1024;

fn utf8(ctx: Ctx<'_>, bytes: TypedArray<'_, u8>) -> rquickjs::Result<String> {
    let data = bytes
        .as_bytes()
        .ok_or_else(|| Exception::throw_type(&ctx, "字节缓冲区失效"))?;
    Ok(
        String::from_utf8_lossy(data.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(data))
            .into_owned(),
    )
}

fn pathname(ctx: Ctx<'_>, text: String) -> rquickjs::Result<String> {
    url::Url::parse(&text)
        .map(|url| url.path().to_owned())
        .map_err(|_| Exception::throw_type(&ctx, "无效的 URL"))
}

// PNG 解析、ccv3/chara 优先级、zlib 到 raw 的回退都留给同一份 TS；只替代解压原语。
fn inflate<'js>(
    ctx: Ctx<'js>,
    bytes: TypedArray<'js, u8>,
    format: String,
) -> rquickjs::Result<TypedArray<'js, u8>> {
    let input = bytes
        .as_bytes()
        .ok_or_else(|| Exception::throw_type(&ctx, "字节缓冲区失效"))?;
    let zlib = match format.as_str() {
        "deflate" => true,
        "deflate-raw" => false,
        _ => return Err(Exception::throw_type(&ctx, "未知压缩格式")),
    };
    if input.len() > maxCardBytes {
        return Err(Exception::throw_range(&ctx, "角色卡文件不能超过 20MB"));
    }
    let mut decoder = Decompress::new(zlib);
    let mut output = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    loop {
        let start = decoder.total_in() as usize;
        let status = decoder
            .decompress(&input[start..], &mut chunk, FlushDecompress::None)
            .map_err(|_| Exception::throw_type(&ctx, "角色卡压缩数据损坏"))?;
        let len = decoder.total_out() as usize;
        if len > maxInflatedBytes {
            return Err(Exception::throw_range(
                &ctx,
                "角色卡压缩数据超出安全上限（2MB）",
            ));
        }
        let written = len - output.len();
        output.extend_from_slice(&chunk[..written]);
        if status == Status::StreamEnd {
            if decoder.total_in() as usize != input.len() {
                return Err(Exception::throw_type(&ctx, "角色卡压缩流尾部有无效数据"));
            }
            return TypedArray::new(ctx, output);
        }
        if written == 0 && decoder.total_in() as usize == start {
            return Err(Exception::throw_type(&ctx, "unexpected end of file"));
        }
    }
}

pub(super) fn install(ctx: &Ctx<'_>) -> Result<()> {
    let global = ctx.globals();
    global.set("codaUtf8", Function::new(ctx.clone(), utf8)?)?;
    global.set("codaPathname", Function::new(ctx.clone(), pathname)?)?;
    global.set("codaInflateBytes", Function::new(ctx.clone(), inflate)?)?;
    ctx.eval::<(), _>(
        r#"
        (() => {
          const { codaUtf8, codaPathname } = globalThis;
          delete globalThis.codaUtf8;
          delete globalThis.codaPathname;
          globalThis.codaWireString = (_key, value) => typeof value === "string" ? value.toWellFormed() : value;
          globalThis.TextDecoder = class {
            decode(bytes) { return codaUtf8(bytes); }
          };
          globalThis.URL = class {
            constructor(text) { this.pathname = codaPathname(text); }
            static canParse(text) {
              try { codaPathname(text); return true; } catch { return false; }
            }
          };
        })();
    "#,
    )
    .map_err(PluginError::from)
}
