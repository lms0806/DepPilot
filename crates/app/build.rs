use std::{env, error::Error};

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo:rerun-if-changed=deppilot.rc");
    println!("cargo:rerun-if-changed=../../assets/deppilot.ico");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("deppilot.rc", embed_resource::NONE).manifest_optional()?;
    }
    Ok(())
}
