#![allow(non_snake_case)]
use coda_core::gateway::Gateway;
use std::{env, error::Error, num::NonZeroU16};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    let mut args = env::args().skip(1);
    let bunPort: NonZeroU16 = args
        .next()
        .ok_or("用法：codaGateway <Bun 回環埠>")?
        .parse()?;
    if args.next().is_some() {
        return Err("只接受一個 Bun 回環埠".into());
    }
    let gateway = Gateway::bind(bunPort).await?;
    println!("http://127.0.0.1:{}", gateway.port());
    gateway
        .serve(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
